//! Continuous (rhythmic) supply (п. 201.4 ПКУ, п. 19 Порядку № 1307): one consolidated tax invoice
//! a month for the shipments of a contract that has the flag, and payments above them in the
//! general order.

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::lookup::{contract_name, existing_for};
use super::rows::{build_rows, set_sums};
use super::templates::{Template, templates_of};
use super::{Generator, Skipped};

use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::rows::{self as doc_rows, InvoiceRow, ROWS};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::queries::first_event::{self, ContractKey, EventKind, Step};
use crate::model::codes::{Consolidated, FirstEvent};
use crate::model::rates::vat_in_gross;
use crate::model::reasons::ReasonType;
use crate::rules::VatRunNotice;
use module_sdk_ledger::typed::{AnyDocRef, Link, Ref};
use module_sdk_ledger::vat::{VatRate, VatRates};

/// The supplies of a month under a contract with the continuous-supply flag (п. 201.4 ПКУ,
/// п. 19 Порядку № 1307): what the consolidated tax invoice covers and the advances above it.
pub(super) struct Continuous {
    pub(super) key: ContractKey,
    /// The shipment documents of the month.
    pub(super) shipments: Vec<Id>,
    /// Gross and VAT of the month's shipments, net of returns.
    pub(super) gross: Amount,
    pub(super) vat: Amount,
    /// The part of the shipments not covered before the month (`C`).
    pub(super) covered: Amount,
    /// The payments of the month above the shipments (`E`) and the steps of the payments.
    pub(super) advance: Amount,
    pub(super) payment_steps: Vec<Step>,
}

/// Whether a contract's supplies in a month are continuous (rhythmic), that is, go into the
/// consolidated tax invoice of the last day of the month (п. 201.4 ПКУ абз. 2–3, п. 19 Порядку
/// № 1307).
pub(crate) enum Rhythm {
    /// No flag on the contract, an export, or no shipment in the month: the general order.
    No,
    /// The flag and a single shipment in the month: rhythmic supply is twice a month or more (п. 19
    /// Порядку № 1307), so the general order too.
    Single,
    /// The flag and two or more shipments in the month: their documents.
    Continuous(Vec<Id>),
}

/// The rhythm of the supplies of `key` in `period`. The generator ([`continuous_of`]) and the
/// registration deadline of a first event left without a tax invoice
/// (`crate::control::rules::coverage::first_uncovered`, the closing rule and the signal «ПН не
/// складено») share this one test.
pub(crate) fn rhythm_of(
    ctx: &ReadCtx<'_>,
    key: ContractKey,
    steps: &[Step],
    period: Period,
) -> Result<Rhythm> {
    let Some(contract) = key.contract else {
        return Ok(Rhythm::No);
    };
    let flagged = match ctx.catalog_item_opt(&contract)? {
        Some(c) => c
            .data
            .read_or_default(crate::extensions::contract::VatOnContract::F.vat_continuous_supply)?,
        None => false,
    };
    if !flagged || first_event::is_export(ctx, key)? {
        return Ok(Rhythm::No);
    }
    let mut shipments: Vec<Id> = Vec::new();
    for s in steps
        .iter()
        .filter(|s| period.contains(s.group.moment.date))
    {
        for e in &s.group.events {
            if e.kind == EventKind::Shipment
                && e.gross.is_positive()
                && !shipments.contains(&s.group.recorder)
            {
                shipments.push(s.group.recorder);
            }
        }
    }
    Ok(match shipments.len() {
        0 => Rhythm::No,
        1 => Rhythm::Single,
        _ => Rhythm::Continuous(shipments),
    })
}

