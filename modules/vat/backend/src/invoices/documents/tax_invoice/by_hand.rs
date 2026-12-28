//! The compensating liabilities (п. 198.5, ст. 199 ПКУ) that manual operations charge.
//!
//! The use of a purchase and the documents of the stock tell their liabilities as events of
//! `vat_events`, and «Сформувати ПН» draws up the consolidated tax invoice by them. A manual
//! operation Дт 949 (947) Кт 641 tells no event, so its tax invoice is typed in by hand, «не
//! пізніше останнього дня» of the month (Порядок № 1307 п. 11). Without it the liabilities are in
//! the books and not in line 4.1 of the return.

use module_sdk_ledger::acc;
use module_sdk_ledger::gl::EntryQuery;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::role::{RoleReader, VatPostingRole};

use super::TaxInvoiceHeader;
use super::unbooked::{MANUAL_OPERATION, of_no_document};
use crate::calculators::vat_line15;
use crate::invoices::documents::rows::InvoiceTotals;
use crate::invoices::documents::tax_adjustment::{self, TaxAdjustmentHeader};
use crate::invoices::documents::{TAX_ADJUSTMENT, TAX_INVOICE};
use crate::model::rates::money;
use crate::model::reasons::ReasonType;

/// The liabilities of a month that manual operations charge and no tax invoice states.
#[derive(Debug, Clone)]
pub struct Uninvoiced {
    /// The operations, in the order of their entries.
    pub operations: Vec<Operation>,
    /// What the tax invoices typed in by hand leave.
    pub vat: Amount,
}

/// A manual operation that charges liabilities to the expenses.
#[derive(Debug, Clone)]
pub struct Operation {
    pub id: Id,
    /// The accounts of the expenses.
    expenses: Vec<String>,
}

impl Uninvoiced {
    /// What the accountant reads of them.
    pub fn text(&self, ctx: &dyn PostingReads) -> Result<String> {
        let mut names = Vec::with_capacity(self.operations.len());
        for operation in &self.operations {
            let doc = ctx.document(&operation.id)?;
            names.push(format!(
                "{} від {}: Дт {} Кт 641",
                doc.number,
                module_sdk_ledger::kernel::format_date_ua(doc.date),
                operation.expenses.join(", ")
            ));
        }
        Ok(format!(
            "Зобов'язання з ПДВ {} (п. 198.5, 199.1 ПКУ) нараховано ручною операцією ({}), а зведеної ПН на них немає",
            money(self.vat),
            names.join("; ")
        ))
    }
}

/// The VAT that a manual operation charges to the expenses.
#[derive(Debug, Clone)]
pub(super) struct Charged {
    pub operation: Operation,
    /// By the entries of the accountant.
    pub typed: Amount,
    /// By the entries the program adds for a debt written off.
    pub by_program: Amount,
}

/// What to do about them.
pub const DRAW_UP: &str = "Бази програма не знає й сама накладної не складе. Створіть «Податкову накладну» на останній день місяця з ознакою «Зведена» і типом причини 08, 09 або 13 (08 — не об'єкт оподаткування, 09 — звільнені операції, 13 — не в господарській діяльності; п. 11 Порядку № 1307)";

/// The VAT that the manual operations of the month charge to the expenses, by operation.
pub(super) fn charged(ctx: &dyn PostingReads, org: &Id, month: Period) -> Result<Vec<Charged>> {
    let mut roles = RoleReader::new(ctx)?;
    let mut out: Vec<Charged> = Vec::new();
    // 94 with its subaccounts, 947 among them.
    let entries = ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        from: Some(month.first_day()),
        to: Some(month.last_day()),
        dr: Some(acc::OTHER_OPERATING_EXPENSES.code().into()),
        cr: Some(acc::TAXES.code().into()),
        ..Default::default()
    })?;

    for e in &entries {
        let manual = roles
            .document(&e.recorder_id)?
            .is_some_and(|d| d.doc_type == MANUAL_OPERATION);
        let liability = roles
            .role(e)?
            .is_some_and(|p| p.role == VatPostingRole::Liability);
        if !manual || !liability {
            continue;
        }
        let at = match out.iter().position(|c| c.operation.id == e.recorder_id) {
            Some(at) => at,
            None => {
                out.push(Charged {
                    operation: Operation {
                        id: e.recorder_id,
                        expenses: Vec::new(),
                    },
                    typed: Amount::ZERO,
                    by_program: Amount::ZERO,
                });
                out.len() - 1
            }
        };
        let expense = e.entry.dr.to_string();
        if !out[at].operation.expenses.contains(&expense) {
            out[at].operation.expenses.push(expense);
        }
        if e.source == vat_line15::CODE {
            out[at].by_program += e.entry.amount;
        } else {
            out[at].typed += e.entry.amount;
        }
    }
    Ok(out)
}

