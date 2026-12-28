//! The lines of the registry of the issued tax invoices and adjustments: the ЄРПН state, the
//! deadline and the penalty of each document as of a day (`vat.erpnStatus.list`,
//! `vat.deadline.list`), and the totals of a list.

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use module_sdk_ledger::typed::{AnyDocRef, TypedRow};

use super::penalty::late_penalty;
use super::simulator::{
    adjusted_id, counterparty_of, deadline_of, doc_label, external, reason_of, rules_of, sum_of,
    supplier_registers,
};
use super::{ErpnStatus, submission_in};
use crate::invoices::documents::rows::InvoiceTotals;
use crate::invoices::documents::tax_adjustment::{TaxAdjustmentHeader, signed_change};
use crate::invoices::documents::{TAX_ADJUSTMENT, TAX_INVOICE};
use crate::model::codes::AdjustmentKind;
use crate::model::reasons::ReasonType;

/// One line of `vat.erpnStatus.list` / `vat.deadline.list`.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatErpnStatusLine")]
pub struct StatusLine {
    pub doc_id: Id,
    #[serde(rename = "type")]
    pub doc_type: String,
    pub type_label: String,
    /// Kind of an adjustment (absent for a tax invoice).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<AdjustmentKind>,
    pub number: String,
    pub date: NaiveDate,
    pub posted: bool,
    pub counterparty: Option<Id>,
    #[serde(rename = "counterparty$")]
    pub counterparty_repr: String,
    pub total: Amount,
    pub vat: Amount,
    /// `total` signed by the change of the liabilities, as the list totals add it up
    /// ([`PeriodTotals`]): «+» for a tax invoice and an increasing adjustment, «−» for a decreasing
    /// one, the sign of its rows for a change of the nomenclature, and 0 for a correction that does
    /// not change the amount (п. 192.1 ПКУ; `tax_adjustment::signed_change`).
    pub signed_total: Amount,
    /// `vat` with the same sign.
    pub signed_vat: Amount,
    pub status: ErpnStatus,
    pub status_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub deadline: NaiveDate,
    /// A decreasing adjustment that the buyer registers (п. 192.1 абз. 5 ПКУ): its deadline runs
    /// from when the buyer receives it, and it carries no supplier penalty.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub buyer_registers: bool,
    /// Days left until the deadline (negative = overdue); `None` once registered.
    pub days_left: Option<i64>,
    pub days_late: i64,
    /// Penalty for a registered document, or a forecast as of today for a pending one.
    pub penalty: Amount,
    /// The penalty by the general scale from the VAT, for a document that the tax authority may fine
    /// by it instead of `penalty` ([`super::penalty::ScaleRisk`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub penalty_by_scale: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reg_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registered_at: Option<NaiveDate>,
    /// The document is registered in ЄРПН through M.E.Doc (`vat.erpnExternal = true`): the
    /// registration number and date are entered by `vat.erpn.record`, the simulator actions are
    /// not offered.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    /// The norm of the deadline (the article of the version it is read from), for the texts of
    /// the panel «Потребує уваги»; not a column of the list.
    #[serde(skip)]
    #[schemars(skip)]
    pub deadline_basis: Option<String>,
    /// The legal paragraph of the penalty ([`super::penalty::LatePenalty::basis`]), or `None` if there is no
    /// penalty.
    #[serde(skip)]
    #[schemars(skip)]
    pub penalty_basis: Option<String>,
    /// The article of the scale behind `penalty_by_scale`.
    #[serde(skip)]
    #[schemars(skip)]
    pub scale_basis: Option<String>,
}

