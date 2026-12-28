//! The tax invoice draft of a step that raised the first-event cover of a contract, the tax invoice
//! «на підставі» a first-event document and the rows of a whole document.

use module_sdk_ledger::cash::DealView;
use module_sdk_ledger::document::party;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::notice::{Notice, Notices};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{AnyDocRef, FieldSet, Link, Ref, TypedRow};
use module_sdk_ledger::vat::payment;
use module_sdk_ledger::vat::supply::SupplyTotalsView;
use module_sdk_ledger::vat::{VatRate, VatRates};

use super::advance_goods::{self, PickedRow};
use super::lookup::{
    contract_name, exempt_part_pending, existing_for, first_event_invoices, kept, reason_of,
    reason_type_for, total_of,
};
use super::rate_change::rest_currency_share;
use super::rows::{build_rows, build_rows_share, generic_rows};
use super::templates::{Template, TemplateSource, templates_for, templates_of};
use super::{GenerateResult, Skipped, special};

use crate::domain::dates::DATA_END;
use crate::invoices::documents::rows::{self as doc_rows, InvoiceRow, ROWS};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{TAX_INVOICE, based_on};
use crate::invoices::queries::first_event::{self, ContractKey, Direction, EventKind, Step};
use crate::model::codes::FirstEvent;
use crate::model::rates::money;
use crate::model::reasons::ReasonType;
use crate::rules::VatRunNotice;

/// The tax invoice draft for a step that raised the first-event cover of a contract. `None`
/// when an invoice for the source document already exists (the reason is added to
/// `result.skipped`); warnings go to `result.warnings`. `picks` are the rows of the invoice for
/// payment that the accountant named for the payment of the step.
pub(crate) fn invoice_draft(
    ctx: &ReadCtx<'_>,
    org: &Id,
    key: ContractKey,
    step: &Step,
    steps: &[Step],
    result: &mut GenerateResult,
    picks: &[&PickedRow],
) -> Result<Option<Document>> {
    invoice_draft_with(ctx, (org, key), (step, steps), result, true, picks)
}

/// [`invoice_draft`] that looks for the tax invoices already drawn up only with `check_existing`.
fn invoice_draft_with(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    (org, key): (&Id, ContractKey),
    (step, steps): (&Step, &[Step]),
    result: &mut GenerateResult,
    check_existing: bool,
    picks: &[&PickedRow],
) -> Result<Option<Document>> {
    let rates = VatRates::on(ctx, step.group.moment.date)?;
    if check_existing && let Some(skipped) = already_invoiced(ctx, org, key, step)? {
        result.skipped.push(skipped);
        return Ok(None);
    }
    let draft = StepInvoice {
        ctx,
        org,
        key,
        step,
        source: ctx.document(&step.group.recorder)?,
        rates,
    };
    let goods = draft.goods(steps, picks)?;
    // For an advance without an invoice for payment, the goods are those of the nearest shipment of
    // the contract. This is a guess that the accountant checks against the contract or the order
    // before the registration (п. 201.1 «є» ПКУ: the description of the supply).
    let guessed = goods.origin == TemplateSource::Other
        && step.basis() == EventKind::Payment
        && !goods.templates.is_empty();
    let export = goods.export;
    let rows = if goods.templates.is_empty() {
        result.warnings.put(draft.without_goods_notice()?);
        draft.rows_without_goods(export)?
    } else {
        draft.rows_of_goods(goods)?
    };
    if guessed {
        result.warnings.put(draft.guessed_goods_notice()?);
    }
    draft.document(export, rows).map(Some)
}

/// The tax invoices already drawn up for the document of the step; those of type 15 on the same sale
/// (п. 188.1 ПКУ) are not part of its first event.
fn already_invoiced(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    key: ContractKey,
    step: &Step,
) -> Result<Option<Skipped>> {
    let source = step.group.recorder;
    let delta = step.delta();
    let existing = first_event_invoices(ctx, org, &AnyDocRef(source), key)?;
    let Some(first) = existing.first() else {
        return Ok(None);
    };
    let issued: Amount = existing.iter().map(total_of).sum::<Result<Amount>>()?;
    let numbers: Vec<String> = existing.iter().map(|d| d.number.clone()).collect();
    let numbers = numbers.join(", ");
    let reason = if issued == delta {
        format!(
            "Податкову накладну {numbers} уже складено на {}",
            money(issued)
        )
    } else {
        format!(
            "Податкову накладну {numbers} уже складено на {}, а перша подія тепер становить {}: скоригуйте накладну розрахунком коригування",
            money(issued),
            money(delta)
        )
    };
    Ok(Some(Skipped {
        reason,
        source_document: source,
        doc_id: Some(first.id),
    }))
}

