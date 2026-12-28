//! The adjustment calculation with the reason code 104 «зміна номенклатури» is for a shipment that
//! offsets an advance whose tax invoice bears another rate than the goods shipped (an advance of
//! 6 000,00 at 20 % gives ПН 5 000,00 / 1 000,00; medicines shipped at 7 % give 5 607,48 / 392,52).
//! The tax invoice on the advance was right on its date, since the goods were not known then, so
//! this is not an error but a change of the nomenclature after the supply. The seller draws up the
//! adjustment to the tax invoice on the advance, dated with the shipment, as one group of
//! correction (Порядок № 1307 п. 21, 23): the row of the invoice with «−» and the new rows for the
//! goods shipped at their rate (ЗІР 101.15 № 38041, № 41052, № 37884 — позиція ДПС, допоміжне
//! джерело). The sign of its VAT decides who registers it (a provisional decision;
//! `tax_adjustment::effect`).
//!
//! The lots of the core (`module_sdk_ledger::vat::advance_lots`) tell which advances, at which
//! rates, the shipment takes. The shipment's own entries read the same lots, so the adjustment and
//! the entry Дт 643 «Зменшення, що чекає реєстрації РК» Кт 643 «ПДВ авансу» agree to the kopeck.

use module_sdk_ledger::kernel::{GrossAmount, NetAmount, Share};
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Kind, LineRef, Link, Ref, TypedRow};
use module_sdk_ledger::vat::{VatRate, VatRates};
use module_sdk_ledger::vat::{
    advance_lots,
    advance_lots::{Change, Taken},
};

use super::lookup::{existing_of_deal, kept, reason_type_for};
use super::rows::build_rows_share;
use super::templates::{Template, supply_templates};
use super::{Generator, Skipped};

use crate::invoices::documents::rows::{self as doc_rows, AdjustmentRow, InvoiceRow, ROWS};
use crate::invoices::documents::tax_adjustment::{TaxAdjustmentHeader, groups, is_no_change};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{TAX_ADJUSTMENT, TAX_INVOICE};
use crate::invoices::queries::first_event::{ContractKey, EventKind, Step};
use crate::invoices::queries::previous;
use crate::model::codes::{AdjustmentKind, AdjustmentReason, FirstEvent, RowReason};
use crate::model::rates::{money, ua_date};
use crate::model::sources::is_retail_report;
use crate::rules::VatRunNotice;
use module_sdk_ledger::core_docs::OpeningBalance;

/// The descriptive fields a «−» row takes from the row of the tax invoice it corrects.
fn descriptive() -> [module_sdk_ledger::typed::FieldName; 6] {
    let r = InvoiceRow::F;
    [
        r.item.erased(),
        r.description.erased(),
        r.uktzed.erased(),
        r.unit.erased(),
        r.vat_rate.erased(),
        r.benefit_code.erased(),
    ]
}

/// A shipment step of the month that offsets an advance ([`Generator::rate_change`]): the rates
/// of its date, its lines by rate, the part of it the advance covers and the lots of the advance
/// before it.
pub(super) struct Offsetting {
    rates: VatRates,
    lines: Vec<(VatRate, Amount)>,
    covered: Amount,
    lots: advance_lots::Lots,
}

