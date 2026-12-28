//! `vat.taxInvoice.generate {org, period}`: creates drafts of tax invoices (and decreasing
//! adjustments for returns and refunds) by the first event rule for every contract.
//!
//! Each document of the period whose events raise the first-event cover of a contract gets a tax
//! invoice for the increase, dated with the event date. Its rows come, in this order, from the
//! event document itself, from the document it was created from (`basedOn`), or from the nearest
//! shipment of the contract; failing that, a generic row «Попередня оплата…» is used. The increase
//! is distributed over the rows proportionally, and VAT is split from the gross amount, so the
//! invoice totals equal the first event exactly.
//!
//! A document that lowers the cover gets adjustments that decrease liabilities. The tax invoices of
//! the original supply come first: those issued for the document the return or refund refers to
//! (`header.sale`, `basedOn` and the document that one was based on). Any remainder goes to the
//! latest other tax invoices of the contract that still have an open amount.
//!
//! Generation is idempotent: a document that already has a (non-deleted) invoice or adjustment
//! pointing to it in `sourceDocument` (or `sourceDocuments`) is skipped with a reason.
//!
//! Special cases:
//! * **export** (contract `vatMode = export`, whatever the residence of the buyer; a nonresident
//!   under another contract — [`nonresident`]; п. 187.1, пп. 195.1.1 ПКУ):
//!   the tax invoice of type 07 at the zero rate `0_export` (код 901), dated with the customs
//!   declaration; prepayments give none (see [`crate::invoices::queries::first_event`]);
//! * **retail** (`retail.sales_report`; п. 201.4 ПКУ, п. 12, 14, 17 Порядку № 1307): one
//!   tax invoice of type 11 per day (per organization, per store or per Z-report — the group the
//!   module of the Z-report tells by its policy, `module_sdk_ledger::vat::daily_invoice`) for all
//!   Z-reports of the day, a separate one for exempt supplies; a return of an earlier day is
//!   adjusted against the invoice of the day of the sale (`attrs.saleDate`);
//! * **minimum base** (event `min_base`, п. 188.1 ПКУ): a tax invoice of type 15 for the
//!   excess of the purchase price over the price of supply, the payer is its recipient;
//! * **conditional supply** (event `conditional`, п. 198.5 ПКУ): one consolidated tax
//!   invoice of type 13 dated with the last day of the month;
//! * **refund of a prepayment past the term** (п. 192.1 абз. 2, п. 198.5 ПКУ): one
//!   consolidated tax invoice of type 13 «на себе» dated with the last day of the month
//!   ([`refund_self`]);
//! * **annual recalculation of the share** (п. 199.4 ПКУ, `crate::vat_return::share_recalc`): an
//!   adjustment to every consolidated tax invoice of type 08 code 2 of the recalculation, dated
//!   with the recalculation.

mod adjustments;
pub mod advance_goods;
mod continuous;
mod draft;
mod excess;
mod lookup;
mod nonresident;
mod not_charged;
pub(crate) mod partial;
mod rate_change;
mod refund_self;
mod retail;
mod rows;
mod share_recalc;
mod special;
mod stale;
mod surcharge;
mod templates;
mod used_purchases;

pub(crate) use adjustments::{adjustment_on, pending_adjustment_for, pending_decreases};
pub use draft::{draft_for_source, rows_for_advance, rows_for_document, rows_for_part};
pub(crate) use lookup::{
    decrease_order, exempt_part_pending, existing_for, existing_of_deal, first_event_invoices,
    kept, posted_of_contract, sale_of, special_invoices_for, special_invoices_of_month,
    tax_invoice_sources,
};

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

use crate::invoices::documents::separate_goods::separate_goods_warnings;
use advance_goods::PickedRow;
use continuous::{Continuous, continuous_of};
pub(crate) use continuous::{Rhythm, rhythm_of};
use draft::invoice_draft;
use lookup::reason_type_for;
use retail::RetailKey;

