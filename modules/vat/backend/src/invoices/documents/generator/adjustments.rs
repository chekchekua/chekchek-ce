//! The generator's adjustments: decreases of the first event (returns, refunds) distributed over
//! the tax invoices of the contract, and price increases of invoiced sales.

mod decrease;
mod goods;

use crate::invoices::queries::first_event::{Direction, load_of_document, load_of_key, steps};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};

use self::decrease::adjustment_drafts;
use super::lookup::{existing_of_deal, reason_of, total_of};
use super::rows::{build_rows, generic_rows};
use super::templates::{supply_templates, templates_of};
use super::{Generator, Skipped};

use crate::domain::dates::DATA_END;
use crate::invoices::documents::rows::{self as doc_rows, AdjustmentRow, ROWS};
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{TAX_ADJUSTMENT, TAX_INVOICE};
use crate::invoices::queries::first_event::{ContractKey, Step};
use crate::model::codes::{AdjustmentKind, AdjustmentReason, RowReason};
use crate::model::rates::{money, ua_date};
use crate::model::reasons::ReasonType;

impl Generator<'_, '_> {
    pub(super) fn adjustments(&mut self, key: ContractKey, step: &Step) -> Result<()> {
        let source_id = step.group.recorder;
        let amount = -step.delta();
        let source = AnyDocRef(source_id);
        let existing = existing_of_deal(self.ctx, &self.org, TAX_ADJUSTMENT, &source, key)?;
        if !existing.is_empty() {
            let issued: Amount = existing.iter().map(total_of).sum::<Result<Amount>>()?;
            let numbers: Vec<String> = existing.iter().map(|d| d.number.clone()).collect();
            self.result.skipped.push(Skipped {
                reason: if issued == amount {
                    format!(
                        "Розрахунок коригування {} уже складено на {}",
                        numbers.join(", "),
                        money(issued)
                    )
                } else {
                    format!(
                        "Розрахунок коригування {} уже складено на {}, а зменшення першої події тепер становить {}",
                        numbers.join(", "),
                        money(issued),
                        money(amount)
                    )
                },
                source_document: source_id,
                doc_id: existing.first().map(|d| d.id),
            });
            return Ok(());
        }
        let (docs, skipped) =
            adjustment_drafts(&self.ctx.read(), &self.org, key, step, &self.invoices, &[])?;
        for doc in docs {
            self.save(doc)?;
        }
        self.result.skipped.extend(skipped);
        Ok(())
    }

    /// Handles a price increase of an already invoiced sale (event `PRICE_INCREASE`, п. 192.1 ПКУ;
    /// Порядок № 1307, п. 21, 23) with an increasing adjustment of the sale's tax invoice: reason
    /// 101 (102 for the volume of services), registered by the supplier. Returns `false` if the
    /// sale has no tax invoice: the increase then gets its own tax invoice.
    pub(super) fn increase_adjustment(
        &mut self,
        key: ContractKey,
        step: &Step,
        sale: Id,
    ) -> Result<bool> {
        let Some(invoice) = invoice_of_sale(&self.ctx.read(), &self.org, key, &AnyDocRef(sale))?
        else {
            return Ok(false);
        };
        let growth = Growth::of(step);
        self.increase_of(key, step, &invoice, &growth)?;
        Ok(true)
    }

    /// The increasing adjustment of the tax invoice `invoice` for the `growth` of the price of its
    /// supply.
    pub(super) fn increase_of(
        &mut self,
        key: ContractKey,
        step: &Step,
        invoice: &Document,
        growth: &Growth,
    ) -> Result<()> {
        let source_id = step.group.recorder;
        let drawn = drawn_increases(self.ctx, &self.org, key, &AnyDocRef(source_id))?;
        if let Some(first) = drawn.first() {
            self.result.skipped.push(Skipped {
                reason: format!(
                    "Розрахунок коригування {} на збільшення уже складено",
                    first.number
                ),
                source_document: source_id,
                doc_id: Some(first.id),
            });
            return Ok(());
        }
        let doc = increase_draft(&self.ctx.read(), key, step, invoice, growth)?;
        self.save(doc)
    }
}

/// The adjustments that raise the first event by the document `source` for the deal `key`.
fn drawn_increases(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    key: ContractKey,
    source: &AnyDocRef,
) -> Result<Vec<Document>> {
    super::lookup::kept(
        existing_of_deal(ctx, org, TAX_ADJUSTMENT, source, key)?,
        |d| Ok(d.header.read(TaxAdjustmentHeader::F.kind)? != Some(AdjustmentKind::Decrease)),
    )
}