/// Returns `Some` if the contract has the flag and two or more shipments in the month
/// ([`rhythm_of`]); with only one, it adds a warning (п. 19 Порядку № 1307: rhythmic supply means
/// twice a month or more).
pub(super) fn continuous_of(
    ctx: &ReadCtx<'_>,
    key: ContractKey,
    steps: &[Step],
    period: Period,
    warnings: &mut Vec<Notice>,
) -> Result<Option<Continuous>> {
    let shipments = match rhythm_of(ctx, key, steps, period)? {
        Rhythm::No => return Ok(None),
        Rhythm::Single => {
            warnings.push(Notice::new(VatRunNotice::ContinuousSingleShipment, format!(
                "{}: ритмічним вважається постачання два і більше разів на місяць (п. 19 Порядку № 1307): складено звичайну ПН",
                contract_name(ctx, key)?
            )));
            return Ok(None);
        }
        Rhythm::Continuous(shipments) => shipments,
    };
    let in_month: Vec<&Step> = steps
        .iter()
        .filter(|s| period.contains(s.group.moment.date))
        .collect();
    let (mut gross, mut vat) = (Amount::ZERO, Amount::ZERO);
    // Released steps are skipped: a step that releases held decreases repeats the events of the
    // step those decreases belong to (`Step::released`).
    for s in in_month.iter().filter(|s| !s.released) {
        for e in &s.group.events {
            if matches!(e.kind, EventKind::Shipment | EventKind::Return) {
                gross += e.gross;
                vat += e.vat;
            }
        }
    }
    let first = in_month[0];
    let (s0, p0) = steps
        .iter()
        .take_while(|s| s.group.moment < first.group.moment)
        .last()
        .map(|s| (s.shipments, s.payments))
        // saturate: a period with no shipments or payments of the contract: zero both
        .unwrap_or((Amount::ZERO, Amount::ZERO));
    let last = in_month[in_month.len() - 1];
    let (s1, p1) = (last.shipments, last.payments);
    let cover0 = s0.max_of(p0).max_of(Amount::ZERO);
    let covered = (s1 - cover0).max_of(Amount::ZERO);
    let total = s1.max_of(p1).max_of(Amount::ZERO) - cover0;
    if !covered.is_positive() || !gross.is_positive() {
        return Ok(None);
    }
    let payment_steps = in_month
        .iter()
        .filter(|s| {
            s.group
                .events
                .iter()
                .any(|e| e.kind == EventKind::Payment && e.gross.is_positive())
        })
        .map(|s| (*s).clone())
        .collect();
    Ok(Some(Continuous {
        key,
        shipments,
        gross,
        vat,
        covered,
        advance: (total - covered).max_of(Amount::ZERO),
        payment_steps,
    }))
}

/// Row templates of the shipments, grouped by item, unit, price and rate.
pub(super) fn grouped_templates(ctx: &ReadCtx<'_>, docs: &[Id]) -> Result<Vec<Template>> {
    let mut out: Vec<Template> = Vec::new();
    for id in docs {
        let Some(doc) = ctx.document_opt(id)? else {
            continue;
        };
        for t in templates_of(ctx, &doc, "20")? {
            // This is only a grouping key (prices to 4 decimals), not a value of the invoice.
            let price = |t: &Template| {
                if t.qty > module_sdk_ledger::kernel::Exact::ZERO {
                    (t.weight.decimal() / t.qty.decimal())
                        .round_dp_with_strategy(4, module_sdk_ledger::kernel::ROUNDING)
                } else {
                    Decimal::ZERO
                }
            };
            match out.iter_mut().find(|o| {
                o.item == t.item && o.unit == t.unit && o.rate == t.rate && price(o) == price(&t)
            }) {
                Some(o) => {
                    o.qty += t.qty;
                    o.weight += t.weight;
                }
                None => out.push(t),
            }
        }
    }
    Ok(out)
}

impl Generator<'_, '_> {
    /// Draws up the consolidated tax invoice of a month (code 4, dated its last day) for the
    /// shipments under one contract of a VAT payer, or under all the contracts of non-payers (one
    /// invoice of type 02 to «Неплатник», п. 201.4 абз. 4 ПКУ). Then it draws up the tax invoices
    /// for the payments above the shipments, «у загальному порядку» (п. 19 абз. 7 Порядку № 1307).
    pub(super) fn consolidated(
        &mut self,
        period: Period,
        group: &[Continuous],
        non_payers: bool,
        all_steps: &[(ContractKey, Vec<Step>)],
    ) -> Result<()> {
        self.consolidated_of_shipments(period, group, non_payers)?;
        // The payments above the shipments: tax invoices dated with the payments of the month.
        for c in group {
            let steps: &[Step] = match all_steps.iter().find(|(k, _)| *k == c.key) {
                Some((_, steps)) => steps,
                None => &[],
            };
            for part in c.payments_above() {
                self.invoice(c.key, &part, steps)?;
            }
        }
        Ok(())
    }