/// The recipient of an issued document that has no counterparty, named as on its form: the payer
/// itself for the tax invoices of п. 198.5 / 199.1 ПКУ and of the other [`ReasonType::own_recipient`]
/// types (п. 11, 12 Порядку № 1307) and for their adjustments; «Неплатник» for the consolidated
/// invoice to non-payers. So the registry column «Контрагент» is not empty for a consolidated
/// invoice and its adjustment.
fn recipient_without_counterparty(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<String> {
    let reason = if doc.doc_type == TAX_INVOICE {
        reason_of(doc)?
    } else {
        match adjusted_id(doc)? {
            Some(id) => match ctx.document_opt(&id)? {
                Some(ti) => reason_of(&ti)?,
                None => None,
            },
            None => None,
        }
    };
    if reason.is_some_and(ReasonType::own_recipient) {
        return Ok(crate::invoices::regforms::own_party(ctx, &doc.org)?.name);
    }
    if reason == Some(ReasonType::NonPayer) {
        return Ok(crate::invoices::print::common::NON_PAYER.to_string());
    }
    Ok(String::new())
}

/// Status line of an issued document as of `today`.
pub fn status_line(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    today: NaiveDate,
) -> Result<StatusLine> {
    let rules = rules_of(ctx, doc)?;
    let rec = submission_in(ctx, &doc.org, AnyDocRef(doc.id))?;
    let status = rec
        .as_ref()
        .map(|r| r.status.status())
        // saturate: a document never submitted has no record: «не подано»
        .unwrap_or(ErpnStatus::NotSubmitted);
    let deadline = deadline_of(ctx, &rules, doc, rec.as_ref(), today)?;
    let penalty_date = match (&rec, status) {
        (Some(r), ErpnStatus::Registered | ErpnStatus::Suspended | ErpnStatus::AwaitingBuyer) => {
            r.submitted_at
        }
        _ => today,
    };
    let late = late_penalty(ctx, &rules, doc, penalty_date)?;
    let (penalty_by_scale, scale_basis) = late.by_scale.map(|r| (r.amount, r.basis)).unzip();
    let buyer_registers = !supplier_registers(ctx, doc)?;
    let cp = counterparty_of(doc)?;
    let (signed_vat, signed_total) = signed_amounts(doc)?;
    Ok(StatusLine {
        doc_id: doc.id,
        doc_type: doc.doc_type.clone(),
        type_label: doc_label(doc).to_string(),
        kind: if doc.doc_type == TAX_ADJUSTMENT {
            // A blank kind is a decrease, as in the form's default.
            Some(match doc.header.read(TaxAdjustmentHeader::F.kind)? {
                Some(k) => k,
                None => AdjustmentKind::Decrease,
            })
        } else {
            None
        },
        number: doc.number.clone(),
        date: doc.date,
        posted: doc.is_posted(),
        counterparty: cp,
        counterparty_repr: match cp {
            Some(c) => ctx.repr(&c.to_string())?,
            None => recipient_without_counterparty(ctx, doc)?,
        },
        total: sum_of(doc, InvoiceTotals::F.total)?,
        vat: sum_of(doc, InvoiceTotals::F.vat)?,
        signed_total,
        signed_vat,
        status,
        status_label: status.label().to_string(),
        reason: rec
            .as_ref()
            .map(|r| r.reason.clone())
            .filter(|r| !r.is_empty()),
        deadline,
        buyer_registers,
        days_left: if status == ErpnStatus::Registered {
            None
        } else {
            Some((deadline - today).num_days())
        },
        days_late: late.days_late,
        penalty: late.amount,
        penalty_by_scale,
        reg_number: rec.as_ref().and_then(|r| r.reg_number.clone()),
        registered_at: rec.as_ref().and_then(|r| r.registered_at),
        external: external(ctx, doc)?,
        deadline_basis: rules
            .deadline_basis(doc.date, buyer_registers)
            .map(str::to_string),
        penalty_basis: late.basis,
        scale_basis,
    })
}

/// Totals of the tax invoices and adjustments in a list of the registry or of the deadlines
/// (`vat.erpnStatusTotals.get`, `vat.deadlineTotals.get`). The client only shows them: it neither
/// adds up the lines nor gives an adjustment its sign.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatErpnTotals")]
pub struct PeriodTotals {
    /// The number of documents in the list.
    pub count: usize,
    /// The amount with VAT: tax invoices and increasing adjustments count with «+», decreasing ones
    /// with «−», a change of the nomenclature by the sign of its rows, and a correction that does
    /// not change the amount as zero (п. 192.1 ПКУ; [`signed_change`]).
    pub total: Amount,
    /// The VAT, with the same signs.
    pub vat: Amount,
    /// Σ `penalty` of the lines: the penalties for a late registration, charged or a forecast as
    /// of today ([`StatusLine::penalty`]).
    pub penalties: Amount,
}

/// [`PeriodTotals`] of the documents `documents` as their lines ([`status_line`]) show them on
/// `today`.
pub fn period_totals(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    documents: &[Document],
    today: NaiveDate,
) -> Result<PeriodTotals> {
    let lines = documents
        .iter()
        .map(|doc| status_line(ctx, doc, today))
        .collect::<Result<Vec<_>>>()?;
    Ok(PeriodTotals::of_lines(&lines))
}

impl PeriodTotals {
    /// Adds up the lines of a list (the [`status_line`] of each of its documents).
    pub fn of_lines(lines: &[StatusLine]) -> PeriodTotals {
        let mut out = PeriodTotals {
            count: lines.len(),
            total: Amount::ZERO,
            vat: Amount::ZERO,
            penalties: Amount::ZERO,
        };
        for line in lines {
            out.total += line.signed_total;
            out.vat += line.signed_vat;
            out.penalties += line.penalty;
        }
        out
    }
}

/// A document's `(vat, total)` signed by the change of the liabilities
/// ([`StatusLine::signed_total`]); also used for the documents of `vat.taxInvoice.generate`.
pub(crate) fn signed_amounts(doc: &Document) -> Result<(Amount, Amount)> {
    if doc.doc_type == TAX_ADJUSTMENT {
        let (vat, _, total) = signed_change(doc)?;
        Ok((vat, total))
    } else {
        Ok((
            sum_of(doc, InvoiceTotals::F.vat)?,
            sum_of(doc, InvoiceTotals::F.total)?,
        ))
    }
}

/// Issued documents (tax invoices and adjustments, not marked for deletion) dated in a range,
/// in date order.
pub fn issued_documents(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<Document>> {
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![TAX_INVOICE.into(), TAX_ADJUSTMENT.into()]),
        from: Some(from),
        to: Some(to),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    Ok(docs)
}