/// The liabilities of the month charged by hand without their tax invoice.
///
/// A manual operation that writes a debt off also carries the liabilities the program charges
/// (`calculators::vat_line15`). «Сформувати ПН» draws up their invoice, and
/// `vat.refund_self_invoice_missing` tells that it is missing, so only what is typed in is judged
/// here. An invoice of such an operation above what the program charged states typed liabilities.
pub fn uninvoiced(ctx: &dyn PostingReads, org: &Id, month: Period) -> Result<Option<Uninvoiced>> {
    let charged = charged(ctx, org, month)?;
    if charged.iter().all(|c| c.typed.is_zero()) || !ctx.is_vat_payer(org, month.last_day())? {
        return Ok(None);
    }

    let typed: Amount = charged.iter().map(|c| c.typed).sum();
    let by_program: Amount = charged.iter().map(|c| c.by_program).sum();
    let stated = stated(ctx, org, month)?;
    let vat = typed - stated.typed_in - (stated.of_write_offs - by_program).max_of(Amount::ZERO);
    // Some kopecks are the rounding of the rows.
    if vat <= Amount::from_scaled(100) {
        return Ok(None);
    }
    Ok(Some(Uninvoiced {
        operations: charged
            .into_iter()
            .filter(|c| !c.typed.is_zero())
            .map(|c| c.operation)
            .collect(),
        vat,
    }))
}

/// The VAT that the tax invoices of a month and the adjustments to them state.
#[derive(Debug, Clone, Copy)]
struct Stated {
    /// Of the invoices typed in by hand, which name no document.
    typed_in: Amount,
    /// Of the invoices «на себе», which name the operation writing the debt off.
    of_write_offs: Amount,
}

impl Stated {
    fn add(&mut self, source: Source, vat: Amount) {
        match source {
            Source::TypedIn => self.typed_in += vat,
            Source::WriteOff => self.of_write_offs += vat,
        }
    }
}

/// Where the liabilities of manual operations that a tax invoice states come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    TypedIn,
    WriteOff,
}

/// The VAT that the tax invoices of the liabilities of manual operations and the adjustments to them
/// state in the month.
fn stated(ctx: &dyn PostingReads, org: &Id, month: Period) -> Result<Stated> {
    let documents = ctx.all_document_heads(&DocFilter {
        org: Some(*org),
        types: Some(vec![TAX_INVOICE.into(), TAX_ADJUSTMENT.into()]),
        from: Some(month.first_day()),
        to: Some(month.last_day()),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })?;

    let mut stated = Stated {
        typed_in: Amount::ZERO,
        of_write_offs: Amount::ZERO,
    };
    for d in &documents {
        if d.doc_type == TAX_INVOICE {
            if let Some(source) = source_of(ctx, d)? {
                stated.add(source, d.totals.read_or_default(InvoiceTotals::F.vat)?);
            }
            continue;
        }
        // A decrease books its own entry Дт 641, so the invoice still states all that was typed in.
        if tax_adjustment::decreases_by_registration(ctx, d)? {
            continue;
        }
        // An adjustment counts in its own month, whatever the month of its invoice is.
        let Some(link) = d.header.read(TaxAdjustmentHeader::F.tax_invoice)? else {
            continue;
        };
        if let Some(invoice) = ctx.document_opt(&link.id())?
            && let Some(source) = source_of(ctx, &invoice)?
        {
            stated.add(source, tax_adjustment::signed_change(d)?.0);
        }
    }
    Ok(stated)
}

/// Which liabilities of manual operations a tax invoice states: `None` for the invoice of any other
/// event.
fn source_of(ctx: &dyn PostingReads, invoice: &Document) -> Result<Option<Source>> {
    let h = TaxInvoiceHeader::F;
    let Some(reason) = invoice.header.read(h.reason_type)? else {
        return Ok(None);
    };
    if !borne_by_seller(reason) {
        return Ok(None);
    }
    if of_no_document(invoice)? {
        return Ok(Some(Source::TypedIn));
    }

    let mut sources: Vec<Id> = invoice
        .header
        .read_or_default(h.source_documents)?
        .iter()
        .map(|l| l.id())
        .collect();
    sources.extend(invoice.header.read(h.source_document)?.map(|l| l.id()));
    for id in &sources {
        if ctx
            .document_opt(id)?
            .is_some_and(|d| d.doc_type == MANUAL_OPERATION)
        {
            return Ok(Some(Source::WriteOff));
        }
    }
    Ok(None)
}

/// Whether nobody pays the seller the VAT of a tax invoice of the type (Порядок № 1307 п. 8), so a
/// manual operation charges it to the expenses: the liabilities of п. 198.5, ст. 199 ПКУ, the
/// minimum base and the export at the special rates.
fn borne_by_seller(reason: ReasonType) -> bool {
    match reason {
        ReasonType::CompensationIncrease
        | ReasonType::PaymentInKind
        | ReasonType::NonProductionUse
        | ReasonType::AssetLiquidation
        | ReasonType::AssetTransfer
        | ReasonType::NotObjectSupplies
        | ReasonType::ExemptSupplies
        | ReasonType::RegistrationAnnulment
        | ReasonType::NonBusinessUse
        | ReasonType::MinBase
        | ReasonType::ExportSpecial => true,
        ReasonType::NonPayer
        | ReasonType::Export
        | ReasonType::DailyTotals
        | ReasonType::NonPayerNamed
        | ReasonType::NonresidentServices
        | ReasonType::NonresidentBuyerServices => false,
    }
}