/// The [`Offsetting`] of every step of `steps` in `period` that ships and offsets an advance (the
/// steps [`Generator::rate_change`] is called for), by the index of the step. The lots before all
/// of them come from one walk of the contract per run of steps with the same list of rates
/// ([`advance_lots::replay_before_each`]) instead of a walk from the start for each step.
pub(super) fn offsetting(
    ctx: &dyn PostingReads,
    org: &Id,
    key: ContractKey,
    steps: &[Step],
    period: Period,
) -> Result<Vec<Option<Offsetting>>> {
    let mut out: Vec<Option<Offsetting>> = Vec::with_capacity(steps.len());
    out.resize_with(steps.len(), || None);
    let (Some(counterparty), Some(contract)) = (key.counterparty, key.contract) else {
        return Ok(out);
    };
    // Collects the steps that offset an advance, by their index; the walk below finds their lots.
    let mut found: Vec<(usize, Offsetting)> = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        let date = step.group.moment.date;
        if !period.contains(date)
            || step.delta().is_negative()
            || !step.group.has(EventKind::Shipment)
        {
            continue;
        }
        let lines = advance_lots::supply_lines(
            step.group
                .events
                .iter()
                .filter(|e| e.kind == EventKind::Shipment)
                .map(|e| (e.rate, e.gross)),
        )?;
        let shipped: Amount = lines.iter().map(|l| l.1).sum();
        let covered = shipped - step.delta().max_of(Amount::ZERO);
        if !covered.is_positive() {
            continue;
        }
        let rates = match found.last() {
            Some((j, f)) if steps[*j].group.moment.date == date => f.rates.clone(),
            _ => VatRates::on(ctx, date)?,
        };
        found.push((
            i,
            Offsetting {
                rates,
                lines,
                covered,
                lots: advance_lots::Lots::default(),
            },
        ));
    }
    for run in found.chunk_by_mut(|a, b| a.1.rates == b.1.rates) {
        let points: Vec<Moment> = run.iter().map(|(i, _)| steps[*i].group.moment).collect();
        let lots = advance_lots::replay_before_each(
            ctx,
            org,
            module_sdk_ledger::vat::OUT,
            (
                &counterparty,
                &contract,
                module_sdk_ledger::settlements::DealKey::Contract,
            ),
            &points,
            &run[0].1.rates,
        )?;
        for ((_, f), lots) in run.iter_mut().zip(lots) {
            f.lots = lots;
        }
    }
    for (i, f) in found {
        out[i] = Some(f);
    }
    Ok(out)
}

impl Generator<'_, '_> {
    /// Draws up the adjustments with the code 104 for a shipment step that offsets advances at
    /// another rate (one per tax invoice on such an advance). `offsetting` is the step's
    /// [`Offsetting`] (`None`: a shipment the advance does not cover). Nothing is drawn up for an
    /// advance at the rate of the goods or for a Z-report. A contract in a foreign currency is
    /// taken in the hryvnias of its events: the advance at the exchange rate of its payment, the
    /// rest of the shipment at the exchange rate of its date (п. 187.1, 188.1 ПКУ; П(С)БО 21 п. 6).
    pub(super) fn rate_change(
        &mut self,
        key: ContractKey,
        step: &Step,
        offsetting: Option<Offsetting>,
    ) -> Result<()> {
        let Some(Offsetting {
            rates,
            lines,
            covered,
            mut lots,
        }) = offsetting
        else {
            return Ok(());
        };
        let Some(contract) = key.contract else {
            return Ok(());
        };
        let source_id = step.group.recorder;
        let Some(source) = self.ctx.document_opt(&source_id)? else {
            return Ok(());
        };
        if is_retail_report(self.ctx.app(), &source.doc_type) {
            return Ok(());
        }
        let all = lots.take_for_supply(&lines, covered)?;
        // For an advance of the opening balances without a rate (the row of «Введення залишків»
        // gives neither the rate nor a VAT of a rate), it is unknown whether its tax invoice of the
        // previous program needs an adjustment, so the run warns instead of silently doing nothing.
        self.unknown_rate_warning(&source, &contract, &all)?;
        let taken: Vec<Taken> = all.into_iter().filter(Taken::changes_rate).collect();
        if taken.is_empty() {
            return Ok(());
        }
        // An adjustment that changes no sum is not the one of the rate.
        let existing = kept(
            existing_of_deal(
                self.ctx,
                &self.org,
                TAX_ADJUSTMENT,
                &AnyDocRef(source_id),
                key,
            )?,
            |d| Ok(!is_no_change(d)?),
        )?;
        if let Some(first) = existing.first() {
            self.result.skipped.push(Skipped {
                reason: format!(
                    "Розрахунок коригування {} з кодом 104 (зміна номенклатури авансу) уже складено",
                    first.number
                ),
                source_document: source_id,
                doc_id: Some(first.id),
            });
            return Ok(());
        }
        // The payments, in the order the lots were taken.
        let mut payments: Vec<Id> = Vec::new();
        for t in &taken {
            if !payments.contains(&t.recorder) {
                payments.push(t.recorder);
            }
        }
        let shipment = Shipment {
            key,
            step,
            source: &source,
            rates: &rates,
        };
        // Another rate of the same regime takes the code 104; another regime («Без ПДВ» against a
        // rate with VAT) takes the code 103 and a new tax invoice.
        for payment in payments {
            for change in [Change::Rate, Change::Regime] {
                let parts: Vec<&Taken> = taken
                    .iter()
                    .filter(|t| t.recorder == payment && t.change() == Some(change))
                    .collect();
                if !parts.is_empty() {
                    self.rate_change_of(&shipment, payment, &TakenParts { change, parts })?;
                }
            }
        }
        // Under a contract in a foreign currency the new rows take the hryvnias of the advance (its
        // rate, п. 187.1 ПКУ, П(С)БО 21 п. 6); ДПС advises otherwise.
        if crate::invoices::documents::contract_currency(self.ctx, Some(contract))?
            != module_sdk_ledger::fx::UAH
            && taken.iter().any(|t| t.change() == Some(Change::Rate))
        {
            self.result.warnings.put(Notice::new(VatRunNotice::RateChangeCurrencyAdvance, format!(
                "Відвантаження «{}» за договором у валюті зараховує аванс за іншою ставкою: нові рядки розрахунку коригування з кодом 104 програма рахує з гривневої суми авансу — за курсом НБУ на дату його отримання (п. 187.1 ПКУ; тимчасове рішення, правило уточнюється). ДПС у ЗІР 101.15 № 44305 радить для такого РК курс дати його складання — перевірте суми перед реєстрацією",
                self.ctx.read().repr(&source.id.to_string())?
            )));
        }
        Ok(())
    }