/// The tax invoice of a step of the first event of a contract.
struct StepInvoice<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    org: &'a Id,
    key: ContractKey,
    step: &'a Step,
    /// The document of the step.
    source: Document,
    rates: VatRates,
}

/// What a tax invoice of the first event names.
struct Goods {
    templates: Vec<Template>,
    origin: TemplateSource,
    /// Export of goods.
    export: bool,
    /// The rows are the parts of the source's rows that the document covers
    /// ([`advance_goods`]), not all of them in proportion.
    parted: bool,
}

impl StepInvoice<'_> {
    fn goods(&self, steps: &[Step], picks: &[&PickedRow]) -> Result<Goods> {
        let (ctx, step) = (self.ctx, self.step);
        let (mut templates, origin) = templates_for(ctx, step, steps, &self.source)?;
        let parted = self.parted(&templates, origin, steps, picks)?;
        let by_parts = parted.is_some();
        if let Some(rows) = parted {
            templates = rows;
        }
        // Export of goods: type 07 and the zero rate, code 901 (пп. 195.1.1 ПКУ); services sold to a
        // nonresident are not «вивезення товарів» and keep their rate.
        let export = first_event::is_export(ctx, self.key)?
            && (templates.is_empty() || templates.iter().any(|t| !t.service));
        if export {
            for t in templates.iter_mut().filter(|t| !t.service) {
                t.rate = VatRate::ZeroExport.code().to_string();
            }
        }
        Ok(Goods {
            templates,
            origin,
            export,
            parted: by_parts,
        })
    }

    /// The rows that the document covers in parts of their own ([`advance_goods`]); `None`: all the
    /// rows of the source in proportion.
    fn parted(
        &self,
        templates: &[Template],
        origin: TemplateSource,
        steps: &[Step],
        picks: &[&PickedRow],
    ) -> Result<Option<Vec<Template>>> {
        match (origin, self.step.basis()) {
            (TemplateSource::Base, EventKind::Payment) => advance_goods::rows_paid(
                self.ctx,
                (self.org, self.key),
                (self.step, steps),
                &self.source,
                templates,
                picks,
            ),
            (TemplateSource::Own, EventKind::Shipment) => advance_goods::rest_of_shipment(
                self.ctx, self.org, self.key, self.step, steps, templates,
            ),
            _ => Ok(None),
        }
    }

    fn without_goods_notice(&self) -> Result<Notice> {
        Ok(Notice::new(
            VatRunNotice::GeneratedWithoutGoods,
            format!(
                "ПН на {} за документом «{}» складено без номенклатури: заповніть коди УКТ ЗЕД перед реєстрацією",
                money(self.step.delta()),
                self.ctx.repr(&self.source.id.to_string())?
            ),
        ))
    }

    fn guessed_goods_notice(&self) -> Result<Notice> {
        Ok(Notice::new(
            VatRunNotice::GeneratedGoodsGuessed,
            format!(
                "ПН на передоплату {} за документом «{}»: рахунку на оплату немає, номенклатуру підставлено умовно — з найближчої реалізації за договором. Перевірте товари за договором чи замовленням покупця і виправте рядки до реєстрації",
                money(self.step.delta()),
                self.ctx.repr(&self.source.id.to_string())?
            ),
        ))
    }

    fn rows_without_goods(&self, export: bool) -> Result<Vec<Row>> {
        let contract = contract_name(self.ctx, self.key)?;
        let description = match self.step.basis() {
            EventKind::Payment => format!("Попередня оплата за {contract}"),
            // `Step::basis` is a payment or a shipment
            EventKind::Shipment
            | EventKind::Return
            | EventKind::Offset
            | EventKind::Netting
            | EventKind::NettingAdvance
            | EventKind::Transfer
            | EventKind::Held
            | EventKind::Credit => format!("Постачання за {contract}"),
        };
        let mut rows = generic_rows(&self.rates, self.step, &description);
        if export {
            for r in &mut rows {
                doc_rows::set_taken(r, InvoiceRow::F.vat_rate, VatRate::ZeroExport);
                doc_rows::set(r, InvoiceRow::F.vat, Amount::ZERO);
            }
        }
        Ok(rows)
    }

    fn rows_of_goods(&self, goods: Goods) -> Result<Vec<Row>> {
        let qty_share = self.qty_share(&goods)?;
        let vat = self.vat_of(&goods);
        build_rows_share(
            &self.rates,
            goods.templates,
            self.step.delta(),
            vat,
            qty_share.map(Exact::decimal),
        )
    }

    /// The share of the quantity of the goods that the tax invoice states (п. 201.1 «е», «є» ПКУ);
    /// `None`: only the volume is stated.
    fn qty_share(&self, goods: &Goods) -> Result<Option<Exact>> {
        let delta = self.step.delta();
        match (goods.origin, self.step.basis()) {
            // The tax invoice of a shipment shows the quantity and the price of what it covers: the
            // whole shipment, or the remaining part of the quantity when an advance has covered a
            // part of it (2 000 кг, half paid in advance → 1 000 кг × 40,00).
            (TemplateSource::Own, EventKind::Shipment) => {
                let events = self.step.group.events.iter();
                let shipped: Amount = events
                    .filter(|e| e.kind == EventKind::Shipment)
                    .map(|e| e.gross)
                    .sum();
                if goods.parted || shipped == delta || goods.export {
                    return Ok(Some(Exact::new(Decimal::ONE)));
                }
                if !shipped.is_positive() || delta >= shipped {
                    return Ok(None);
                }
                // Under a contract in a foreign currency, the share is taken in the currency, not
                // in hryvnias, because the hryvnias of the advance and of the rest are at two
                // different rates.
                let rest = rest_currency_share(self.ctx, self.key, self.step, &self.source)?;
                Ok(Some(Exact::new(match rest {
                    Some(share) => share.value(),
                    None => delta.decimal() / shipped.decimal(),
                })))
            }
            // For an advance paid against an invoice for payment, that invoice names the goods,
            // their quantity and price, so the tax invoice states the part of the future supply the
            // advance pays for (Порядок № 1307 п. 16 пп. 4, 5). An invoice for payment of
            // 4 × 150,00 paid in full gives 4 шт × 125,00; paid half, 2 шт. An advance beyond the
            // invoice for payment has no share of it: only the volume is stated, with the warning
            // of the run.
            (TemplateSource::Base, EventKind::Payment) => {
                let to_pay: Decimal = goods.templates.iter().map(|t| t.weight.decimal()).sum();
                let within = to_pay > Decimal::ZERO && delta.decimal() <= to_pay;
                Ok(within.then(|| Exact::new(delta.decimal() / to_pay)))
            }
            _ => Ok(None),
        }
    }

    fn vat_of(&self, goods: &Goods) -> Amount {
        if goods.export && !goods.templates.iter().any(|t| t.service) {
            return Amount::ZERO;
        }
        if self.step.basis() != EventKind::Payment || goods.origin == TemplateSource::Own {
            return self.step.delta_vat();
        }
        // The VAT of an advance is that of the goods it pays for (the
        // rows of the invoice or the shipment taken as templates), at their rates (п. 193.1 ПКУ,
        // п. 16 Порядку № 1307). So 1 070,00 for medicines at 7 % is 1 000,00 + 70,00, not a share
        // of 1 070 × 20 / 120. VAT is computed from the gross of each rate, so a single rate still
        // gives «gross × 20 / 120». The posting of the payment follows the same rule
        // (`payment::vat_by_rates`).
        let lines: Vec<(String, Decimal)> = goods
            .templates
            .iter()
            .map(|t| (t.rate.clone(), t.weight.decimal()))
            .collect();
        payment::vat_by_rates(&self.rates, &lines, self.step.delta())
            .iter()
            .map(|p| p.vat)
            .sum()
    }

    fn document(&self, export: bool, rows: Vec<Row>) -> Result<Document> {
        let h = TaxInvoiceHeader::F;
        let source = self.source.id;
        let mut doc = Document::new(TAX_INVOICE, *self.org, self.step.group.moment.date);
        if let Some(cp) = self.key.counterparty {
            doc_rows::set(&mut doc.header, h.counterparty, Ref::new(cp));
        }
        if let Some(c) = self.key.contract {
            doc_rows::set(&mut doc.header, h.contract, Ref::new(c));
        }
        let first_event = if self.step.basis() == EventKind::Payment {
            FirstEvent::Payment
        } else {
            FirstEvent::Shipment
        };
        doc_rows::set(&mut doc.header, h.first_event, first_event);
        if export {
            doc_rows::set_taken(&mut doc.header, h.reason_type, ReasonType::Export);
            // Copies the customs declaration fields of the export document as they are (its header
            // uses the same names).
            for field in [
                h.customs_declaration_number.erased(),
                h.customs_declaration_date.erased(),
            ] {
                if !self.source.header.is_blank(field.as_ref()) {
                    doc_rows::copy_field(&self.source.header, &mut doc.header, field);
                }
            }
        } else if let Some(rt) = reason_type_for(self.ctx, self.key.counterparty, doc.date)? {
            doc_rows::set_taken(&mut doc.header, h.reason_type, rt);
        }
        doc_rows::set(&mut doc.header, h.source_document, Link::new(source));
        // A document that moves an advance to another contract of the buyer names in its header the
        // contract the advance left. The invoice under the new contract keeps it as the source of
        // the event; it is not entered on its basis, where the contract is that of the basis.
        let moved_here = self
            .source
            .header
            .read(h.contract)?
            .is_some_and(|c| Some(c.id()) != self.key.contract);
        doc.based_on = (!moved_here).then_some(source);
        let name = self.ctx.repr(&source.to_string())?;
        doc.comment = if self.step.group.has(EventKind::Offset) {
            format!(
                "Оплату повернутого товару зараховано в аванс наступних поставок (п. 187.1 «а» ПКУ): {name}"
            )
        } else {
            format!("Сформовано за першою подією: {name}")
        };
        *doc.rows_mut(ROWS) = rows;
        Ok(doc)
    }
}

