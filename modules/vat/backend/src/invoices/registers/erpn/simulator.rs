//! Deterministic ERPN simulator: submission, explanation of a suspended invoice, registration of a
//! decreasing adjustment by the buyer, statuses and deadlines.
//!
//! Rules of a submission (in this order):
//! 1. more than 1095 days after the date of the tax invoice (for an adjustment — of the tax invoice
//!    it adjusts, п. 192.1 абз. 2 ПКУ) → `rejected`;
//! 2. an adjustment to a tax invoice that is not registered in ЄРПН on the submission date →
//!    `rejected`: register the tax invoice first (п. 192.1, 201.10 ПКУ; Порядок ведення ЄРПН, ПКМУ
//!    від 29.12.2010 № 1246, п. 12 — «(перевірити пункт)»);
//! 3. a row without УКТЗЕД/ДКПП → `rejected` (the reasons of rules 2 and 3 are given together);
//! 4. an adjustment decreasing liabilities of a VAT-payer buyer → `awaitingBuyer` (the buyer
//!    registers it, `vat.erpn.registerByBuyer`);
//! 5. a document registered by the supplier whose VAT exceeds the registration limit of СЕА ПДВ
//!    (ΣНакл, ПКУ п. 200-1.3) on the submission date → `rejected` with the missing amount
//!    (`seaShortage`): top up the VAT account and submit again;
//! 6. the counterparty is marked risky → `suspended`;
//! 7. the total exceeds 1.5 × the average total of the tax invoices registered in the previous 3
//!    months ([`super::demo_model::simulator_model`], a model of the program, not a norm) and some
//!    УКТЗЕД/ДКПП codes are missing from the payer's data table → `suspended`;
//! 8. otherwise → `registered`.
//!
//! Every outcome carries the registration deadline (martial or general regime) and the penalty for
//! late registration (ПКУ ст. 120-1) computed from the submission date.
//!
//! A decreasing adjustment reduces the liabilities only once registered (ПКУ пп. 192.1.1, the last
//! paragraph): the registration writes its entry Dt 641 Ct 643 dated with the registration date
//! (see [`crate::invoices::documents::decrease_entry`]).

use std::collections::BTreeSet;

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use crate::domain::rules::DeadlineRules;
use crate::invoices::documents::tax_adjustment::earlier_of_redundant;
use module_sdk_ledger::core_catalogs::CounterpartyData;
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::notice::{Notice, Notices};
use module_sdk_ledger::typed::{AnyDocRef, Kind, TypedRow};

use crate::invoices::documents::rows::{InvoiceRow, InvoiceTotals, ROWS};
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{self as docs, TAX_ADJUSTMENT, TAX_INVOICE};
use crate::invoices::registers::erpn::data_table;
use crate::invoices::registers::erpn::penalty::{late_notice, late_penalty};
use crate::invoices::registers::erpn::{self, ErpnStatus, Submission, Submitted};
use crate::model::codes::Consolidated;
use crate::model::rates::{money, ua_date};
use crate::model::reasons::ReasonType;
use crate::rules::VatRunNotice;
use crate::sea;

/// What was done with a document in the ЄРПН: the action of a receipt
/// (`pri_vat_erpn_log_entries.action`, `vat.erpnReceipt.list`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum ErpnAction {
    /// Sent for registration (`vat.erpn.submit`).
    #[value(code = "SUBMIT")]
    Submit,
    /// An explanation of a suspended document.
    #[value(code = "EXPLAIN")]
    Explain,
    /// Registered by the buyer.
    #[value(code = "BUYER_REGISTER")]
    BuyerRegister,
    /// The state entered from M.E.Doc (`vat.erpn.record`).
    #[value(code = "RECORD")]
    Record,
}

/// Result of `vat.erpn.submit` (and of the other state changes).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatErpnSubmitResult")]
pub struct SubmitResult {
    pub doc_id: Id,
    pub status: ErpnStatus,
    pub status_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub deadline: NaiveDate,
    pub days_late: i64,
    pub penalty: Amount,
    /// The penalty by the general scale from the VAT, for a document that the tax authority may fine
    /// by it instead of `penalty` ([`super::penalty::ScaleRisk`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub penalty_by_scale: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reg_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registered_at: Option<NaiveDate>,
    /// Missing registration limit of СЕА ПДВ when the document was rejected for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sea_shortage: Option<Amount>,
    /// The call's notices with their catalog codes (`crate::rules::VatRunNotice`): the late
    /// registration with its penalty, the СЕА ПДВ limit after it.
    pub warnings: Notices,
}

/// Outcome of the deterministic rules.
#[derive(Debug, Clone, PartialEq)]
struct Verdict {
    status: Submitted,
    reason: String,
    sea_shortage: Option<Amount>,
}

impl Verdict {
    fn new(status: Submitted, reason: String) -> Verdict {
        Verdict {
            status,
            reason,
            sea_shortage: None,
        }
    }
}

/// The tax invoice an adjustment adjusts (`None` for a tax invoice).
pub(super) fn adjusted_id(doc: &Document) -> Result<Option<Id>> {
    Ok(doc
        .header
        .read(TaxAdjustmentHeader::F.tax_invoice)?
        .map(|r| r.id()))
}

/// The recipient of an issued tax invoice or adjustment (one name in both headers).
pub(super) fn counterparty_of(doc: &Document) -> Result<Option<Id>> {
    Ok(doc
        .header
        .read(TaxInvoiceHeader::F.counterparty)?
        .map(|r| r.id()))
}

/// The reason type of a tax invoice (`None` if blank; a malformed stored type is an error naming
/// the field).
pub(super) fn reason_of(ti: &Document) -> Result<Option<ReasonType>> {
    ti.header.read(TaxInvoiceHeader::F.reason_type)
}

/// The code of a consolidated tax invoice (`None` if blank; a malformed stored code is an error
/// naming the field).
pub(super) fn consolidated_of(ti: &Document) -> Result<Option<Consolidated>> {
    ti.header.read(TaxInvoiceHeader::F.consolidated)
}

/// A total of an issued document (`vat`, `amount`, `total` of [`InvoiceTotals`]), zero when
/// blank.
pub(super) fn sum_of(
    doc: &Document,
    field: module_sdk_ledger::typed::FieldId<Amount, impl Sized>,
) -> Result<Amount> {
    doc.totals.read_or_default(field)
}