    /// Adds a warning for a shipment `source` that takes an advance of the opening balances whose
    /// rate is unknown ([`advance_lots::AdvanceRate::Unknown`]).
    fn unknown_rate_warning(
        &mut self,
        source: &Document,
        contract: &Id,
        taken: &[Taken],
    ) -> Result<()> {
        let mut unknown = Amount::ZERO;
        for t in taken
            .iter()
            .filter(|t| t.from == advance_lots::AdvanceRate::Unknown)
        {
            if self
                .ctx
                .document_opt(&t.recorder)?
                .is_some_and(|d| d.doc_type == OpeningBalance::CODE)
            {
                unknown += t.gross;
            }
        }
        if !unknown.is_positive() {
            return Ok(());
        }
        let read = self.ctx.read();
        let name = read.catalog_item_of(Contract::CODE, contract)?.name;
        self.result.warnings.put(Notice::new(VatRunNotice::OpeningAdvanceRateUnknown, format!(
            "Відвантаження «{}» зараховує аванс із вхідних залишків за договором «{name}» на {} без ставки ПДВ: якщо ставка ПН на аванс у попередній програмі інша, ніж ставка товару, потрібен розрахунок коригування (п. 192.1 ПКУ) — вкажіть «Ставку ПДВ авансу» (і реквізити ПН на аванс) в рядку «Введення залишків» і сформуйте ПН ще раз",
            read.repr(&source.id.to_string())?,
            money(unknown)
        )));
        Ok(())
    }

    /// The adjustment of the tax invoice on the advance of `payment` for the parts of its lots the
    /// shipment took at other rates.
    fn rate_change_of(
        &mut self,
        shipment: &Shipment<'_>,
        payment: Id,
        taken: &TakenParts<'_>,
    ) -> Result<()> {
        // The tax invoice for an advance of the opening balances was drawn up in the previous
        // program, so the adjustment names it by the number and the date in the row of «Введення
        // залишків». Without them, the adjustment is drawn up as a draft to complete.
        let opening = self
            .ctx
            .document_opt(&payment)?
            .filter(|d| d.doc_type == OpeningBalance::CODE);
        if let Some(opening) = opening {
            return self.rate_change_of_opening(shipment, &opening, taken);
        }
        let Some(ti) = invoice_on_advance(self.ctx, &self.org, AnyDocRef(payment), shipment.key)?
        else {
            let read = self.ctx.read();
            let gross: Amount = taken.parts.iter().map(|t| t.gross).sum();
            self.result.warnings.put(Notice::new(VatRunNotice::RateChangeAdvanceInvoiceMissing, format!(
                "Відвантаження «{}» зараховує аванс «{}» на {} за іншою ставкою, ніж ставка товару, а податкової накладної на цей аванс немає: розрахунок коригування з кодом 104 не складено — спершу складіть ПН на аванс (п. 187.1 ПКУ)",
                read.repr(&shipment.source.id.to_string())?,
                read.repr(&payment.to_string())?,
                money(gross)
            )));
            return Ok(());
        };
        self.rate_change_to(shipment, &ti, &Adjusts::Program, taken)
    }