/// The tax invoices of later shipments that a payment displaced: a payment entered with a date
/// before a shipment whose tax invoice exists (the bank statement loaded later). The first event is
/// the earlier of the two by date (п. 187.1 ПКУ), regardless of the order of entry. So the timeline
/// gives the cover to the payment, and the shipment no longer raises it by what its tax invoice
/// states. That invoice is drawn up on a day that is not the first event, and an adjustment cannot
/// correct its date (п. 21 Порядку № 1307). The remedy is a pair: a new tax invoice on the date of
/// the payment (the seller registers it, late) and an adjustment of type 20 to the displaced one
/// (п. 25 Порядку № 1307, the buyer registers it). Returns `(invoice, the part displaced)` for each
/// displaced tax invoice; an invoice that already has its adjustment of type 20 is not displaced
/// again.
pub(super) fn displaced_invoices(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    (org, key): (&Id, ContractKey),
    step: &Step,
    steps: &[Step],
) -> Result<Vec<(Document, Amount)>> {
    let mut out = Vec::new();
    let mut seen: Vec<Id> = Vec::new();
    for later in steps
        .iter()
        .filter(|s| s.group.moment > step.group.moment && s.group.recorder != step.group.recorder)
    {
        let recorder = later.group.recorder;
        // Only a shipment that the earlier payments now cover in part or in full can carry such a
        // tax invoice: it raises the cover by less than its gross.
        let gross: Amount = later
            .group
            .events
            .iter()
            .filter(|e| e.kind == EventKind::Shipment && e.gross.is_positive())
            .map(|e| e.gross)
            .sum();
        if !gross.is_positive() || seen.contains(&recorder) {
            continue;
        }
        let raised: Amount = steps
            .iter()
            .filter(|s| s.group.recorder == recorder)
            .map(|s| s.delta().max_of(Amount::ZERO))
            .sum();
        if raised >= gross {
            continue;
        }
        seen.push(recorder);
        // A consolidated tax invoice (п. 201.4 ПКУ) covers the shipments of a month by design, and
        // its advances are drawn up separately (п. 19 Порядку № 1307). An invoice already adjusted
        // by type 20 no longer counts in the books of the operation.
        let candidates: Vec<Document> = first_event_invoices(ctx, org, &AnyDocRef(recorder), key)?
            .into_iter()
            .filter(|d| d.header.blank_at(TaxInvoiceHeader::F.consolidated))
            .collect();
        if candidates.iter().map(total_of).sum::<Result<Amount>>()? <= raised {
            continue;
        }
        let mut existing = Vec::new();
        for d in candidates {
            let mut redundant = false;
            for a in crate::invoices::documents::common::adjustments_of(ctx, &d.id, None)? {
                redundant |= crate::invoices::documents::tax_adjustment::is_redundant(&a)?;
            }
            if !redundant {
                existing.push(d);
            }
        }
        let issued: Amount = existing.iter().map(total_of).sum::<Result<Amount>>()?;
        if issued > raised {
            let mut left = issued - raised;
            for d in existing {
                let part = total_of(&d)?.min_of(left);
                left -= part;
                if part.is_positive() {
                    out.push((d, part));
                }
            }
        }
    }
    Ok(out)
}