/// The increasing adjustment of the tax invoice `invoice` for the `growth` of the price of its
/// supply, not saved.
fn increase_draft(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    key: ContractKey,
    step: &Step,
    invoice: &Document,
    growth: &Growth,
) -> Result<Document> {
    let source_id = step.group.recorder;
    let source = ctx.document(&source_id)?;
    let mut qty_changed = false;
    // The rows of an adjustment of another module, named by the labels of its form.
    let app = ctx.app();
    for t in ["goods", "services"] {
        let qty = app.doc_field_label(&source.doc_type, Some(t), "qty");
        let before = app.doc_field_label(&source.doc_type, Some(t), "qtyBefore");
        for r in source.rows(t) {
            qty_changed =
                qty_changed || r.text_of("qty", &qty)? != r.text_of("qtyBefore", &before)?;
        }
    }
    let reason = if qty_changed {
        AdjustmentReason::Qty
    } else {
        AdjustmentReason::Price
    };
    let code = match reason {
        AdjustmentReason::Qty => RowReason::Qty,
        // An increase is of the price or of the quantity only.
        AdjustmentReason::Price
        | AdjustmentReason::Return
        | AdjustmentReason::AdvanceRefund
        | AdjustmentReason::Nomenclature
        | AdjustmentReason::Error
        | AdjustmentReason::HeaderError
        | AdjustmentReason::ExportBeforeDeclaration
        | AdjustmentReason::ExportToDeclaration
        | AdjustmentReason::ExportZeroRate
        | AdjustmentReason::Other => RowReason::Price,
    };
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, step.group.moment.date)?;
    let standard = rates.standard()?.code();
    // Uses the rate of the change, else the basic rate on the date.
    let rate = match growth.rate {
        Some(rate) => rate.to_string(),
        None => standard.to_string(),
    };
    let templates = match supply_templates(ctx, ctx.app(), &source)? {
        Some(lines) => lines,
        None => templates_of(ctx, &source, &rate)?,
    };
    let mut rows = if templates.is_empty() {
        generic_rows(&rates, step, "Збільшення ціни постачання")
    } else {
        build_rows(&rates, templates, growth.gross, growth.vat, true)?
    };
    for r in rows.iter_mut() {
        doc_rows::set(r, AdjustmentRow::F.reason_code, code);
    }
    let mut doc = Document::new(TAX_ADJUSTMENT, invoice.org, step.group.moment.date);
    adjustment_header(
        &mut doc,
        invoice,
        AdjustmentKind::Increase,
        reason,
        key,
        source_id,
    );
    doc.based_on = Some(invoice.id);
    doc.comment = format!(
        "Сформовано за документом {} (збільшення ціни до ПН {} від {}, п. 192.1 ПКУ)",
        ctx.repr(&source_id.to_string())?,
        invoice.number,
        ua_date(invoice.date)
    );
    *doc.rows_mut(ROWS) = rows;
    Ok(doc)
}

/// How much the price of an invoiced supply grew in its tax invoice.
pub(super) struct Growth {
    pub gross: Amount,
    pub vat: Amount,
    /// The rate code; `None` for a growth without a rate.
    pub rate: Option<&'static str>,
}

impl Growth {
    /// The growth of the first event by the step.
    fn of(step: &Step) -> Growth {
        Growth {
            gross: step.delta(),
            vat: step.delta_vat(),
            rate: step.delta_by_rate().first().map(|(rate, _, _)| *rate),
        }
    }
}

/// The header of an adjustment of the generator to the tax invoice `invoice`, in the order the
/// generator always wrote it.
pub(super) fn adjustment_header(
    doc: &mut Document,
    invoice: &Document,
    kind: AdjustmentKind,
    reason: AdjustmentReason,
    key: ContractKey,
    source: Id,
) {
    let h = TaxAdjustmentHeader::F;
    doc_rows::set(
        &mut doc.header,
        h.tax_invoice,
        module_sdk_ledger::typed::Link::new(invoice.id),
    );
    doc_rows::set(&mut doc.header, h.kind, kind);
    doc_rows::set(&mut doc.header, h.reason, reason);
    if let Some(cp) = key.counterparty {
        doc_rows::set(&mut doc.header, h.counterparty, Ref::new(cp));
    }
    if let Some(c) = key.contract {
        doc_rows::set(&mut doc.header, h.contract, Ref::new(c));
    }
    doc_rows::set(
        &mut doc.header,
        h.source_document,
        module_sdk_ledger::typed::Link::new(source),
    );
}