    /// The adjustment with the code 104 of the previous program's tax invoice on the advance of the
    /// opening balances `opening`. That invoice has one row, the advance at its rate
    /// (`crate::invoices::queries::previous::invoice_of`). While the opening balances do not give
    /// its number and date, the adjustment is a draft with a warning.
    fn rate_change_of_opening(
        &mut self,
        shipment: &Shipment<'_>,
        opening: &Document,
        taken: &TakenParts<'_>,
    ) -> Result<()> {
        let read = self.ctx.read();
        let Some(contract) = shipment.key.contract else {
            return Ok(());
        };
        let Some(advance) = previous::opening_advance(opening, &contract)? else {
            return Ok(());
        };
        // All parts of an opening lot have the one rate of its event (`Taken::changes_rate`: a
        // known rate).
        let Some(rate) = taken.parts.iter().find_map(|t| t.from.known()) else {
            return Ok(());
        };
        let name = read.catalog_item_of(Contract::CODE, &contract)?.name;
        let invoice = advance.invoice.clone();
        let ti = previous::invoice_of(opening, &advance, rate, invoice.as_ref(), &name)?;
        if invoice.is_none() {
            self.result.warnings.put(Notice::new(VatRunNotice::RateChangePreviousInvoiceUnknown, format!(
                "Відвантаження «{}» зараховує аванс із вхідних залишків за договором «{name}» за іншою ставкою, ніж ставка товару: розрахунок коригування до ПН на аванс складено без її реквізитів — уточніть ПН на аванс: у РК вкажіть номер і дату податкової накладної на аванс попередньої програми та графи її рядка зі знаком «−» (або заповніть їх у рядку «Введення залишків») до надсилання РК в ЄРПН (п. 192.1 ПКУ; п. 21, 23 Порядку № 1307)",
                read.repr(&shipment.source.id.to_string())?
            )));
        }
        self.rate_change_to(shipment, &ti, &Adjusts::Previous(invoice), taken)
    }

    /// The adjustment with the code 104 of the tax invoice `ti` on an advance for the parts of its
    /// lots that the shipment took at other rates.
    ///
    /// For another regime ([`Change::Regime`]), the adjustment that decreases the invoice takes out
    /// its rows (with the code 103 on them), and the goods shipped get a new tax invoice of their
    /// regime, dated with the shipment (none for a supply that is not an object).
    fn rate_change_to(
        &mut self,
        shipment: &Shipment<'_>,
        ti: &Document,
        adjusts: &Adjusts,
        taken: &TakenParts<'_>,
    ) -> Result<()> {
        let read = self.ctx.read();
        let rows = match changed_rows(&read, shipment, ti, taken)? {
            Ok(rows) => rows,
            Err(why) => {
                self.result
                    .warnings
                    .put(Notice::new(VatRunNotice::RateChangeAdjustmentNotDrawn, why));
                return Ok(());
            }
        };
        let mut doc = shipment.adjustment(&read, &self.org, ti, adjusts, taken.change)?;
        match taken.change {
            Change::Rate => {
                *doc.rows_mut(ROWS) = [rows.removed, rows.added].concat();
                if !rows.named_goods.is_empty() {
                    self.other_rate_named_warning(ti, rows.named_goods);
                }
                self.save(doc)
            }
            Change::Regime => {
                *doc.rows_mut(ROWS) = rows.removed;
                self.save(doc)?;
                // A supply that is not an object has no tax invoice (ст. 196 ПКУ).
                if rows.added.is_empty() {
                    return Ok(());
                }
                let invoice = self.regime_invoice(shipment, rows.added)?;
                self.save(invoice)
            }
        }
    }

    /// ЗІР 101.16 № 42981 (позиція ДПС, допоміжне джерело): if a tax invoice on an advance already
    /// named the goods but at a wrong rate, that is an error of the invoice. ДПС advises an
    /// adjustment with the code 103 down to zero and a new tax invoice dated with the advance.
    fn other_rate_named_warning(&mut self, ti: &Document, mut goods: Vec<String>) {
        goods.dedup();
        self.result.warnings.put(Notice::new(VatRunNotice::AdvanceInvoiceNamesOtherRate, format!(
            "ПН {} від {} на аванс уже називає товар ({}) за іншою ставкою, ніж ставка відвантаження: програма склала розрахунок коригування з кодом 104 (зміна номенклатури). Якщо ставку в ПН на аванс зазначено помилково, ДПС радить інше — розрахунок коригування з кодом 103, що виводить ПН у нуль, і нову ПН датою авансу з правильною ставкою (ЗІР 101.16 № 42981)",
            ti.number,
            ua_date(ti.date),
            goods.join(", ")
        )));
    }