use crate::invoices::documents::rows::{InvoiceRow, ROWS};
use crate::invoices::documents::tax_adjustment::{TaxAdjustmentHeader, describe_by_invoice};
use crate::invoices::documents::{TAX_ADJUSTMENT, TAX_INVOICE};
use crate::invoices::queries::first_event::{self, ContractKey, DecreaseDate, Direction, Step};
use crate::model::rates::ua_date;
use crate::model::reasons::ReasonType;
use crate::model::sources::is_retail_report;
use crate::rules::VatRunNotice;
use module_sdk_ledger::notice::Notice;

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatGenerateSkipped")]
pub struct Skipped {
    pub reason: String,
    pub source_document: Id,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc_id: Option<Id>,
}

/// Params of the receipt notice for a skipped source: the source and its document.
#[derive(Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkippedSource {
    source_document: Id,
    #[serde(default)]
    doc_id: Option<Id>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "VatGenerateResult")]
pub struct GenerateResult {
    /// The saved documents (the `Document` envelope) with `signedTotal` and `signedVat`: the total
    /// and the VAT, signed by how they change the liabilities, by the rule of the lines of
    /// `vat.erpnStatus.list` («+» for ПН and increasing РК, «−» for decreasing РК, by the sign of
    /// the rows for «Зміна номенклатури», 0 for «Виправлення без зміни суми»; п. 192.1 ПКУ).
    pub created: Vec<Value>,
    pub skipped: Vec<Skipped>,
    /// The notices of the run, with codes from the catalogue (`crate::rules::VatRunNotice`; a saved
    /// document without its mandatory details gets the notices of its form,
    /// `crate::rules::VatNotice`).
    pub warnings: module_sdk_ledger::notice::Notices,
    /// The drafts of the clarifying calculations for the filed months the run changed
    /// (`crate::vat_return::documents::vat_correction::draft_for`); absent when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub corrections: Vec<Value>,
}

/// The field of a message of [`Generated`] that is a skipped source (its `params`: the
/// `sourceDocument` and the `docId` of [`Skipped`]).
const SKIPPED: &str = "skipped";

module_sdk_ledger::receipt! {
    /// What `vat.taxInvoice.generate` wrote: the saved documents (the tax invoices and adjustments,
    /// then the drafts of the clarifying calculations), and what the run computed while holding the
    /// writer: the sources it skipped (`skipped`: the message is the reason, `params` holds the
    /// source and the existing document) and its warnings (`warnings`, notices of the catalogues).
    /// [`answer`] builds the response from it.
    pub struct Generated {
        pub created: Vec<Id>,
        pub skipped: module_sdk_ledger::usecase::Messages,
        pub warnings: module_sdk_ledger::usecase::Notices,
        pub corrections: Vec<Id>,
    }
}