/// The reason «на підставі» a payment draws up no tax invoice when the payment displaced the tax
/// invoices of later shipments ([`displaced_invoices`]): «Сформувати ПН» draws up the pair.
fn displaced_reason(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    (org, key): (&Id, ContractKey),
    step: &Step,
    steps: &[Step],
) -> Result<Option<String>> {
    let displaced = displaced_invoices(ctx, (org, key), step, steps)?;
    if displaced.is_empty() {
        return Ok(None);
    }
    let payment = ctx.repr(&step.group.recorder.to_string())?;
    let amount: Amount = displaced.iter().map(|(_, a)| *a).sum();
    let invoices: Vec<String> = displaced
        .iter()
        .map(|(d, _)| {
            format!(
                "{} від {}",
                d.number,
                module_sdk_ledger::kernel::format_date_ua(d.date)
            )
        })
        .collect();
    Ok(Some(format!(
        "Податкову накладну {} складено датою відвантаження, а першою подією стала оплата «{payment}» — вона раніша за датою (п. 187.1 ПКУ), податкові зобов'язання на {} виникли датою оплати. Дату наявної ПН розрахунком коригування не виправляють (п. 21 Порядку № 1307): «Сформувати ПН» складе пару — ПН датою оплати (реєструє продавець, із запізненням) і розрахунок коригування з типом причини 20 до зайвої ПН (реєструє покупець, п. 25 Порядку № 1307)",
        invoices.join(", "),
        money(amount.min_of(step.delta()))
    )))
}