    /// The new tax invoice of the goods shipped in another regime than the advance they take:
    /// the rows of the supply covered by the advance, dated with the shipment.
    fn regime_invoice(&self, shipment: &Shipment<'_>, rows: Vec<Row>) -> Result<Document> {
        let read = self.ctx.read();
        let key = shipment.key;
        let h = TaxInvoiceHeader::F;
        let mut doc = Document::new(TAX_INVOICE, self.org, shipment.step.group.moment.date);
        if let Some(cp) = key.counterparty {
            doc_rows::set(&mut doc.header, h.counterparty, Ref::new(cp));
        }
        if let Some(c) = key.contract {
            doc_rows::set(&mut doc.header, h.contract, Ref::new(c));
        }
        doc_rows::set(&mut doc.header, h.first_event, FirstEvent::Shipment);
        if let Some(rt) = reason_type_for(&read, key.counterparty, doc.date)? {
            doc_rows::set_taken(&mut doc.header, h.reason_type, rt);
        }
        let source = shipment.source.id;
        doc_rows::set(&mut doc.header, h.source_document, Link::new(source));
        doc.based_on = Some(source);
        doc.comment = format!(
            "Постачання за документом {} в іншому режимі оподаткування, ніж аванс, який його оплатив: ПН на зараховану частину (п. 201.5 ПКУ, п. 17 Порядку № 1307)",
            read.repr(&source.to_string())?
        );
        *doc.rows_mut(ROWS) = rows;
        Ok(doc)
    }
}

/// The tax invoice on the advance received by `payment`.
pub(super) fn invoice_on_advance(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    payment: AnyDocRef,
    key: ContractKey,
) -> Result<Option<Document>> {
    for d in existing_of_deal(ctx, org, TAX_INVOICE, &payment, key)? {
        if d.header.read(TaxInvoiceHeader::F.first_event)? == Some(FirstEvent::Payment) {
            return Ok(Some(d));
        }
    }
    Ok(None)
}

/// A shipment that offsets an advance at another rate.
struct Shipment<'a> {
    key: ContractKey,
    step: &'a Step,
    source: &'a Document,
    rates: &'a VatRates,
}

/// The parts of the lots of one advance that a shipment took with one kind of change: another rate
/// of the same regime (the code 104), or another regime (the code 103 and a new tax invoice).
pub(super) struct TakenParts<'a> {
    pub change: Change,
    pub parts: Vec<&'a Taken>,
}

impl TakenParts<'_> {
    /// The code of the reason on the rows taken out of the invoice (графа 2.1).
    fn reason(&self) -> RowReason {
        match self.change {
            Change::Rate => RowReason::Nomenclature,
            Change::Regime => RowReason::Return,
        }
    }

    /// The gross taken from the advance at every rate of it.
    fn by_advance_rate(&self) -> Vec<(VatRate, Amount)> {
        let mut out: Vec<(VatRate, Amount)> = Vec::new();
        for t in &self.parts {
            // A part that changes the rate is of a known rate (`Taken::changes_rate`).
            let Some(rate) = t.from.known() else {
                continue;
            };
            match out.iter_mut().find(|(of, _)| *of == rate) {
                Some((_, gross)) => *gross += t.gross,
                None => out.push((rate, t.gross)),
            }
        }
        out
    }

    /// What the parts are at every rate of the supply.
    fn by_supply_rate(&self, rates: &VatRates) -> Result<Vec<SuppliedAtRate>> {
        let mut out: Vec<SuppliedAtRate> = Vec::new();
        for t in &self.parts {
            let vat = t.vat_at_supply_rate(rates)?;
            match out.iter_mut().find(|s| s.rate == t.to) {
                Some(s) => {
                    s.gross += t.gross;
                    s.vat += vat;
                }
                None => out.push(SuppliedAtRate {
                    rate: t.to,
                    gross: t.gross,
                    vat,
                }),
            }
        }
        Ok(out)
    }
}

/// The part of a supply at one rate that the advance covered.
struct SuppliedAtRate {
    rate: VatRate,
    gross: Amount,
    vat: Amount,
}