impl Generated {
    fn of(created: Vec<Id>, result: GenerateResult, corrections: Vec<Id>) -> Result<Generated> {
        let skipped = one_per_document(result.skipped)
            .into_iter()
            .map(|s| {
                Ok(
                    FieldError::new(SKIPPED, s.reason).with_params(&SkippedSource {
                        source_document: s.source_document,
                        doc_id: s.doc_id,
                    })?,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Generated {
            created,
            skipped: module_sdk_ledger::usecase::Messages::new(skipped),
            warnings: result.warnings.into(),
            corrections,
        })
    }
}

/// The skipped sources, those of one drawn-up document as one: a consolidated tax invoice has a
/// source per purchase, and the accountant reads that it is drawn up once.
fn one_per_document(skipped: Vec<Skipped>) -> Vec<Skipped> {
    let mut said = BTreeSet::new();
    skipped
        .into_iter()
        .filter(|s| {
            s.doc_id
                .is_none_or(|doc| said.insert((doc, s.reason.clone())))
        })
        .collect()
}

/// Builds the response of `vat.taxInvoice.generate` from its receipt: the saved documents as the
/// database holds them now (in the API representation), the skipped sources and the warnings of the
/// run.
pub fn answer(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    done: &Generated,
) -> Result<GenerateResult> {
    let json_of = |id: &Id| -> Result<Value> { ctx.document_json(&ctx.document(id)?) };
    let mut skipped = Vec::new();
    for n in &done.skipped {
        let source: SkippedSource = n.params_as()?;
        skipped.push(Skipped {
            reason: n.message.clone(),
            source_document: source.source_document,
            doc_id: source.doc_id,
        });
    }
    let warnings = done.warnings.notices().clone();
    // Signs the sums of a created document by the same rule as the register.
    let signed_json_of = |id: &Id| -> Result<Value> {
        let doc = ctx.document(id)?;
        let (vat, total) = crate::invoices::registers::erpn::status_lines::signed_amounts(&doc)?;
        let mut v = ctx.document_json(&doc)?;
        let obj = v
            .as_object_mut()
            .ok_or_else(|| Error::internal(format!("Документ {id} не подається об'єктом JSON")))?;
        obj.insert("signedTotal".into(), serde_json::to_value(total)?);
        obj.insert("signedVat".into(), serde_json::to_value(vat)?);
        Ok(v)
    };
    Ok(GenerateResult {
        created: done
            .created
            .iter()
            .map(signed_json_of)
            .collect::<Result<_>>()?,
        skipped,
        warnings,
        corrections: done
            .corrections
            .iter()
            .map(json_of)
            .collect::<Result<_>>()?,
    })
}

struct Generator<'c, 'a> {
    ctx: &'c mut WriteCtx<'a>,
    org: Id,
    post: bool,
    /// The sources the run skipped and its warnings (`created` and `corrections` stay empty: the
    /// response reads them through [`Generated`]).
    result: GenerateResult,
    /// The documents saved by this run, in the order of the saves.
    created: Vec<Id>,
    /// Tax invoices saved by this run.
    invoices: Vec<Id>,
    /// The rows of the invoices for payment that the accountant named for the payments, and those
    /// of them whose payment got its tax invoice.
    picks: Vec<PickedRow>,
    picked: std::collections::BTreeSet<Id>,
    /// The months of the documents this run posted; a month whose return is filed gets a clarifying
    /// calculation.
    posted_months: std::collections::BTreeSet<Period>,
}

impl Generator<'_, '_> {
    fn save(&mut self, mut doc: Document) -> Result<()> {
        // An adjustment is posted after its tax invoice (the check of its form), so one to a draft
        // stays a draft too: a run never fails for the invoice somebody has yet to complete.
        let to_draft = if doc.doc_type == TAX_ADJUSTMENT {
            match doc.header.read(TaxAdjustmentHeader::F.tax_invoice)? {
                Some(ti) => self.ctx.document_opt(&ti.id())?.filter(|d| !d.is_posted()),
                None => None,
            }
        } else {
            None
        };
        if doc.doc_type == TAX_ADJUSTMENT {
            describe_by_invoice(&self.ctx.read(), &mut doc)?;
        }
        let saved = self
            .ctx
            .save_document(doc, self.post && to_draft.is_none())?;
        if let Some(ti) = to_draft.filter(|_| self.post) {
            self.result.warnings.put(Notice::new(
                VatRunNotice::AdjustmentOfDraftInvoice,
                format!(
                    "РК {} від {} — чернетка: ПН {} від {}, яку він коригує, ще не проведено. Доповніть і проведіть ПН, потім проведіть розрахунок коригування",
                    saved.number,
                    ua_date(saved.date),
                    ti.number,
                    ua_date(ti.date)
                ),
            ));
        }
        if saved.doc_type == TAX_INVOICE {
            self.invoices.push(saved.id);
        }
        if saved.status == DocStatus::Posted {
            self.posted_months.insert(Period::of(saved.date));
        }
        // ЄРПН rejects a document without the code of goods / services (or without the unit)
        // (п. 201.1 ПКУ), so the run reports it right away, as the form of the document does on
        // save. An invoice without nomenclature has its own warning «складено без номенклатури».
        let generic = saved.doc_type == TAX_INVOICE
            && saved
                .rows(ROWS)
                .iter()
                .all(|r| r.blank_at(InvoiceRow::F.item));
        let missing: Vec<module_sdk_ledger::notice::Notice> = if generic {
            Vec::new()
        } else {
            let mut w =
                crate::invoices::documents::rows::registration_warnings(&self.ctx.read(), &saved)?;
            // The quantity and the price of a tax invoice (п. 201.1 «е», «є» ПКУ): an invoice on an
            // advance with the goods but without them.
            if saved.doc_type == TAX_INVOICE {
                w.extend(crate::invoices::documents::rows::quantity_price_warnings(
                    &saved,
                )?);
                w.extend(separate_goods_warnings(&self.ctx.read(), &saved)?);
            }
            w
        };
        // Adds the notices of the saved document's form, each with its code and prefixed with the
        // document's number and date.
        for w in &missing {
            self.result.warnings.put(crate::rules::notices::retold(
                w,
                format!(
                    "{} від {}: {}",
                    saved.number,
                    ua_date(saved.date),
                    w.message()
                ),
            )?);
        }
        self.created.push(saved.id);
        Ok(())
    }

    fn invoice(&mut self, key: ContractKey, step: &Step, steps: &[Step]) -> Result<()> {
        let read = self.ctx.read();
        // Finds the tax invoices of later shipments that this payment displaced. The shipment may
        // fall into a later month than the run (a payment of February entered after the tax invoice
        // of a shipment of March), so this reads the timeline of the contract beyond the period, as
        // the tax invoice «на підставі» a payment does.
        let displaced = if step.basis() == first_event::EventKind::Payment {
            let all = match first_event::load(
                &read,
                &self.org,
                Direction::Out,
                MomentBound::end_of_day(module_sdk_ledger::kernel::dates::OPEN_END),
                Some(key),
            )?
            .remove(&key)
            {
                Some(events) => first_event::walk(events),
                // No events of the contract through the open end: none after the period either.
                None => Vec::new(),
            };
            match all
                .iter()
                .find(|s| s.group.recorder == step.group.recorder && s.delta() == step.delta())
            {
                Some(mine) => draft::displaced_invoices(&read, (&self.org, key), mine, &all)?,
                None => draft::displaced_invoices(&read, (&self.org, key), step, steps)?,
            }
        } else {
            Vec::new()
        };
        let source = step.group.recorder;
        let picks: Vec<&PickedRow> = self.picks.iter().filter(|p| p.source == source).collect();
        let draft = invoice_draft(&read, &self.org, key, step, steps, &mut self.result, &picks)?;
        let Some(doc) = draft else {
            return Ok(());
        };
        if step.basis() == first_event::EventKind::Payment {
            self.picked.insert(source);
        }
        if !displaced.is_empty() {
            let numbers: Vec<String> = displaced
                .iter()
                .map(|(d, _)| {
                    format!(
                        "{} від {}",
                        d.number,
                        module_sdk_ledger::kernel::format_date_ua(d.date)
                    )
                })
                .collect();
            self.result.warnings.put(Notice::new(
                VatRunNotice::PaymentDisplacedInvoice,
                format!(
                    "Першою подією стала оплата «{}», а ПН {} складено датою відвантаження (п. 187.1 ПКУ): складено ПН датою оплати — її реєструє продавець, із запізненням і штрафом (ст. 120-1 ПКУ), — і розрахунок коригування з типом причини 20 до зайвої ПН, який реєструє покупець (п. 25 Порядку № 1307)",
                    read.repr(&step.group.recorder.to_string())?,
                    numbers.join(", ")
                ),
            ));
        }
        let first = self.invoices.len();
        self.invoice_rows(doc)?;
        if let Some(correct) = self.invoices.get(first).copied() {
            for (invoice, part) in displaced {
                self.redundant_adjustment(&invoice, part, correct)?;
            }
        }
        Ok(())
    }

    /// The adjustment of type 20 to a tax invoice a payment displaced (Порядок № 1307 п. 25): all
    /// the rows of the invoice with «−» (code 301) and the correct invoice in the information
    /// field; the buyer registers it. It is dated the day it is drawn up, that is, the working
    /// date, the day the error is found (e.g. the tax invoice of 20.03, the adjustment of 25.04;
    /// п. 25 names no date, and п. 22 of the same Порядок dates the correction of an error «на дату
    /// виявлення такої помилки» — **(unverified)**), and never before the invoice. The VAT returns
    /// leave the redundant invoice out of its period, whatever the month of the adjustment. If only
    /// a part of an invoice is displaced, the program does not adjust it, and the warning says so.
    fn redundant_adjustment(
        &mut self,
        invoice: &Document,
        part: Amount,
        correct: Id,
    ) -> Result<()> {
        use crate::model::codes::{AdjustmentKind, AdjustmentReason};
        let total = lookup::total_of(invoice)?;
        if part != total {
            self.result.warnings.put(Notice::new(
                VatRunNotice::DisplacedInvoicePart,
                format!(
                    "ПН {} від {} складено датою відвантаження на {}, а оплата покрила лише {}: розрахунок коригування з типом причини 20 до частини накладної програма не складає — складіть його вручну (п. 25 Порядку № 1307)",
                    invoice.number,
                    ua_date(invoice.date),
                    crate::model::rates::money(total),
                    crate::model::rates::money(part)
                ),
            ));
            return Ok(());
        }
        let h = TaxAdjustmentHeader::F;
        let ih = crate::invoices::documents::tax_invoice::TaxInvoiceHeader::F;
        let drawn = invoice.date.max(self.ctx.today());
        let mut doc = Document::new(TAX_ADJUSTMENT, self.org, drawn);
        crate::invoices::documents::rows::set(
            &mut doc.header,
            h.tax_invoice,
            module_sdk_ledger::typed::Link::new(invoice.id),
        );
        crate::invoices::documents::rows::set(&mut doc.header, h.kind, AdjustmentKind::Decrease);
        crate::invoices::documents::rows::set(&mut doc.header, h.reason, AdjustmentReason::Error);
        crate::invoices::documents::rows::set(&mut doc.header, h.redundant, true);
        crate::invoices::documents::rows::set(
            &mut doc.header,
            h.correct_invoice,
            module_sdk_ledger::typed::Link::new(correct),
        );
        for key in [ih.counterparty.erased(), ih.contract.erased()] {
            crate::invoices::documents::rows::fill_field(&invoice.header, &mut doc.header, key);
        }
        doc.based_on = Some(invoice.id);
        doc.comment = format!(
            "Розрахунок коригування до зайво складеної ПН {} (тип причини 20, п. 25 Порядку № 1307)",
            invoice.number
        );
        // An adjustment to an invoice with an earlier one bears no rows (п. 25 абз. 9).
        let read: &ReadCtx<'_> = self.ctx;
        let earlier = crate::invoices::documents::tax_adjustment::earlier_of_redundant(read, &doc)?;
        if earlier.is_none() {
            *doc.rows_mut(ROWS) =
                crate::invoices::documents::tax_adjustment::redundant_rows(invoice)?;
        }
        self.save(doc)
    }

    /// Saves the tax invoice of a step, keeping the supplies exempt from VAT apart; for a
    /// nonresident outside an export, it also keeps the goods and the services apart (types 02 and
    /// 21, [`nonresident::split`]).
    fn invoice_rows(&mut self, doc: Document) -> Result<()> {
        let mut warnings = Vec::new();
        let parts = {
            let read: &ReadCtx<'_> = self.ctx;
            nonresident::split(read, self.org, doc, &mut warnings)?
        };
        self.result.warnings.extend(warnings);
        for part in parts {
            self.invoice_rows_exempt(part)?;
        }
        Ok(())
    }

    /// [`Self::invoice_rows`] of one invoice: the supplies exempt from VAT apart.
    fn invoice_rows_exempt(&mut self, mut doc: Document) -> Result<()> {
        // Supplies exempt from VAT go to a separate tax invoice (п. 17 Порядку № 1307): a sale of
        // taxed and exempt goods gives two invoices on the same first event.
        let (exempt, taxed) = draft::split_exempt(std::mem::take(doc.rows_mut(ROWS)))?;
        if exempt.is_empty() || taxed.is_empty() {
            *doc.rows_mut(ROWS) = if exempt.is_empty() { taxed } else { exempt };
            return self.save(doc);
        }
        let mut second = Document::new(TAX_INVOICE, self.org, doc.date);
        second.header = doc.header.clone();
        second.based_on = doc.based_on;
        second.comment = doc.comment.clone();
        *doc.rows_mut(ROWS) = taxed;
        *second.rows_mut(ROWS) = exempt;
        self.save(doc)?;
        self.save(second)
    }

    /// Consolidated tax invoices of the contracts with continuous supply (п. 201.4 ПКУ): one for
    /// each buyer that is a VAT payer, one for all the non-payers. Returns these contracts.
    fn continuous_supplies(
        &mut self,
        period: Period,
        walked: &[(ContractKey, Vec<Step>)],
    ) -> Result<Vec<ContractKey>> {
        let mut handled: Vec<ContractKey> = Vec::new();
        let mut non_payers: Vec<Continuous> = Vec::new();
        for (key, steps) in walked {
            let mut warnings = Vec::new();
            let supply = continuous_of(self.ctx, *key, steps, period, &mut warnings)?;
            self.result.warnings.extend(warnings);
            let Some(supply) = supply else { continue };

            handled.push(*key);
            if reason_type_for(self.ctx, key.counterparty, period.last_day())?
                == Some(ReasonType::NonPayer)
            {
                non_payers.push(supply);
            } else {
                self.consolidated(period, std::slice::from_ref(&supply), false, walked)?;
            }
        }
        if !non_payers.is_empty() {
            self.consolidated(period, &non_payers, true, walked)?;
        }
        Ok(handled)
    }

    /// The tax invoices and adjustments of one contract for the steps of its first event in the
    /// month.
    fn invoices_of_contract(
        &mut self,
        key: ContractKey,
        steps: &[Step],
        period: Period,
        policy: &AccountingPolicy,
    ) -> Result<()> {
        // Computes the lots of the advance before every shipment of the month that offsets it, in
        // one walk of the contract.
        let mut offsetting = rate_change::offsetting(self.ctx, &self.org, key, steps, period)?;
        // Z-reports of one day are grouped. The groups of earlier days are issued before a
        // decrease, so that a return can be adjusted against the invoice of its sale day.
        let mut retail: BTreeMap<RetailKey, Vec<Step>> = BTreeMap::new();

        for (i, step) in steps.iter().enumerate() {
            let moment = step.group.moment;
            if !period.contains(moment.date) {
                continue;
            }
            let delta = step.delta();
            // An increase of the price that takes the buyer's earlier payment has adjustments of
            // its own, whatever the first event shows.
            if !delta.is_negative() && self.surcharge(key, step)? {
                continue;
            }
            if delta.is_positive() {
                let source = self.ctx.document_opt(&step.group.recorder)?;
                // The first event of the opening balances (a debt or an advance, with VAT or
                // without) took place before the books started, and its tax invoice was drawn up in
                // the previous program (п. 187.1, 198.2, 198.6 ПКУ, `first_event::is_opening`). So
                // no second one is drawn up in the month of the opening date.
                if source
                    .as_ref()
                    .is_some_and(first_event::recorded_by_opening)
                {
                    continue;
                }
                match source.filter(|d| is_retail_report(self.ctx.app(), &d.doc_type)) {
                    Some(report) => {
                        // An option of the grouping that does not read stops the generation with
                        // its error: the group is the payer's choice, never guessed.
                        let part = module_sdk_ledger::vat::daily_invoice_group(
                            self.ctx.app(),
                            policy,
                            &report,
                        )?;
                        retail
                            .entry((key, moment.date, part))
                            .or_default()
                            .push(step.clone());
                    }
                    None => self.increase(key, step, steps)?,
                }
            } else if delta.is_negative() {
                let due: Vec<RetailKey> = retail
                    .keys()
                    .filter(|(_, date, _)| *date <= moment.date)
                    .cloned()
                    .collect();
                for day in due {
                    if let Some(group) = retail.remove(&day) {
                        self.retail_invoices(day.0, day.1, &group)?;
                    }
                }
                self.adjustments(key, step)?;
            }
            // A shipment that offsets an advance at another rate than the goods: the adjustment with
            // the code 104 of the rate.
            if !delta.is_negative() && step.group.has(first_event::EventKind::Shipment) {
                self.rate_change(key, step, offsetting[i].take())?;
            }
        }

        for ((key, date, _), group) in retail {
            self.retail_invoices(key, date, &group)?;
        }
        Ok(())
    }

    /// The decreases of the price of the month that have no adjustment because the buyer has not
    /// settled the new price yet (the policy «Дата РК на знижку»): the run says when it comes.
    fn unsettled_discounts(&mut self, steps: &[Step], period: Period) {
        let released = |doc: Id| steps.iter().any(|s| s.released && s.group.recorder == doc);
        for step in steps {
            let doc = step.group.recorder;
            let waits = !step.released
                && period.contains(step.group.moment.date)
                && (step.group.events)
                    .iter()
                    .any(|e| e.decrease_date == DecreaseDate::UntilSettled);
            if waits && !released(doc) {
                self.result.skipped.push(Skipped {
                    reason: "Розрахунок коригування на знижку ще не складено: покупець не \
                             розрахувався за новою ціною. Його буде складено датою остаточного \
                             розрахунку (облікова політика, «Дата РК на знижку»)"
                        .to_string(),
                    source_document: doc,
                    doc_id: None,
                });
            }
        }
    }

    /// Refuses the rows named for a payment that got no tax invoice in this run: the choice would be
    /// lost without a word.
    fn picks_used(&self) -> Result<()> {
        match self.picks.iter().find(|p| !self.picked.contains(&p.source)) {
            None => Ok(()),
            Some(p) => Err(Error::field(
                format!("{}[{}].source", advance_goods::ADVANCE_ROWS, p.index),
                "Для цієї оплати нової податкової накладної на аванс немає: її вже складено, або оплата не є першою подією цього місяця",
            )),
        }
    }

    /// An increase of the first event: an adjustment of the invoice of the sale the event corrects,
    /// else a tax invoice.
    fn increase(&mut self, key: ContractKey, step: &Step, steps: &[Step]) -> Result<()> {
        let sale = step.group.events.iter().find_map(|e| e.adjusts);
        if let Some(sale) = sale
            && self.increase_adjustment(key, step, sale)?
        {
            return Ok(());
        }
        self.invoice(key, step, steps)
    }
}

/// Generates drafts (or posted documents with `post`) for a period. `picks` are the rows of the
/// invoices for payment that the partial prepayments of the month pay for ([`advance_goods`]).
pub fn generate(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    period: Period,
    post: bool,
    picks: Vec<PickedRow>,
) -> Result<Generated> {
    ctx.catalog_item_of("organization", org)?;
    let events = first_event::load(
        ctx,
        org,
        Direction::Out,
        MomentBound::end_of_day(period.last_day()),
        None,
    )?;
    // The policy the group of a Z-report follows (its module tells it,
    // `module_sdk_ledger::vat::daily_invoice`).
    let policy = ctx.policy(org, period.last_day())?;
    let mut g = Generator {
        ctx,
        org: *org,
        post,
        result: GenerateResult {
            created: Vec::new(),
            skipped: Vec::new(),
            warnings: module_sdk_ledger::notice::Notices::default(),
            corrections: Vec::new(),
        },
        created: Vec::new(),
        invoices: Vec::new(),
        picks,
        picked: Default::default(),
        posted_months: Default::default(),
    };
    // Drafts from earlier runs that the first event no longer covers are marked for deletion before
    // the new ones are drawn up.
    g.stale_drafts(period)?;
    let mut walked: Vec<(ContractKey, Vec<Step>)> = Vec::new();
    for (key, list) in events {
        walked.push((key, first_event::steps(&g.ctx.read(), list)?));
    }
    let continuous = g.continuous_supplies(period, &walked)?;
    for (key, steps) in &walked {
        // The consolidated invoice covers the steps of the month; the earlier and later steps are
        // not part of this period.
        if !continuous.contains(key) {
            g.invoices_of_contract(*key, steps, period, &policy)?;
        }
        g.unsettled_discounts(steps, period);
    }

    g.picks_used()?;
    g.special(period)?;
    // Draws up the consolidated tax invoice «на себе» for the refunds of a prepayment past the
    // term.
    g.refund_self_invoice(period)?;
    g.share_recalculation(period)?;
    g.uncharged_payments(period)?;
    g.manual_liabilities(period)?;
    // When a document is posted in a month whose return is filed, the program drafts the clarifying
    // calculation (п. 50.1 ПКУ) instead of leaving the accountant to guess.
    let months = std::mem::take(&mut g.posted_months);
    let drafted = crate::vat_return::documents::vat_correction::draft_for(g.ctx, org, &months)?;
    g.result.warnings.extend(drafted.warnings);
    Generated::of(g.created, g.result, drafted.documents)
}