/// A tax invoice «на підставі» a first-event document (a sale, a customer payment) for the part of
/// the first event raised by the document that is not covered yet. It is built exactly as
/// `vat.taxInvoice.generate` would build it.
pub fn draft_for_source(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
) -> Result<(Document, Notices)> {
    let events = first_event::load_of_document(
        ctx,
        source,
        Direction::Out,
        MomentBound::Through(source.moment()),
    )?;
    for (key, list) in events {
        let steps = first_event::steps(ctx, list)?;
        // A return credited as an advance has two steps: the tax invoice is for the rising one.
        let mine = || steps.iter().filter(|s| s.group.recorder == source.id);
        let step = mine()
            .find(|s| s.delta().is_positive())
            .or_else(|| mine().next());
        if let Some(step) = step {
            return draft_of_step(ctx, source, key, step, &steps);
        }
    }

    if let Some(doc) = free_supply_draft(ctx, source)? {
        return Ok((doc, Notices::default()));
    }
    Err(Error::business(if source.is_posted() {
        based_on::text_c3(ctx, source)?
    } else {
        based_on::text_c1(&ctx.repr(&source.id.to_string())?)
    }))
}

/// [`draft_for_source`] for the step of the document in the first event of its contract.
fn draft_of_step(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
    key: ContractKey,
    step: &Step,
    steps: &[Step],
) -> Result<(Document, Notices)> {
    let name = ctx.repr(&source.id.to_string())?;
    if !step.delta().is_positive() {
        return Err(Error::business(format!(
            "Документ «{name}» не збільшує першу подію з ПДВ за {}: її вже покрито попередніми відвантаженнями або оплатами, податкова накладна не потрібна",
            contract_name(ctx, key)?
        )));
    }
    if step.basis() == EventKind::Payment {
        check_payment_is_advance(ctx, source, key, step)?;
    }

    let mut result = GenerateResult {
        created: Vec::new(),
        skipped: Vec::new(),
        warnings: Notices::default(),
        corrections: Vec::new(),
    };
    // A mixed sale of taxed and exempt goods gives two tax invoices (п. 17 Порядку № 1307): the
    // first one created «на підставі» takes the taxed rows, the second one the exempt rows.
    let exempt_part = exempt_part_pending(ctx, source)?;
    let draft = invoice_draft_with(
        ctx,
        (&source.org, key),
        (step, steps),
        &mut result,
        !exempt_part,
        &[],
    )?;
    let Some(mut doc) = draft else {
        return Err(Error::business(match result.skipped.into_iter().next() {
            Some(skipped) => skipped.reason,
            None => format!("Податкову накладну за «{name}» уже складено"),
        }));
    };
    let (exempt, taxed) = split_exempt(std::mem::take(doc.rows_mut(ROWS)))?;
    *doc.rows_mut(ROWS) = if exempt_part || taxed.is_empty() {
        exempt
    } else {
        taxed
    };
    Ok((doc, result.warnings))
}