/// The rows of a change: those taken out of the invoice on the advance (`removed`, with the goods
/// they name) and those of the goods shipped (`added`).
struct ChangedRows {
    removed: Vec<Row>,
    named_goods: Vec<String>,
    added: Vec<Row>,
}

/// The rows of the change of the tax invoice `ti`; the inner error is the warning that says why the
/// adjustment is not drawn up.
fn changed_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    shipment: &Shipment<'_>,
    ti: &Document,
    taken: &TakenParts<'_>,
) -> Result<std::result::Result<ChangedRows, String>> {
    let (removed, named_goods) = match removed_rows(ctx, shipment.rates, ti, taken)? {
        Ok(removed) => removed,
        Err(why) => return Ok(Err(why)),
    };
    Ok(
        added_rows(ctx, shipment, ti, taken)?.map(|added| ChangedRows {
            removed,
            named_goods,
            added,
        }),
    )
}

/// The rows of an adjustment that take an advance out of its invoice, with the goods they name.
type RemovedRows = (Vec<Row>, Vec<String>);

/// The rows that take the parts `taken` out of the invoice `ti` on the advance, with the goods they
/// name; the inner error is the warning that says why the adjustment is not drawn up.
pub(super) fn removed_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    rates: &VatRates,
    ti: &Document,
    taken: &TakenParts<'_>,
) -> Result<std::result::Result<RemovedRows, String>> {
    let (lines, _) = groups::current_lines(ctx, ti, None)?;
    let mut removed: Vec<Row> = Vec::new();
    let mut named_goods: Vec<String> = Vec::new();
    // A row of the invoice has one rate, so every rate of the advance takes its own rows.
    for (rate, gross) in taken.by_advance_rate() {
        let mut want = gross;
        for line in &lines {
            if !want.is_positive() {
                break;
            }
            if line.read(InvoiceRow::F.vat_rate)? != Some(rate) {
                continue;
            }
            let part = want.min_of(groups::row_amount(line)? + groups::row_vat(line)?);
            if !part.is_positive() {
                continue;
            }
            if let Some(item) = line.read(InvoiceRow::F.item)? {
                named_goods.push(ctx.repr(&item.id().to_string())?);
            }
            removed.push(removed_row(rates, line, rate, part, taken)?);
            want -= part;
        }
        if want.is_positive() {
            return Ok(Err(other_rate_of_payment(rates, ti, (rate, want), &lines)?));
        }
    }
    Ok(Ok((removed, named_goods)))
}

/// The remark on a tax invoice `ti` on an advance without the rows (`lines`) for the part `want` of
/// the advance at the `rate` of its payment: the payment and the invoice disagree about the rate. It
/// compares the VAT of the whole invoice at the two rates. An adjustment takes the rows of the invoice out with the sign «−» (п. 23 Порядку № 1307),
/// so there is nothing to draw it up from; one of the two documents is wrong.
fn other_rate_of_payment(
    rates: &VatRates,
    ti: &Document,
    (rate, want): (VatRate, Amount),
    lines: &[Row],
) -> Result<String> {
    let mut of_invoice: Vec<String> = Vec::new();
    let (mut vat, mut gross) = (Amount::ZERO, Amount::ZERO);
    for line in lines {
        let row_vat = groups::row_vat(line)?;
        vat += row_vat;
        gross += groups::row_amount(line)? + row_vat;
        if let Some(r) = line.read(InvoiceRow::F.vat_rate)? {
            let label = r.label().to_string();
            if !of_invoice.contains(&label) {
                of_invoice.push(label);
            }
        }
    }
    Ok(format!(
        "ПН {} від {} на аванс не має рядків за ставкою авансу на {}: ставка в платежі ({}, з {} — ПДВ {}) не та, що в податковій накладній ({}, ПДВ {}). Розрахунок коригування до неї скласти нема з чого (п. 23 Порядку № 1307). Якщо правильна накладна, виправте ставку ПДВ у платежі; якщо правильний платіж — виправте накладну (п. 192.1 ПКУ) і сформуйте ПН ще раз",
        ti.number,
        ua_date(ti.date),
        money(want),
        rate.label(),
        money(gross),
        money(advance_lots::vat_in_gross(rates, gross, rate)?),
        of_invoice.join(", "),
        money(vat)
    ))
}