/// The operations of п. 198.5 ПКУ (пп. «а»–«г»): types 04, 08, 09, 13.
pub(super) fn of_198_5(reason: Option<ReasonType>) -> bool {
    matches!(
        reason,
        Some(
            ReasonType::NonProductionUse
                | ReasonType::NotObjectSupplies
                | ReasonType::ExemptSupplies
                | ReasonType::NonBusinessUse
        )
    )
}

/// Whether a document is an adjustment that decreases the liabilities. Its entry Dt 641 Ct 643
/// is booked on the registration date, whoever registers it (п. 192.1.1 абз. 4 ПКУ).
pub fn is_decrease(doc: &Document) -> Result<bool> {
    // A blank kind is a decrease, as in the form's default (`tax_adjustment::effect`). A correction
    // that does not change the amount is registered by the supplier (п. 192.1 абз. 4 ПКУ). For a
    // change of the nomenclature the sign of its VAT decides (a provisional decision). A kind not
    // in the list, or rows that cannot be read, are an error, not a decrease.
    Ok(doc.doc_type == TAX_ADJUSTMENT
        && crate::invoices::documents::tax_adjustment::is_decrease(doc)?)
}

/// Whether the buyer registers a document in ЄРПН. This is so only for a decreasing adjustment of a
/// tax invoice drawn up for a VAT-payer buyer and given to it (п. 192.1 абз. 3, 5 ПКУ). The
/// supplier registers (п. 192.1 абз. 6 ПКУ) an adjustment of a tax invoice «які не підлягали
/// наданню отримувачу (покупцю) — платнику податку»: one with a reason type (02 to a non-payer, 11
/// of the daily totals, 14, 15, …) or drawn up for a non-payer.
pub fn buyer_registers(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    // A decrease of rows without VAT (a tax invoice «Без ПДВ») is registered by the supplier
    // ([`crate::invoices::documents::tax_adjustment::decreases_credit`]). That check reads the
    // rows, so a document loaded with its heading only is read in full.
    if !is_decrease(doc)? {
        return Ok(false);
    }
    // An adjustment of type 20 to an invoice adjusted before (Порядок № 1307 п. 25 абз. 7).
    if earlier_of_redundant(ctx, doc)?.is_some() {
        return Ok(false);
    }
    // A heading with VAT means a taxed decrease. One without it (a few kopecks at 20 % or rows «Без
    // ПДВ») is read in full, which is rare.
    let stored_vat = doc.totals.read(InvoiceTotals::F.vat)?;
    if doc.rows(ROWS).is_empty() && stored_vat.is_some_and(|v| !v.is_zero()) {
        return recipient_payer(ctx, doc);
    }
    let whole = if doc.rows(ROWS).is_empty() {
        ctx.document_opt(&doc.id)?
    } else {
        None
    };
    let read = match &whole {
        Some(d) => d,
        None => doc,
    };
    if !crate::invoices::documents::tax_adjustment::decreases_credit(read)? {
        return Ok(false);
    }
    recipient_payer(ctx, doc)
}

/// Whether the recipient of the tax invoice that a decreasing adjustment adjusts registers the
/// adjustment: the invoice was given to the recipient (no reason type), and the recipient was a VAT
/// payer on the invoice date (п. 192.1 абз. 5 ПКУ).
fn recipient_payer(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    let invoice = adjusted_invoice(ctx, doc)?;
    if !invoice.as_ref().is_none_or(given_to_recipient) {
        return Ok(false);
    }
    // Checks that the buyer was a VAT payer when the tax invoice was given to it.
    // saturate: an adjustment that names no invoice in the books takes the buyer's status on its
    // own date
    let on = invoice.as_ref().map_or(doc.date, |i| i.date);
    Ok(match counterparty_of(doc)? {
        Some(id) => module_sdk_ledger::vat::counterparty_vat_payer_on(
            &ctx.catalog_item_of(Counterparty::CODE, &id)?.data,
            on,
        )?,
        None => false,
    })
}

/// The tax invoice that an adjustment names, if it is in the books.
fn adjusted_invoice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Document>> {
    match adjusted_id(doc)? {
        Some(id) => ctx.document_opt(&id),
        None => Ok(None),
    }
}

/// Whether a tax invoice is given to the recipient: one with a reason type (02, 11, 13, 14, 15 …)
/// stays with the supplier (Порядок № 1307 п. 8).
fn given_to_recipient(invoice: &Document) -> bool {
    invoice.header.blank_at(TaxInvoiceHeader::F.reason_type)
}