/// Refuses the tax invoice on a payment that is no advance or that displaced the tax invoices of
/// later shipments. The timeline of the contract after the payment shows whether it is dated before
/// a shipment whose tax invoice exists.
fn check_payment_is_advance(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
    key: ContractKey,
    step: &Step,
) -> Result<()> {
    let end = MomentBound::end_of_day(module_sdk_ledger::kernel::dates::OPEN_END);
    let events = first_event::load_of_document(ctx, source, Direction::Out, end)?.remove(&key);
    let Some(all) = events.map(first_event::walk) else {
        return Ok(());
    };
    let mine = || all.iter().filter(|s| s.group.recorder == source.id);
    // An increase of the price entered after the payment on its date takes the money first
    // (`first_event::price_increase`): it gets an adjustment, and the payment is no advance.
    if mine().next().is_some_and(|s| !s.delta().is_positive()) {
        return Err(Error::business(format!(
            "Оплата «{}» покриває збільшення ціни того самого дня за {}: податкова накладна на аванс не потрібна, «Сформувати ПН» складе розрахунок коригування до накладної реалізації (п. 192.1 ПКУ)",
            ctx.repr(&source.id.to_string())?,
            contract_name(ctx, key)?
        )));
    }
    if let Some(step) = mine().find(|s| s.delta() == step.delta())
        && let Some(reason) = displaced_reason(ctx, (&source.org, key), step, &all)?
    {
        return Err(Error::business(reason));
    }
    Ok(())
}

/// The tax invoice at the zero price of a document whose rows are supplied free of charge (a
/// service of a sale marked «Безоплатно»): it raises no first event itself, but the recipient gets
/// the tax invoice (Порядок № 1307 п. 15). The type 15 invoice on the excess is left to the
/// generator.
fn free_supply_draft(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
) -> Result<Option<Document>> {
    let free = special::free_lines_of(ctx, source)?;
    if !source.is_posted() || free.is_empty() {
        return Ok(None);
    }
    let issued = kept(
        existing_for(ctx, &source.org, TAX_INVOICE, &AnyDocRef(source.id))?,
        |d| Ok(reason_of(d)? != Some(ReasonType::MinBase)),
    )?;
    if let Some(d) = issued.first() {
        return Err(Error::business(format!(
            "Податкову накладну {} за «{}» уже складено",
            d.number,
            ctx.repr(&source.id.to_string())?
        )));
    }
    // The deal of the sale, through the view of the core.
    let deal = DealView::read(&source.header)?;
    let Some(recipient) = deal.counterparty else {
        return Ok(None);
    };
    let deal = (recipient.id(), deal.contract.map(|c| c.id()));
    special::free_supply_draft(ctx, source, deal, source.date, free)
}