/// The decreases of the first event of the contract of the tax invoice `invoice` that have no
/// adjustment yet, from its date on. A return, a refund and a «Коригування реалізації» lower the
/// first event (п. 192.1 ПКУ); each needs a decreasing adjustment, which the generator draws up
/// from that document.
pub(crate) fn pending_decreases(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
) -> Result<Vec<Step>> {
    let key = contract_key_of(invoice)?;
    super::lookup::kept(decreases_from(ctx, invoice)?, |step| {
        let source = AnyDocRef(step.group.recorder);
        Ok(existing_of_deal(ctx, &invoice.org, TAX_ADJUSTMENT, &source, key)?.is_empty())
    })
}

/// The decreases of the first event of the contract of the tax invoice `invoice` from its date on.
fn decreases_from(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
) -> Result<Vec<Step>> {
    let key = contract_key_of(invoice)?;
    let end = MomentBound::end_of_day(DATA_END);
    let events = load_of_key(ctx, &invoice.org, Direction::Out, end, key)?
        .remove(&key)
        // saturate: a contract with no events: none
        .unwrap_or_default();
    let mut out = Vec::new();
    for step in steps(ctx, events)? {
        if step.delta().is_negative() && step.group.moment.date >= invoice.date {
            out.push(step);
        }
    }
    Ok(out)
}

/// The decreasing adjustment of the tax invoice `invoice` that the generator would draw up for the
/// first decrease of the first event of its contract that this invoice has no adjustment for yet (a
/// return, a refund, a decrease of the price or of the volume; with the reason and the rows of that
/// document). `None` if there is none. «Ввести на підставі» a tax invoice takes it instead of a
/// return of the whole invoice (п. 192.1 ПКУ, п. 23 Порядку № 1307).
pub(crate) fn pending_adjustment_for(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
) -> Result<Option<Document>> {
    let key = contract_key_of(invoice)?;
    for step in decreases_from(ctx, invoice)? {
        let left = decreases_left(ctx, &invoice.org, key, &step)?;
        if let Some(doc) =
            super::lookup::kept(left.drafts, |d| Ok(adjusted(d)? == Some(invoice.id)))?
                .into_iter()
                .next()
        {
            return Ok(Some(doc));
        }
    }
    Ok(None)
}

/// The adjustment that the generator would draw up for what the document `source` did to the first
/// event: for a decrease (a return, a refund, a lower price) that of the first tax invoice without
/// one, for a higher price that of the invoice of the sale (п. 192.1 ПКУ; Порядок № 1307, п. 21,
/// 23). A document that changed nothing, or whose adjustments are all drawn up, is refused with the
/// reason.
pub(crate) fn adjustment_on(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
) -> Result<Document> {
    let end = MomentBound::end_of_day(DATA_END);
    let mut drawn: Vec<Document> = Vec::new();
    for (key, events) in load_of_document(ctx, source, Direction::Out, end)? {
        for step in steps(ctx, events)? {
            if step.group.recorder != source.id || step.delta().is_zero() {
                continue;
            }
            let left = if step.delta().is_negative() {
                decreases_left(ctx, &source.org, key, &step)?
            } else {
                increase_left(ctx, source, key, &step)?
            };
            if let Some(draft) = left.drafts.into_iter().next() {
                return Ok(draft);
            }
            if left.drawn.is_empty() {
                return Err(Error::business(match left.skipped.into_iter().next() {
                    Some(why) => why.reason,
                    None => nothing_to_adjust(ctx, source)?,
                }));
            }
            drawn.extend(left.drawn);
        }
    }
    if drawn.is_empty() {
        return Err(Error::business(nothing_to_adjust(ctx, source)?));
    }
    let numbers: Vec<String> = drawn.iter().map(|d| d.number.clone()).collect();
    Err(Error::business(format!(
        "За документом «{}» уже складено розрахунок коригування {}: відкрийте його",
        ctx.repr(&source.id.to_string())?,
        numbers.join(", ")
    )))
}

/// Why a document has no adjustment: the first event of its contract is as it was.
fn nothing_to_adjust(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
) -> Result<String> {
    let mut text = format!(
        "Документ «{}» не змінив першої події за договором, тож коригувати податкову накладну не треба (п. 187.1, 192.1 ПКУ).",
        ctx.repr(&source.id.to_string())?
    );
    if ctx.app().document_has(
        &source.doc_type,
        Cap::SupplyReturn(module_sdk_ledger::settlements::Side::Customer),
    ) {
        text.push_str(" Якщо покупець — неплатник ПДВ, зобов'язання зменшують лише після повернення йому коштів (п. 192.2 ПКУ): складіть розрахунок коригування на підставі документа, яким повернули кошти.");
    }
    Ok(text)
}