/// Whether the supplier is liable for the registration of a document: everything except the
/// decreasing adjustments the buyer registers ([`buyer_registers`]).
pub fn supplier_registers(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<bool> {
    Ok(!buyer_registers(ctx, doc)?)
}

/// The last day a document can be registered in ЄРПН, and the limit in days: 1095 days from the
/// date of the tax invoice, or for an adjustment from the date of the tax invoice it adjusts («не
/// може бути зареєстрований … пізніше 1095 календарних днів з дати складання податкової накладної,
/// до якої складений», п. 192.1 абз. 2 ПКУ). For a tax invoice itself, neither п. 201.10 ПКУ nor
/// the Порядок ведення ЄРПН (ПКМУ № 1246) names a limit: it is the limitation period of ст. 102 ПКУ
/// as the ДПС reads it (ЗІР 101.16 № 38103, a position, not a norm; `vat.reg_max_days`).
pub fn final_registration_day(
    ctx: &ReadCtx<'_>,
    doc: &Document,
) -> Result<(NaiveDate, Option<i64>)> {
    let mut base = doc.date;
    if doc.doc_type == TAX_ADJUSTMENT
        && let Some(id) = adjusted_id(doc)?
        && let Some(ti) = ctx.document_opt(&id)?
    {
        base = ti.date;
    }
    let rules = DeadlineRules::load(ctx, base)?;
    Ok((
        rules.final_registration_day(base),
        rules.max_days.map(|d| d.get()),
    ))
}

/// Whether a document is a consolidated tax invoice of п. 198.5 / п. 199.1 ПКУ (code 1 or 2 of the
/// consolidated tax invoice, п. 11 Порядку № 1307, with reason type 04, 08, 09 or 13: the
/// operations of пп. «а»–«г» п. 198.5 and ст. 199), or an adjustment of one. Its registration
/// deadline is 20 calendar days after the month (п. 201.10 ПКУ).
pub fn is_consolidated_compensating(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<bool> {
    let of = |d: &Document| -> Result<bool> {
        Ok(matches!(
            consolidated_of(d)?,
            Some(Consolidated::NonBusiness | Consolidated::PartialUse)
        ) && of_198_5(reason_of(d)?))
    };
    if doc.doc_type == TAX_INVOICE {
        return of(doc);
    }
    match adjusted_id(doc)? {
        Some(id) => match ctx.document_opt(&id)? {
            Some(ti) => of(&ti),
            None => Ok(false),
        },
        None => Ok(false),
    }
}

/// The deadline rules of an issued document on its date: those of a consolidated tax invoice of
/// п. 198.5 / п. 199.1 ПКУ for it and its adjustments ([`is_consolidated_compensating`]).
pub fn rules_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<DeadlineRules> {
    Ok(DeadlineRules::load(ctx, doc.date)?.consolidated(is_consolidated_compensating(ctx, doc)?))
}

/// The registration deadline of an issued document. Normally it is the supplier's deadline
/// (п. 201.10 ПКУ, п. 89 підрозд. 2 розд. XX), also for a decreasing adjustment the supplier
/// registers (п. 192.1 абз. 6 ПКУ). For a decreasing adjustment the buyer registers it is 15 (18
/// under martial law) days from the day the buyer receives it (п. 192.1 абз. 5, п. 201.10 ПКУ;
/// п. 89 підрозд. 2 розд. XX: «протягом 18 календарних днів з дня отримання такого розрахунку
/// коригування … отримувачем»), shown for information. An adjustment not yet sent has no such
/// deadline, because the days run from the sending, so the result is the deadline if it is sent on
/// `today` (not «07.09 — залишилось −66 дн.» for an adjustment of 20.08 that is still with the
/// supplier).
pub fn deadline_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    rules: &DeadlineRules,
    doc: &Document,
    rec: Option<&Submission>,
    today: NaiveDate,
) -> Result<NaiveDate> {
    Ok(if supplier_registers(ctx, doc)? {
        rules.deadline(doc.date)
    } else {
        rules.buyer_deadline(
            rec.map(|r| r.submitted_at)
                .unwrap_or_else(|| today.max(doc.date)),
        )
    })
}

fn load_issued(ctx: &ReadCtx<'_>, doc_id: &Id) -> Result<Document> {
    let doc = ctx.document(doc_id)?;
    if doc.doc_type != TAX_INVOICE && doc.doc_type != TAX_ADJUSTMENT {
        return Err(Error::validation(
            "Реєструвати в ЄРПН можна лише податкові накладні та розрахунки коригування",
        ));
    }
    Ok(doc)
}

pub(super) fn doc_label(doc: &Document) -> &'static str {
    if doc.doc_type == TAX_INVOICE {
        "Податкова накладна"
    } else {
        "Розрахунок коригування"
    }
}