/// The row that takes `part` (with VAT) out of the row `line` of the invoice at the `rate` of the
/// advance. For a part of a row, the VAT is computed by the rate and the volume is the rest.
fn removed_row(
    rates: &VatRates,
    line: &Row,
    rate: VatRate,
    part: Amount,
    taken: &TakenParts<'_>,
) -> Result<Row> {
    let (r, a) = (InvoiceRow::F, AdjustmentRow::F);
    let vat = if part == groups::row_amount(line)? + groups::row_vat(line)? {
        groups::row_vat(line)?
    } else {
        advance_lots::vat_in_gross(rates, part, rate)?
    };
    let mut row = Row::new();
    // A tax invoice of the previous program gets its row as the opening balances give it. If they
    // do not, it is row 1 «Попередня оплата за договором …», and the warning asks the accountant to
    // check it.
    for f in descriptive() {
        doc_rows::copy_field(line, &mut row, f);
    }
    doc_rows::mark_taken(&mut row);
    if let Some(l) = LineRef::new(line.get_i64(groups::LINE)?) {
        doc_rows::set(&mut row, a.invoice_line, l);
    }
    // An adjustment with the code 104 holds the rows with their signs. One with the code 103 is a
    // decrease, so its rows hold the amounts it decreases by.
    let signed = |a: Amount| match taken.change {
        Change::Rate => -a,
        Change::Regime => a,
    };
    doc_rows::set(
        &mut row,
        r.amount,
        NetAmount::from_amount(signed(part - vat)),
    );
    doc_rows::set(&mut row, r.vat, signed(vat));
    doc_rows::set(&mut row, r.total, GrossAmount::from_amount(signed(part)));
    doc_rows::set(&mut row, a.reason_code, taken.reason());
    Ok(row)
}

/// The rows of the goods shipped, for every rate of the supply: the share of the shipment the
/// advance covered, with VAT computed by the rate. The inner error is the warning that says why
/// there are none.
fn added_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    shipment: &Shipment<'_>,
    ti: &Document,
    taken: &TakenParts<'_>,
) -> Result<std::result::Result<Vec<Row>, String>> {
    let source = shipment.source;
    let code = taken.reason().code();
    let Some(templates) = supply_templates(ctx, ctx.app(), source)? else {
        return Ok(Err(format!(
            "Відвантаження «{}» не дає рядків товарів: розрахунок коригування з кодом {code} до ПН {} не складено — складіть його вручну",
            ctx.repr(&source.id.to_string())?,
            ti.number
        )));
    };
    let supplied = taken.by_supply_rate(shipment.rates)?;
    // The share of the quantity the advance covered is a share of the amounts. Under a contract in
    // a foreign currency, it is a share of the currency (428 EUR of 642: 20 уп. of 30 at 900,00,
    // the remaining 10 уп. at the rate of the shipment), not of the hryvnias at two rates.
    let currency_share =
        rest_currency_share(ctx, shipment.key, shipment.step, source)?.map(Share::complement);
    let mut rows: Vec<Row> = Vec::new();
    for SuppliedAtRate { rate, gross, vat } in supplied {
        let of_rate: Vec<Template> = templates
            .iter()
            .filter(|t| VatRate::parse(&t.rate) == Some(rate))
            .cloned()
            .collect();
        let shipped = shipment.gross_at(rate);
        if of_rate.is_empty() || !shipped.is_positive() {
            return Ok(Err(format!(
                "Відвантаження «{}» не дає рядків товарів своєї ставки: розрахунок коригування з кодом {code} до ПН {} не складено — складіть його вручну",
                ctx.repr(&source.id.to_string())?,
                ti.number
            )));
        }
        let share = match currency_share {
            Some(share) => share.value(),
            None => gross.decimal() / shipped.decimal(),
        };
        rows.extend(build_rows_share(
            shipment.rates,
            of_rate,
            gross,
            vat,
            Some(share),
        )?);
    }
    if taken.change == Change::Rate {
        for row in &mut rows {
            doc_rows::set(row, AdjustmentRow::F.reason_code, RowReason::Nomenclature);
        }
    }
    Ok(Ok(rows))
}