    fn consolidated_of_shipments(
        &mut self,
        period: Period,
        group: &[Continuous],
        non_payers: bool,
    ) -> Result<()> {
        let shipments = group.iter().flat_map(|c| c.shipments.iter().copied());
        let sources: Vec<Id> = shipments.collect();
        let mut existing = Vec::new();
        for s in &sources {
            let source = AnyDocRef(*s);
            existing.extend(existing_for(self.ctx, &self.org, TAX_INVOICE, &source)?);
        }
        if let Some(first) = existing.first() {
            self.result.skipped.push(Skipped {
                reason: format!(
                    "Зведену податкову накладну {} за {} уже складено",
                    first.number,
                    period.label_ua()
                ),
                source_document: sources[0],
                doc_id: Some(first.id),
            });
            return Ok(());
        }

        let rates = VatRates::on(self.ctx, period.last_day())?;
        let mut rows = Vec::new();
        for c in group {
            rows.extend(self.rows_of_shipments(&rates, c)?);
        }
        let h = TaxInvoiceHeader::F;
        let mut doc = Document::new(TAX_INVOICE, self.org, period.last_day());
        if non_payers {
            doc_rows::set_taken(&mut doc.header, h.reason_type, ReasonType::NonPayer);
        } else {
            if let Some(cp) = group[0].key.counterparty {
                doc_rows::set(&mut doc.header, h.counterparty, Ref::new(cp));
            }
            if let Some(ct) = group[0].key.contract {
                doc_rows::set(&mut doc.header, h.contract, Ref::new(ct));
            }
        }
        doc_rows::set(&mut doc.header, h.first_event, FirstEvent::Shipment);
        doc_rows::set(&mut doc.header, h.consolidated, Consolidated::Continuous);
        doc_rows::set(&mut doc.header, h.source_document, Link::new(sources[0]));
        let all = sources.iter().map(|d| Link::new(*d)).collect();
        doc_rows::set(&mut doc.header, h.source_documents, all);
        doc.based_on = Some(sources[0]);
        let mut names = Vec::new();
        for s in &sources {
            names.push(self.ctx.repr(&s.to_string())?);
        }
        doc.comment = format!(
            "Зведена ПН за {} на безперервне (ритмічне) постачання (п. 201.4 ПКУ, п. 19 Порядку № 1307): {}",
            period.label_ua(),
            names.join(", ")
        );
        *doc.rows_mut(ROWS) = rows;
        self.save(doc)
    }

    /// The rows of the shipments of a contract, for their part not covered before the month.
    fn rows_of_shipments(&self, rates: &VatRates, c: &Continuous) -> Result<Vec<Row>> {
        let standard = rates.standard()?.code();
        let templates = grouped_templates(self.ctx, &c.shipments)?;
        let full = c.covered == c.gross;
        let vat = if full {
            c.vat
        } else {
            let rate = match templates.first() {
                Some(t) => t.rate.as_str(),
                None => standard,
            };
            vat_in_gross(rates, c.covered, rate)
        };
        if templates.is_empty() {
            let words = format!("Постачання за {}", contract_name(self.ctx, c.key)?);
            let mut row = Row::new();
            doc_rows::set_taken(&mut row, InvoiceRow::F.description, words);
            set_sums(&mut row, VatRate::Twenty.code(), c.covered - vat, vat);
            return Ok(vec![row]);
        }
        build_rows(rates, templates, c.covered, vat, full)
    }
}

impl Continuous {
    /// The parts of the payments of the month above the shipments: the latest payments first take
    /// the advance; the parts are in the order of their dates.
    fn payments_above(&self) -> Vec<Step> {
        let mut left = self.advance;
        let mut parts: Vec<Step> = Vec::new();
        for s in self.payment_steps.iter().rev() {
            if !left.is_positive() {
                break;
            }
            let paid: Amount = s
                .group
                .events
                .iter()
                .filter(|e| e.kind == EventKind::Payment && e.gross.is_positive())
                .map(|e| e.gross)
                .sum();
            let take = left.min_of(paid);
            left -= take;
            let mut part = s.clone();
            part.before = Amount::ZERO;
            part.after = take;
            part.payments = part.shipments + take;
            parts.push(part);
        }
        parts.reverse();
        parts
    }
}