/// Rows of a tax invoice for a whole document with item rows (e.g. an incoming tax invoice
/// for a purchase): the gross amount and VAT are distributed over the item rows, quantities
/// are kept.
pub fn rows_for_document(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
    gross: Amount,
    vat: Amount,
) -> Result<Vec<Row>> {
    let rates = VatRates::on(ctx, source.date)?;
    let templates = templates_of(ctx, source, rates.standard()?.code())?;
    if templates.is_empty() || !gross.is_positive() {
        return Ok(Vec::new());
    }
    build_rows(&rates, templates, gross, vat, true)
}

/// Rows of a tax invoice for the part `gross` (with `vat`) of a document of `whole` with VAT: that
/// part of the quantity at the price of supply, as in the tax invoice for the remainder of a
/// shipment above an advance (п. 201.1 «е», «є» ПКУ; п. 16 пп. 4, 5 Порядку № 1307). It serves the
/// incoming tax invoice for the remainder of a purchase above an advance with a registered invoice.
/// For the whole document, see [`rows_for_document`].
pub fn rows_for_part(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
    gross: Amount,
    vat: Amount,
    whole: Amount,
) -> Result<Vec<Row>> {
    if gross >= whole || !whole.is_positive() {
        return rows_for_document(ctx, source, gross, vat);
    }
    let rates = VatRates::on(ctx, source.date)?;
    let templates = templates_of(ctx, source, rates.standard()?.code())?;
    if templates.is_empty() || !gross.is_positive() {
        return Ok(Vec::new());
    }
    build_rows_share(
        &rates,
        templates,
        gross,
        vat,
        Some(gross.decimal() / whole.decimal()),
    )
}

/// Rows of the supplier's tax invoice on the advance `payment`: the part `gross` (with `vat`) of
/// the rows of the supplier's invoice that the payment pays, else one row for every rate of the
/// advance, described as such.
pub fn rows_for_advance(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    payment: &Document,
    gross: Amount,
    vat: Amount,
) -> Result<Vec<Row>> {
    if !gross.is_positive() {
        return Ok(Vec::new());
    }
    let supplier = party::deal_party_id(ctx.app(), payment)?;
    let paid = match supplier {
        Some(cp) => {
            let side = Side::Supplier;
            payment::paid_goods(ctx, payment, side, &cp)?
        }
        None => None,
    };
    if let Some(invoice) = paid {
        let whole = SupplyTotalsView::of(&invoice)?.total;
        let rows = rows_for_part(ctx, &invoice, gross, vat, whole)?;
        if !rows.is_empty() {
            return Ok(rows);
        }
    }
    use crate::invoices::queries::first_event::{Direction, load_of_document, walk};
    let rates = VatRates::on(ctx, payment.date)?;
    let events = load_of_document(
        ctx,
        payment,
        Direction::In,
        MomentBound::end_of_day(DATA_END),
    )?;
    let step = events
        .into_values()
        .flat_map(walk)
        .find(|s| s.group.recorder == payment.id && s.delta().is_positive());
    Ok(match step {
        Some(step) => generic_rows(&rates, &step, "Попередня оплата"),
        None => Vec::new(),
    })
}

/// Separates the rows exempt from VAT from the others and returns `(exempt, taxed)`: exempt
/// supplies go to a separate tax invoice (п. 17 Порядку № 1307). A malformed stored rate is an
/// error naming the field, not a taxed row.
pub(super) fn split_exempt(rows: Vec<Row>) -> Result<(Vec<Row>, Vec<Row>)> {
    let (mut exempt, mut taxed) = (Vec::new(), Vec::new());
    for r in rows {
        if r.read(InvoiceRow::F.vat_rate)? == Some(VatRate::Exempt) {
            exempt.push(r);
        } else {
            taxed.push(r);
        }
    }
    Ok((exempt, taxed))
}