impl Shipment<'_> {
    /// The goods shipped at a rate, with VAT.
    fn gross_at(&self, rate: VatRate) -> Amount {
        self.step
            .group
            .events
            .iter()
            .filter(|e| e.kind == EventKind::Shipment && VatRate::parse(e.rate) == Some(rate))
            .map(|e| e.gross)
            .sum()
    }

    /// The adjustment of the tax invoice `ti` dated with the shipment, without its rows.
    fn adjustment(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        ti: &Document,
        adjusts: &Adjusts,
        change: Change,
    ) -> Result<Document> {
        let h = TaxAdjustmentHeader::F;
        let mut doc = Document::new(TAX_ADJUSTMENT, *org, self.step.group.moment.date);
        match adjusts {
            Adjusts::Program => {
                doc_rows::set(&mut doc.header, h.tax_invoice, Link::new(ti.id));
                doc.based_on = Some(ti.id);
            }
            Adjusts::Previous(Some(p)) => {
                doc_rows::set(&mut doc.header, h.previous_invoice_number, p.number.clone());
                doc_rows::set(&mut doc.header, h.previous_invoice_date, p.date);
            }
            // The details of the tax invoice still have to be filled in: ЄРПН rejects the
            // adjustment until then (`tax_adjustment::adjusted`).
            Adjusts::Previous(None) => {}
        }
        let kind = match change {
            Change::Rate => AdjustmentKind::Nomenclature,
            Change::Regime => AdjustmentKind::Decrease,
        };
        doc_rows::set(&mut doc.header, h.kind, kind);
        doc_rows::set(&mut doc.header, h.reason, AdjustmentReason::Nomenclature);
        if let Some(cp) = self.key.counterparty {
            doc_rows::set(&mut doc.header, h.counterparty, Ref::new(cp));
        }
        if let Some(c) = self.key.contract {
            doc_rows::set(&mut doc.header, h.contract, Ref::new(c));
        }
        doc_rows::set(
            &mut doc.header,
            h.source_document,
            Link::new(self.source.id),
        );

        let source = ctx.repr(&self.source.id.to_string())?;
        let invoice = format!("ПН {} від {}", ti.number, ua_date(ti.date));
        doc.comment = match change {
            Change::Rate => format!(
                "Сформовано за документом {source}: аванс за {invoice} зараховано в оплату товару за іншою ставкою ПДВ (код причини 104, п. 21, 23 Порядку № 1307)"
            ),
            Change::Regime => format!(
                "Сформовано за документом {source}: аванс за {invoice} зараховано в оплату постачання в іншому режимі оподаткування — зараховану частину виведено з ПН (код причини 103), на постачання складено нову ПН (п. 201.5 ПКУ, п. 17, 21, 23 Порядку № 1307)"
            ),
        };
        Ok(doc)
    }
}

/// The tax invoice that an adjustment with the code 104 adjusts: one of the program, or one of the
/// previous program, identified by its number and date (`None` while the opening balances do not
/// give them).
enum Adjusts {
    Program,
    Previous(Option<crate::invoices::documents::tax_adjustment::PreviousInvoice>),
}

/// Under a contract in a foreign currency, the share of the shipment `source` (in the currency of
/// its contract) that the advance did not cover: the hryvnias of the uncovered rest at the rate of
/// the shipment (п. 187.1 ПКУ; П(С)БО 21 п. 5) divided by the total in the currency (214 EUR of
/// 642: 9 844,00 / (46,00 × 642)). `None` for a hryvnia contract. The quantities of the tax invoice
/// on the rest and of the new rows of the advance's adjustment follow this share, not the hryvnias
/// at two rates.
pub(super) fn rest_currency_share(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    key: ContractKey,
    step: &Step,
    source: &Document,
) -> Result<Option<Share>> {
    let currency = crate::invoices::documents::contract_currency(ctx, key.contract)?;
    if currency == module_sdk_ledger::fx::UAH {
        return Ok(None);
    }
    let total = module_sdk_ledger::vat::supply::SupplyTotalsView::of(source)?.total;
    let rest = step.delta().max_of(Amount::ZERO);
    if !total.is_positive() || rest.is_zero() {
        return Ok(Some(Share::ZERO));
    }
    let date = step.group.moment.date;
    let Some(rate) = module_sdk_ledger::fx::rate_on(ctx, &currency, date)? else {
        return Err(Error::validation(format!(
            "Немає курсу НБУ {currency} на {}: кількість товару податкової накладної за валютним договором не визначити",
            ua_date(date)
        )));
    };
    Share::new(rest.decimal() / (rate.rate.decimal() * total.decimal()))
        .map(Some)
        .map_err(|e| Error::internal(e.to_string()))
}