/// Average total of registered tax invoices of the `months` months before the month of `date`:
/// `(average, count)`.
fn history_average(
    ctx: &ReadCtx<'_>,
    org: &Id,
    date: NaiveDate,
    months: i32,
    exclude: &AnyDocRef,
) -> Result<(Amount, usize)> {
    let this = Period::of(date);
    let from = this.add_months(-months).first_day();
    let to = this.prev().last_day();
    // Reads the organization's tax invoices in the window, totals only (the document rows are not
    // needed), and picks the registered ones by looking up each one's state by its key. The window
    // bounds the read, not the set of all registered documents in the database.
    let docs = ctx.all_document_heads(&DocFilter {
        org: Some(*org),
        types: Some(vec![TAX_INVOICE.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        from: Some(from),
        to: Some(to),
        ids_not: [exclude.id()].into_iter().collect(),
        ..Default::default()
    })?;
    let mut sum = Amount::ZERO;
    let mut n = 0usize;
    for d in docs {
        if erpn::status_of(ctx, &d.id)? != ErpnStatus::Registered {
            continue;
        }
        if let Some(Value::String(s)) = d.totals.get("total") {
            sum += stored_amount(s, "сума зареєстрованої ПН")?;
            n += 1;
        }
    }
    if n == 0 {
        return Ok((Amount::ZERO, 0));
    }
    // saturate: no documents to average: zero
    let avg = sum.div_dec(Decimal::from(n)).unwrap_or(Amount::ZERO);
    Ok((avg, n))
}

/// Why an adjustment's tax invoice blocks its registration: the invoice is not registered in ЄРПН
/// as of `on` (not submitted, suspended, rejected or registered later). The register accepts an
/// adjustment only to a registered tax invoice: the adjustment changes the liabilities and the tax
/// credit of that invoice (п. 192.1 ПКУ), and both are registered in ЄРПН by the rules of п. 201.10
/// ПКУ (Порядок ведення ЄРПН, ПКМУ від 29.12.2010 № 1246, п. 12 — «(перевірити пункт)»). `None` for
/// a tax invoice or a registered basis.
fn unregistered_basis(ctx: &ReadCtx<'_>, doc: &Document, on: NaiveDate) -> Result<Option<String>> {
    if doc.doc_type != TAX_ADJUSTMENT {
        return Ok(None);
    }
    let Some(ti_id) = adjusted_id(doc)? else {
        return Ok(None);
    };
    let Some(ti) = ctx.document_opt(&ti_id)? else {
        return Ok(None);
    };
    let rec = erpn::submission(ctx, &ti.id)?;
    let state = match &rec {
        Some(r) if r.status == Submitted::Registered => match r.registered_at {
            Some(at) if at > on => format!("зареєстровано лише {}", ua_date(at)),
            _ => return Ok(None),
        },
        Some(r) => r.status.label().to_lowercase(),
        None => ErpnStatus::NotSubmitted.label().to_lowercase(),
    };
    Ok(Some(format!(
        "Податкову накладну № {} від {} не зареєстровано в ЄРПН на {} (стан: {state}): розрахунок коригування до незареєстрованої ПН не приймається. Спершу зареєструйте податкову накладну, потім подайте розрахунок коригування повторно",
        ti.number,
        ua_date(ti.date),
        ua_date(on)
    )))
}

/// Outcome of the deterministic rules: the first rule that does not register the document decides.
fn evaluate(ctx: &ReadCtx<'_>, doc: &Document, on: NaiveDate) -> Result<Verdict> {
    let mut refused: Vec<Verdict> = [
        past_last_day(ctx, doc, on)?,
        refused_for_content(ctx, doc, on)?,
    ]
    .into_iter()
    .flatten()
    .collect();
    let buyer_registers = buyer_registers(ctx, doc)?;
    // The limit is that of the party that registers the document.
    if !buyer_registers {
        refused.extend(beyond_sea_limit(ctx, doc, on)?);
    }
    if let Some(verdict) = rejection(refused) {
        return Ok(verdict);
    }
    let buyer = match counterparty_of(doc)? {
        Some(id) => Some(ctx.catalog_item_of(Counterparty::CODE, &id)?),
        None => None,
    };
    if buyer_registers {
        return Ok(sent_to_buyer(buyer.as_ref()));
    }
    // Registered without monitoring (Порядок № 1165 п. 3 пп. 1, unverified against the text).
    let monitored = invoice_given_out(ctx, doc)?;
    if monitored && let Some(suspended) = suspended_for_risk(buyer.as_ref())? {
        return Ok(suspended);
    }
    if monitored && let Some(suspended) = suspended_for_volume(ctx, doc)? {
        return Ok(suspended);
    }
    Ok(Verdict::new(
        Submitted::Registered,
        "Зареєстровано в ЄРПН".to_string(),
    ))
}

/// One rejection with every reason of `refused`: the receipt names all the mistakes the checks of
/// п. 12 Порядку № 1246 found, so a document fixed for one of them is not rejected again for
/// another.
fn rejection(refused: Vec<Verdict>) -> Option<Verdict> {
    let sea_shortage = refused.iter().find_map(|v| v.sea_shortage);
    let reasons: Vec<String> = refused.into_iter().map(|v| v.reason).collect();
    (!reasons.is_empty()).then(|| Verdict {
        status: Submitted::Rejected,
        reason: reasons.join(". "),
        sea_shortage,
    })
}

fn past_last_day(ctx: &ReadCtx<'_>, doc: &Document, on: NaiveDate) -> Result<Option<Verdict>> {
    let (last_day, max_days) = final_registration_day(ctx, doc)?;
    let Some(max_days) = max_days.filter(|_| on > last_day) else {
        return Ok(None);
    };
    let from = if doc.doc_type == TAX_ADJUSTMENT {
        "з дати складання податкової накладної, до якої складено РК (п. 192.1 ПКУ)"
    } else {
        "з дати складання"
    };
    Ok(Some(Verdict::new(
        Submitted::Rejected,
        format!(
            "Пропущено граничний строк реєстрації: {max_days} днів {from} (останній день — {})",
            ua_date(last_day)
        ),
    )))
}

/// The unregistered basis of an adjustment and the rows without their codes. A rejection receipt
/// names these reasons together ([`rejection`]).
fn refused_for_content(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    on: NaiveDate,
) -> Result<Option<Verdict>> {
    let mut refusals = Vec::new();
    if let Some(reason) = unregistered_basis(ctx, doc, on)? {
        refusals.push(reason);
    }
    // The only list of the rows' mandatory details: the document warns from it, and the file check
    // reports it.
    let missing: Vec<String> = crate::invoices::documents::rows::missing_requisites(ctx, doc)?
        .into_iter()
        .filter(|m| m.requisite.refused_by_erpn())
        .map(|m| (m.row + 1).to_string())
        .collect();
    if !missing.is_empty() {
        refusals.push(format!(
            "Не зазначено код УКТЗЕД / ДКПП (рядки {}). Заповніть коди та подайте документ повторно",
            missing.join(", ")
        ));
    }

    Ok((!refusals.is_empty()).then(|| Verdict::new(Submitted::Rejected, refusals.join(". "))))
}

/// The supplier registers an adjustment of a tax invoice that was not given to the buyer (a reason
/// type: 02, 11, 15 …; п. 192.1 абз. 6 ПКУ, Порядок № 1307 п. 26 абз. 3); the others wait for the
/// buyer.
fn sent_to_buyer(buyer: Option<&CatalogItem>) -> Verdict {
    // saturate: a missing counterparty gets an empty name
    let name = buyer.map(|c| c.name.as_str()).unwrap_or_default();
    Verdict::new(
        Submitted::AwaitingBuyer,
        format!("РК на зменшення надіслано покупцю «{name}» для реєстрації в ЄРПН"),
    )
}

/// Whether registering the document uses the limit of СЕА ПДВ (п. 200¹.3 ПКУ). A decrease does not.
/// A tax invoice of the recipient of a nonresident's services (and an adjustment of it) gives the
/// same amount of tax credit when registered: it is in both ΣНаклОтр and ΣНаклВид and does not use
/// the limit either.
fn uses_sea_limit(ctx: &ReadCtx<'_>, doc: &Document) -> Result<bool> {
    let reverse_charge = docs::is_reverse_charge(doc)? || docs::adjusts_reverse_charge(ctx, doc)?;
    Ok(!is_decrease(doc)? && !reverse_charge)
}

fn beyond_sea_limit(ctx: &ReadCtx<'_>, doc: &Document, on: NaiveDate) -> Result<Option<Verdict>> {
    if !uses_sea_limit(ctx, doc)? {
        return Ok(None);
    }
    let vat = sum_of(doc, InvoiceTotals::F.vat)?;
    // Already declared: ΣПеревищ holds its VAT, so registering it is neutral.
    let calendar = module_sdk_ledger::calendar::NormCalendar::load(ctx)?;
    let neutral = if sea::counted_in_excess(ctx, &calendar, doc, on)? {
        vat
    } else {
        Amount::ZERO
    };
    let fits = |limit: Amount| !vat.is_positive() || limit + neutral >= vat;

    // ΣНакл without ΣОвердрафт first: when the VAT fits it, it fits ΣНакл (ΣОвердрафт is not
    // negative) and the returns of the history behind ΣОвердрафт are not computed.
    if fits(sea::balance_before_overdraft(ctx, &doc.org, on)?) {
        return Ok(None);
    }
    let balance = sea::balance(ctx, &doc.org, on)?.balance;
    if fits(balance) {
        return Ok(None);
    }

    let limit = balance + neutral;
    let shortage = vat - limit;
    Ok(Some(Verdict {
        status: Submitted::Rejected,
        reason: format!(
            "Недостатня сума ліміту реєстрації в СЕА ПДВ: ΣНакл {} на {}, ПДВ документа {}, не вистачає {}. Поповніть електронний рахунок ПДВ і подайте документ повторно",
            money(limit),
            ua_date(on),
            money(vat),
            money(shortage)
        ),
        sea_shortage: Some(shortage),
    }))
}

fn suspended_for_risk(buyer: Option<&CatalogItem>) -> Result<Option<Verdict>> {
    let Some(buyer) = buyer else {
        return Ok(None);
    };
    if buyer.data.read(CounterpartyData::F.risky)? != Some(true) {
        return Ok(None);
    }
    Ok(Some(Verdict::new(
        Submitted::Suspended,
        format!(
            "Реєстрацію зупинено: контрагент «{}» має ознаку ризиковості (Порядок КМУ № 1165). Подайте пояснення та документи",
            buyer.name
        ),
    )))
}

/// A document far above the average of the registered ones, with goods the data table of the payer
/// does not name.
fn suspended_for_volume(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Option<Verdict>> {
    let model = super::demo_model::simulator_model();
    let (average, count) =
        history_average(ctx, &doc.org, doc.date, model.months, &AnyDocRef(doc.id))?;
    let total = sum_of(doc, InvoiceTotals::F.total)?;
    if count == 0 || total <= average.mul_dec(model.ratio.fraction()) {
        return Ok(None);
    }

    let table = data_table::load(ctx, &doc.org)?;
    let mut uncovered: BTreeSet<String> = BTreeSet::new();
    for row in doc.rows(ROWS) {
        let code = row.read_or_default(InvoiceRow::F.uktzed)?;
        let code = code.trim();
        if !table.covers(code) {
            uncovered.insert(code.to_string());
        }
    }
    if uncovered.is_empty() {
        return Ok(None);
    }
    let uncovered: Vec<String> = uncovered.into_iter().collect();
    Ok(Some(Verdict::new(
        Submitted::Suspended,
        format!(
            "Реєстрацію зупинено: сума {} перевищує {} × середню суму зареєстрованих ПН за {} попередні місяці ({}), а коди {} відсутні в таблиці даних платника. Подайте пояснення або оновіть таблицю даних",
            money(total),
            model.ratio.fraction().normalize(),
            model.months,
            money(average),
            uncovered.join(", ")
        ),
    )))
}

/// The registration date `on` of `doc` must be in an open period if the registration books entries
/// on that date (see [`book_registration`]). The error says why the registration touches the closed
/// month and what to do. The lock message alone («Документи з датою … змінювати не можна») does not
/// say that the document itself is unchanged but its registration books the tax credit (a tax
/// invoice of type 14: Dt 641 Ct 644 on the registration date, п. 198.6 ПКУ) or the decrease of the
/// liabilities (a decreasing adjustment: Dt 641 Ct 643, пп. 192.1.1 ПКУ, the last paragraph).
fn registration_period_open(ctx: &ReadCtx<'_>, doc: &Document, on: NaiveDate) -> Result<()> {
    let Err(e) = ctx.check_period_open(&doc.org, on) else {
        return Ok(());
    };
    let Error::PeriodLocked { lock_date, .. } = &e else {
        return Err(e);
    };
    let lock = *lock_date;
    let what = if is_decrease(doc)? {
        "Реєстрація розрахунку коригування на зменшення зменшує податкові зобов'язання проводкою Дт 641 Кт 643 датою реєстрації (пп. 192.1.1 ПКУ)"
    } else {
        "Реєстрація ПН типу 14 проводить податковий кредит (Дт 641 Кт 644) датою реєстрації (п. 198.6 ПКУ)"
    };
    let after = if is_decrease(doc)? {
        "зменшення податкових зобов'язань увійде в декларацію місяця реєстрації"
    } else {
        "ПН, зареєстрована в строк, однаково дає податковий кредит у декларації за місяць її складання (п. 198.2 ПКУ), а проводку буде датовано днем реєстрації"
    };
    Err(e.with_lock_hint(format!(
        "{what}, тож дата реєстрації має бути у відкритому періоді. Щоб зареєструвати документ датою {}, відкрийте цей місяць («Закриття місяця» → «Відкрити місяць»), зареєструйте документ і закрийте місяць повторно. Або вкажіть дату реєстрації після {}: {after}",
        ua_date(on),
        ua_date(lock)
    )))
}

/// Books the entries that arise on the registration date: a registered decreasing adjustment
/// reduces the liabilities (Dt 641 Ct 643, пп. 192.1.1 ПКУ, the last paragraph); a registered tax invoice of the
/// recipient of a nonresident's services gives the tax credit (Dt 641 Ct 644, Dt 644 Ct 643,
/// п. 198.1 «в», п. 198.6, п. 208.2 ПКУ). The primary movements of the posted document are
/// recomputed with its ЄРПН state, the same way a repost computes them. Fails when the
/// registration date is in a closed period.
fn book_registration(ctx: &mut WriteCtx<'_>, doc: &Document, rec: &Submission) -> Result<()> {
    let books = is_decrease(doc)? || docs::is_reverse_charge(doc)?;
    if !books || rec.status != Submitted::Registered || !doc.is_posted() {
        return Ok(());
    }
    if let Some(on) = rec.registered_at {
        registration_period_open(&ctx.read(), doc, on)?;
    }
    // Rebuilds the posting of the registered type with the ЄРПН state: the same set a repost of the
    // document would write.
    ctx.repost_primary(&doc.id)
}

fn next_reg_number(ctx: &mut WriteCtx<'_>) -> Result<String> {
    let n = ctx.next_counter("vat_erpn_reg_number")?;
    Ok(format!("9{n:09}"))
}

fn result_of(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    doc: &Document,
    rec: &Submission,
    sea_shortage: Option<Amount>,
    warnings: Notices,
) -> Result<SubmitResult> {
    let rules = rules_of(ctx, doc)?;
    let on = match rec.status {
        Submitted::Rejected => rec.submitted_at.max(ctx.today()),
        Submitted::Registered | Submitted::Suspended | Submitted::AwaitingBuyer => rec.submitted_at,
    };
    let late = late_penalty(ctx, &rules, doc, on)?;
    Ok(SubmitResult {
        doc_id: doc.id,
        status: rec.status.status(),
        status_label: rec.status.label().to_string(),
        reason: if rec.reason.is_empty() {
            None
        } else {
            Some(rec.reason.clone())
        },
        deadline: deadline_of(ctx, &rules, doc, Some(rec), rec.submitted_at)?,
        days_late: late.days_late,
        penalty: late.amount,
        penalty_by_scale: late.by_scale.map(|r| r.amount),
        reg_number: rec.reg_number.clone(),
        registered_at: rec.registered_at,
        sea_shortage,
        warnings,
    })
}

module_sdk_ledger::receipt! {
    /// What a ЄРПН action wrote (the record of the document's state) and what the call computed
    /// while holding the writer: the warnings (the late registration with its penalty, the СЕА ПДВ
    /// limit after it) and, for a rejection, the missing СЕА ПДВ limit (a scan of the VAT account
    /// that [`answer`] does not repeat). [`answer`] reads the rest of [`SubmitResult`] after the
    /// commit.
    pub struct Registration {
        pub doc_id: Id,
        pub warnings: module_sdk_ledger::usecase::Notices,
        pub sea_shortage: Option<Amount>,
    }
}

impl Registration {
    fn of(doc: &Document, warnings: Vec<Notice>) -> Registration {
        Registration {
            doc_id: doc.id,
            sea_shortage: None,
            warnings: warnings.into_iter().collect(),
        }
    }
}

/// Builds the response of a ЄРПН action from its receipt: the document's record as the database
/// holds it now, its deadline and penalty, and the call's warnings.
pub fn answer(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    done: &Registration,
) -> Result<SubmitResult> {
    let doc = ctx.document(&done.doc_id)?;
    let rec = erpn::submission(ctx, &doc.id)?
        .ok_or_else(|| Error::internal(format!("немає стану в ЄРПН документа {}", doc.id)))?;
    let warnings = done.warnings.notices().clone();
    result_of(ctx, &doc, &rec, done.sea_shortage, warnings)
}

/// Whether the issued documents of the organization are registered in ЄРПН outside the
/// program (M.E.Doc) by the accounting policy on the date of `doc` (`vat.erpnExternal`).
pub fn external(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    Ok(
        crate::model::policy::VatPolicy::load(ctx, &doc.org, doc.date)?.erpn_mode()
            == crate::model::policy::ErpnMode::External,
    )
}

/// The refusal of a simulator action in the external mode: the register is M.E.Doc's.
fn refuse_external(ctx: &ReadCtx<'_>, doc: &Document, what: &str) -> Result<()> {
    if external(ctx, doc)? {
        return Err(Error::business(format!(
            "За обліковою політикою ПН і РК реєструють у ЄРПН через M.E.Doc (прапорець «ПН і РК реєструють через M.E.Doc»): {what} у програмі не виконується. Вивантажте XML для M.E.Doc, а реєстраційний номер і дату з квитанції введіть у «ПДВ» → «Реєстр ПН» дією «Стан у ЄРПН (M.E.Doc)»"
        )));
    }
    Ok(())
}

/// What the accountant records from M.E.Doc (`vat.erpn.record`).
#[derive(Debug, Clone)]
pub struct Recorded {
    pub status: Submitted,
    pub reg_number: Option<String>,
    pub on: NaiveDate,
    pub reason: Option<String>,
}

/// `vat.erpn.record`: records the ЄРПН state of an issued document as M.E.Doc shows it (registered
/// with the real registration number and date from the receipt, suspended or not accepted), in the
/// external mode of the policy (`vat.erpnExternal = true`). Nothing is judged here, because the
/// register belongs to the DPS. The registration date drives everything that depends on it: the
/// deadline and the penalty (п. 201.10, ст. 120-1 ПКУ; counted from the submission date, which is
/// the registration date for a document registered immediately and the date of the first submission
/// for one registered after a suspension), and the entries booked on the registration date (a
/// decreasing adjustment, п. 192.1.1 абз. 4 ПКУ; a tax invoice of type 14, п. 198.6). A recorded
/// state can be corrected by recording it again.
pub fn record(ctx: &mut WriteCtx<'_>, doc_id: &Id, r: &Recorded) -> Result<Registration> {
    let doc = load_issued(ctx, doc_id)?;
    check_recorded_document(ctx, &doc)?;
    check_recorded(ctx, &doc, r)?;
    let registered = r.status == Submitted::Registered;
    if registered && (is_decrease(&doc)? || docs::is_reverse_charge(&doc)?) {
        registration_period_open(&ctx.read(), &doc, r.on)?;
    }

    // A document registered after a suspension: the timeliness is judged by the first submission
    // (as `explain` of the simulator).
    let submitted_at = match erpn::submission(ctx, &doc.id)? {
        Some(prior) if prior.status == Submitted::Suspended && registered => {
            prior.submitted_at.min(r.on)
        }
        Some(_) | None => r.on,
    };
    let rec = Submission {
        doc_id: doc.id,
        status: r.status,
        reason: r.reason_text(),
        submitted_at,
        registered_at: registered.then_some(r.on),
        reg_number: registered.then(|| r.number().to_string()),
        explanation: None,
        snapshot: erpn::snapshot(&doc, &erpn::requisites::for_submission(&ctx.read(), &doc)?)?,
    };
    erpn::store(ctx, &doc.org, &rec, ErpnAction::Record.code())?;
    book_registration(ctx, &doc, &rec)?;

    let warnings = if registered {
        warnings_of_recorded(ctx, &doc, r.on, submitted_at)?
    } else {
        unmonitored_suspended(ctx, &doc, r.status)?
            .into_iter()
            .collect()
    };
    Ok(Registration::of(&doc, warnings))
}

/// Whether the tax invoice is given to the buyer; for an adjustment, the invoice it adjusts.
fn invoice_given_out(ctx: &ReadCtx<'_>, doc: &Document) -> Result<bool> {
    Ok(match adjusted_invoice(ctx, doc)? {
        Some(invoice) => given_to_recipient(&invoice),
        None => given_to_recipient(doc),
    })
}

/// The hint on a suspension recorded for an invoice that is not given to the buyer (or for its
/// adjustment): those are not monitored, so the receipt is worth another look. The state comes from
/// the DPS, and the program takes it.
fn unmonitored_suspended(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    status: Submitted,
) -> Result<Option<Notice>> {
    if status != Submitted::Suspended || invoice_given_out(ctx, doc)? {
        return Ok(None);
    }
    Ok(Some(Notice::new(
        VatRunNotice::UnmonitoredInvoiceSuspended,
        "Накладну, яку не видають покупцю, реєструють без моніторингу ризиковості (Порядок № 1165, п. 3): звірте стан з квитанцією ДПС",
    )))
}

impl Recorded {
    /// The registration number as entered, without the spaces around it.
    fn number(&self) -> &str {
        // saturate: a record without the registration number has none
        self.reg_number.as_deref().map_or("", str::trim)
    }

    /// The reason the accountant entered, else the state itself.
    fn reason_text(&self) -> String {
        let entered = self.reason.as_deref().map(str::trim);
        if let Some(reason) = entered.filter(|text| !text.is_empty()) {
            return reason.to_string();
        }
        let state = match self.status {
            Submitted::Registered => "Зареєстровано в ЄРПН (дані M.E.Doc)",
            Submitted::Suspended => "Реєстрацію зупинено (дані M.E.Doc)",
            // The input of `vat.erpn.record` accepts only REGISTERED, SUSPENDED and REJECTED.
            Submitted::Rejected | Submitted::AwaitingBuyer => {
                "Не прийнято до реєстрації (дані M.E.Doc)"
            }
        };
        state.to_string()
    }
}

/// Refuses the state of M.E.Doc in the mode of the simulator and for a document not posted.
fn check_recorded_document(ctx: &ReadCtx<'_>, doc: &Document) -> Result<()> {
    let label = doc_label(doc);
    if !external(ctx, doc)? {
        return Err(Error::business(format!(
            "Реєстраційні дані з M.E.Doc вводять, коли за обліковою політикою ПН і РК реєструють через M.E.Doc (прапорець «ПН і РК реєструють через M.E.Doc»). Зараз діє навчальний симулятор: надішліть {} {} у ЄРПН дією «Надіслати в ЄРПН» («ПДВ» → «Реєстр ПН», F7)",
            label.to_lowercase(),
            doc.number
        )));
    }
    if doc.deletion_mark || !doc.is_posted() {
        return Err(Error::business(format!(
            "{label} {}: реєстраційні дані вводять лише для проведеного документа",
            doc.number
        )));
    }
    Ok(())
}

/// Checks the date and the registration number of the receipt; every error is told at once.
fn check_recorded(ctx: &ReadCtx<'_>, doc: &Document, r: &Recorded) -> Result<()> {
    let mut errors = Vec::new();
    if r.on < doc.date {
        errors.push(FieldError::new(
            "date",
            format!(
                "Дата {} раніша за дату документа {}",
                ua_date(r.on),
                ua_date(doc.date)
            ),
        ));
    }
    let (last_day, max_days) = final_registration_day(ctx, doc)?;
    if let Some(max_days) = max_days
        && r.status == Submitted::Registered
        && r.on > last_day
    {
        errors.push(FieldError::new(
            "date",
            format!(
                "Після {} ({max_days} днів з дати складання, п. 192.1, 201.10 ПКУ) документ у ЄРПН не реєструється: перевірте дату квитанції",
                ua_date(last_day)
            ),
        ));
    }
    let number = r.number();
    if r.status == Submitted::Registered {
        if number.is_empty() {
            errors.push(FieldError::new(
                "regNumber",
                "Вкажіть реєстраційний номер документа в ЄРПН з квитанції",
            ));
        } else if !number.bytes().all(|b| b.is_ascii_digit()) {
            errors.push(FieldError::new(
                "regNumber",
                "Реєстраційний номер у ЄРПН складається лише з цифр",
            ));
        }
    }
    Error::check(errors)
}

/// The warnings on a registration that M.E.Doc shows on `on`: the late submission with its penalty,
/// the adjustment to an unregistered tax invoice, the negative limit of СЕА ПДВ.
fn warnings_of_recorded(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    on: NaiveDate,
    submitted_at: NaiveDate,
) -> Result<Vec<Notice>> {
    let mut warnings = Vec::new();
    warnings.extend(late_warning(ctx, &rules_of(ctx, doc)?, doc, submitted_at)?);
    if let Some(reason) = unregistered_basis(ctx, doc, on)? {
        warnings.push(Notice::new(
            VatRunNotice::AdjustmentInvoiceUnregistered,
            reason,
        ));
    }
    // ЄРПН registered it, so the limit of СЕА ПДВ was enough (п. 200¹.3 ПКУ): a shortfall in the
    // books means the movements of the VAT account are not all entered.
    if uses_sea_limit(ctx, doc)? {
        let vat = sum_of(doc, InvoiceTotals::F.vat)?;
        let limit = sea::balance(ctx, &doc.org, on)?.balance;
        if vat.is_positive() && limit.is_negative() {
            warnings.push(Notice::new(VatRunNotice::SeaLimitNegative, format!(
                    "За даними програми ΣНакл на {} після реєстрації — {}: внесіть поповнення електронного рахунку ПДВ і залишок ΣНакл, щоб ліміт реєстрації в програмі збігався з Електронним кабінетом (п. 200¹.3 ПКУ)",
                    ua_date(on),
                    money(limit)
                )));
        }
    }
    Ok(warnings)
}

/// The warning on a submission after the deadline: the penalty by the scale, the days without a sum
/// past the end of the scale, the note of the transitional rules.
fn late_warning(
    ctx: &ReadCtx<'_>,
    rules: &DeadlineRules,
    doc: &Document,
    submitted_at: NaiveDate,
) -> Result<Option<Notice>> {
    let late = late_penalty(ctx, rules, doc, submitted_at)?;
    Ok(if !rules.supported() {
        Some(Notice::new(
            VatRunNotice::RegistrationPenaltyTransitional,
            crate::domain::rules::TRANSITIONAL_NOTE,
        ))
    } else if rules.beyond_scale(doc.date, submitted_at) {
        Some(Notice::new(
            VatRunNotice::RegistrationLate,
            format!(
                "Порушено строк реєстрації ({}) на {} дн. {}",
                ua_date(rules.deadline(doc.date)),
                late.days_late,
                crate::domain::rules::SCALE_END_NOTE
            ),
        ))
    } else if late.days_late > 0 {
        Some(late_notice(rules, doc, &late))
    } else {
        None
    })
}

/// `vat.erpn.submit`: sends a posted tax invoice or adjustment to the (simulated) ERPN.
pub fn submit(ctx: &mut WriteCtx<'_>, doc_id: &Id, on: Option<NaiveDate>) -> Result<Registration> {
    let doc = load_issued(ctx, doc_id)?;
    check_submittable(ctx, &doc)?;
    let on = on.unwrap_or_else(|| ctx.today());
    if on < doc.date {
        return Err(Error::field(
            "date",
            format!(
                "Дата подання {} раніша за дату документа {}",
                ua_date(on),
                ua_date(doc.date)
            ),
        ));
    }

    let verdict = evaluate(ctx, &doc, on)?;
    let status = verdict.status;
    if status == Submitted::Registered && is_decrease(&doc)? {
        registration_period_open(&ctx.read(), &doc, on)?;
    }
    let (reg_number, registered_at) = if status == Submitted::Registered {
        (Some(next_reg_number(ctx)?), Some(on))
    } else {
        (None, None)
    };
    let rec = Submission {
        doc_id: doc.id,
        status,
        reason: verdict.reason,
        submitted_at: on,
        registered_at,
        reg_number,
        explanation: None,
        snapshot: erpn::snapshot(&doc, &erpn::requisites::for_submission(&ctx.read(), &doc)?)?,
    };
    erpn::store(ctx, &doc.org, &rec, ErpnAction::Submit.code())?;
    book_registration(ctx, &doc, &rec)?;

    let mut warnings = Vec::new();
    // A rejected document is submitted again, and its lateness is judged then; that the penalty is
    // transitional is told in any case.
    let rules = rules_of(ctx, &doc)?;
    if status != Submitted::Rejected || !rules.supported() {
        warnings.extend(late_warning(ctx, &rules, &doc, on)?);
    }
    Ok(Registration {
        sea_shortage: verdict.sea_shortage,
        ..Registration::of(&doc, warnings)
    })
}

/// Refuses a document that cannot be sent: the external mode, a draft, a document that ЄРПН already
/// holds, an adjustment that does not name its tax invoice.
fn check_submittable(ctx: &ReadCtx<'_>, doc: &Document) -> Result<()> {
    let label = doc_label(doc);
    refuse_external(ctx, doc, "надсилання в навчальний симулятор ЄРПН")?;
    if doc.deletion_mark {
        return Err(Error::business(format!(
            "{label} {}: документ позначено на вилучення, реєструвати його не можна",
            doc.number
        )));
    }
    if !doc.is_posted() {
        return Err(Error::business(format!(
            "{label} {}: перед реєстрацією в ЄРПН проведіть документ",
            doc.number
        )));
    }
    if let Some(rec) = erpn::submission(ctx, &doc.id)? {
        let msg = match rec.status {
            Submitted::Registered => Some(format!(
                "{label} {}: документ уже зареєстровано в ЄРПН (№ {})",
                doc.number,
                // saturate: a record without the registration number names none
                rec.reg_number.unwrap_or_default()
            )),
            Submitted::Suspended => Some(format!(
                "Реєстрацію документа {} зупинено: подайте пояснення й копії документів",
                doc.number
            )),
            Submitted::AwaitingBuyer => Some(format!(
                "Документ {} очікує реєстрації покупцем",
                doc.number
            )),
            Submitted::Rejected => None,
        };
        if let Some(m) = msg {
            return Err(Error::business(m));
        }
    }
    // An adjustment names the tax invoice it adjusts (Порядок № 1307 п. 21; HPODNUM, HPODFILL). An
    // adjustment of a tax invoice of the previous program is not registered until the accountant
    // gives that invoice's number and date.
    if doc.doc_type == TAX_ADJUSTMENT
        && crate::invoices::documents::tax_adjustment::adjusted(ctx, doc)?.is_none()
    {
        return Err(Error::field(
            TaxAdjustmentHeader::F.previous_invoice_number.name(),
            format!(
                "Розрахунок коригування {} не називає податкової накладної, що коригується: впишіть номер і дату ПН попередньої програми та графи її рядка зі знаком «−» (п. 21, 23 Порядку № 1307) — без них ЄРПН розрахунок не прийме",
                doc.number
            ),
        ));
    }
    Ok(())
}

/// `vat.erpn.explain`: explanation of a suspended document → registered by the commission. The
/// timeliness is judged by the original submission date.
pub fn explain(
    ctx: &mut WriteCtx<'_>,
    doc_id: &Id,
    text: &str,
    on: Option<NaiveDate>,
) -> Result<Registration> {
    let doc = load_issued(ctx, doc_id)?;
    refuse_external(ctx, &doc, "пояснення в навчальному симуляторі ЄРПН")?;
    let mut rec = match erpn::submission(ctx, &doc.id)? {
        Some(r) if r.status == Submitted::Suspended => r,
        _ => {
            return Err(Error::business(format!(
                "Пояснення подається лише до документа, реєстрацію якого зупинено. Стан документа {}: {}",
                doc.number,
                erpn::status_of(ctx, &doc.id)?.label().to_lowercase()
            )));
        }
    };
    let text = text.trim();
    if text.chars().count() < 10 {
        return Err(Error::field(
            "text",
            "Пояснення має містити щонайменше 10 символів: опишіть операцію та додані документи",
        ));
    }
    let on = on.unwrap_or_else(|| ctx.today()).max(rec.submitted_at);
    if is_decrease(&doc)? {
        registration_period_open(&ctx.read(), &doc, on)?;
    }
    rec.status = Submitted::Registered;
    rec.reason = "Зареєстровано за рішенням комісії після розгляду пояснень".to_string();
    rec.explanation = Some(text.to_string());
    rec.registered_at = Some(on);
    rec.reg_number = Some(next_reg_number(ctx)?);
    erpn::store(ctx, &doc.org, &rec, ErpnAction::Explain.code())?;
    book_registration(ctx, &doc, &rec)?;
    Ok(Registration::of(&doc, Vec::new()))
}

/// `vat.erpn.registerByBuyer`: simulated registration of a decreasing adjustment by the buyer. The
/// liabilities are reduced on the registration date (entry Dt 641 Ct 643 of that date).
pub fn buyer_register(
    ctx: &mut WriteCtx<'_>,
    doc_id: &Id,
    on: Option<NaiveDate>,
) -> Result<Registration> {
    let doc = load_issued(ctx, doc_id)?;
    refuse_external(
        ctx,
        &doc,
        "реєстрація покупцем у навчальному симуляторі ЄРПН",
    )?;
    let mut rec = match erpn::submission(ctx, &doc.id)? {
        Some(r) if r.status == Submitted::AwaitingBuyer => r,
        _ => {
            return Err(Error::business(format!(
                "Документ {} не очікує реєстрації покупцем",
                doc.number
            )));
        }
    };
    let on = on.unwrap_or_else(|| ctx.today()).max(rec.submitted_at);
    registration_period_open(&ctx.read(), &doc, on)?;
    rec.status = Submitted::Registered;
    rec.reason = "Зареєстровано покупцем".to_string();
    rec.registered_at = Some(on);
    rec.reg_number = Some(next_reg_number(ctx)?);
    erpn::store(ctx, &doc.org, &rec, ErpnAction::BuyerRegister.code())?;
    book_registration(ctx, &doc, &rec)?;
    Ok(Registration::of(&doc, Vec::new()))
}