/// The adjustments of a step: those the generator would still draw up, and those there already are.
struct Left {
    drafts: Vec<Document>,
    drawn: Vec<Document>,
    /// Why a part of the step gets no adjustment.
    skipped: Vec<Skipped>,
}

/// The decreasing adjustments of the step for the tax invoices that have none yet; none when those
/// drawn up cover the decrease.
fn decreases_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    key: ContractKey,
    step: &Step,
) -> Result<Left> {
    let source = AnyDocRef(step.group.recorder);
    let drawn = existing_of_deal(ctx, org, TAX_ADJUSTMENT, &source, key)?;
    let issued: Amount = drawn.iter().map(total_of).sum::<Result<Amount>>()?;
    if issued >= -step.delta() {
        return Ok(Left {
            drafts: Vec::new(),
            drawn,
            skipped: Vec::new(),
        });
    }
    let ids: Vec<Id> = drawn.iter().map(|d| d.id).collect();
    let mut done: Vec<Option<Id>> = Vec::new();
    for d in &drawn {
        done.push(adjusted(d)?);
    }
    let (docs, skipped) = adjustment_drafts(ctx, org, key, step, &[], &ids)?;
    let drafts = super::lookup::kept(docs, |d| Ok(!done.contains(&adjusted(d)?)))?;
    Ok(Left {
        drafts,
        drawn,
        skipped,
    })
}

/// The increasing adjustment of the step that raised the price of an invoiced sale. A surcharge
/// that takes an earlier payment of the buyer needs two adjustments, which only the generator draws
/// up together ([`super::surcharge`]).
fn increase_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
    key: ContractKey,
    step: &Step,
) -> Result<Left> {
    let mut left = Left {
        drafts: Vec::new(),
        drawn: drawn_increases(ctx, &source.org, key, &AnyDocRef(source.id))?,
        skipped: Vec::new(),
    };
    if !left.drawn.is_empty() {
        return Ok(left);
    }
    let what = ctx.repr(&source.id.to_string())?;
    let sale = step.group.events.iter().find_map(|e| e.adjusts);
    let invoice = match sale {
        Some(sale) => invoice_of_sale(ctx, &source.org, key, &AnyDocRef(sale))?,
        None => None,
    };
    let why = match &invoice {
        Some(_) if super::surcharge::pending_vat(ctx, source)?.is_positive() => format!(
            "«{what}» зараховує раніше отриману доплату покупця, тож розрахунків коригування два (п. 192.1 ПКУ): складіть їх разом — ПДВ → «Сформувати ПН»"
        ),
        Some(invoice) => {
            left.drafts
                .push(increase_draft(ctx, key, step, invoice, &Growth::of(step))?);
            return Ok(left);
        }
        None => format!(
            "До поставки, ціну якої збільшує «{what}», немає податкової накладної, тож коригувати нічого: складіть її — ПДВ → «Сформувати ПН» (п. 187.1, 192.1 ПКУ)"
        ),
    };
    left.skipped.push(Skipped {
        reason: why,
        source_document: source.id,
        doc_id: None,
    });
    Ok(left)
}

/// The tax invoice of a sale, without the one that brings its base up to the minimum one.
fn invoice_of_sale(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    key: ContractKey,
    sale: &AnyDocRef,
) -> Result<Option<Document>> {
    let found = super::lookup::kept(existing_of_deal(ctx, org, TAX_INVOICE, sale, key)?, |d| {
        Ok(reason_of(d)? != Some(ReasonType::MinBase))
    })?;
    Ok(found.into_iter().next())
}

/// The tax invoice that an adjustment corrects.
fn adjusted(d: &Document) -> Result<Option<Id>> {
    Ok(d.header
        .read(TaxAdjustmentHeader::F.tax_invoice)?
        .map(|r| r.id()))
}

/// The deal party and the contract of a tax invoice of the module (the key of its contract).
fn contract_key_of(invoice: &Document) -> Result<ContractKey> {
    let h = TaxInvoiceHeader::F;
    Ok(ContractKey {
        counterparty: invoice.header.read(h.counterparty)?.map(|r| r.id()),
        contract: invoice.header.read(h.contract)?.map(|r| r.id()),
    })
}
