//! The consolidated tax invoice typed in by hand while the books charge no liabilities.
//!
//! The liabilities of п. 198.5 and ст. 199 ПКУ are booked by the use of the purchase (an event of
//! `vat_events`) or by a manual operation, and the consolidated tax invoice books nothing
//! (`module_sdk_ledger::vat::liability`). One drawn up without either goes to the return and not to
//! 641, so the return and the books differ by its VAT.

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::{TaxInvoiceHeader, by_hand};
use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::rows::InvoiceTotals;
use crate::invoices::queries::compensating::USAGE_LABEL;
use crate::invoices::queries::first_event::{SpecialKind, load_special};
use crate::model::rates::money;
use crate::model::reasons::ReasonType;
use crate::rules::VatNotice;

/// The warning of a consolidated tax invoice without documents of its liabilities, whose VAT is
/// above what the books charged for its reason in the month and the other invoices leave.
pub(super) fn liability_missing(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Notice>> {
    let h = TaxInvoiceHeader::F;
    let Some(reason) = doc.header.read(h.reason_type)? else {
        return Ok(None);
    };
    let kinds = kinds_of(reason);
    if kinds.is_empty() || doc.header.blank_at(h.consolidated) || !of_no_document(doc)? {
        return Ok(None);
    }

    let own = doc.totals.read_or_default(InvoiceTotals::F.vat)?;
    let left = charged(ctx, doc, kinds)? - drawn_up(ctx, doc, reason)?;
    // Some kopecks are the rounding of the rows.
    if own - left <= Amount::from_scaled(100) {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        VatNotice::ConsolidatedInvoiceWithoutLiability,
        h.reason_type.error(format!(
            "Зведена ПН — з ПДВ {}, а зобов'язань за п. 198.5, 199.1 ПКУ на неї в обліку нараховано {}: сама ПН проводок не робить, і декларація розійдеться з рахунком 641. Виберіть «{USAGE_LABEL}» у вхідній ПН — програма нарахує зобов'язання й складе зведену ПН сама — або проведіть Дт 949 Кт 641 «Ручною операцією» з роллю «Податкові зобов'язання»",
            money(own),
            money(left.max_of(Amount::ZERO)),
        )),
    )))
}

/// The events whose liabilities a consolidated tax invoice of the reason states (Порядок № 1307
/// п. 11).
fn kinds_of(reason: ReasonType) -> &'static [SpecialKind] {
    match reason {
        ReasonType::NotObjectSupplies => &[SpecialKind::NotObjectUse, SpecialKind::PartialUse],
        ReasonType::ExemptSupplies => &[SpecialKind::ExemptUse, SpecialKind::PartialUse],
        ReasonType::NonBusinessUse => &[SpecialKind::Conditional],
        ReasonType::CompensationIncrease
        | ReasonType::NonPayer
        | ReasonType::PaymentInKind
        | ReasonType::NonProductionUse
        | ReasonType::AssetLiquidation
        | ReasonType::AssetTransfer
        | ReasonType::Export
        | ReasonType::RegistrationAnnulment
        | ReasonType::DailyTotals
        | ReasonType::NonPayerNamed
        | ReasonType::NonresidentServices
        | ReasonType::MinBase
        | ReasonType::NonresidentBuyerServices
        | ReasonType::ExportSpecial => &[],
    }
}

/// Whether the invoice names no document of its liabilities: those of «Сформувати ПН» do.
pub(super) fn of_no_document(doc: &Document) -> Result<bool> {
    let h = TaxInvoiceHeader::F;
    Ok(doc.header.blank_at(h.source_document)
        && doc.header.read_or_default(h.source_documents)?.is_empty())
}

/// The VAT charged in the month of the invoice: by the events of `kinds` and by manual operations.
fn charged(ctx: &dyn PostingReads, doc: &Document, kinds: &[SpecialKind]) -> Result<Amount> {
    let month = Period::of(doc.date);
    let (from, to) = (month.first_day(), month.last_day());
    let by_events: Amount = load_special(ctx, &doc.org, from, to)?
        .iter()
        .filter(|e| kinds.contains(&e.kind))
        .map(|e| e.vat)
        .sum();

    let by_hand: Amount = by_hand::charged(ctx, &doc.org, month)?
        .into_iter()
        .map(|c| c.typed + c.by_program)
        .sum();
    Ok(by_events + by_hand)
}

/// The VAT of the other posted tax invoices of the reason in the month.
fn drawn_up(ctx: &dyn PostingReads, doc: &Document, reason: ReasonType) -> Result<Amount> {
    let month = Period::of(doc.date);
    let others = ctx.all_document_heads(&DocFilter {
        org: Some(doc.org),
        types: Some(vec![TAX_INVOICE.into()]),
        from: Some(month.first_day()),
        to: Some(month.last_day()),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    let mut vat = Amount::ZERO;
    for d in others.iter().filter(|d| d.id != doc.id) {
        if d.header.read(TaxInvoiceHeader::F.reason_type)? == Some(reason) {
            vat += d.totals.read_or_default(InvoiceTotals::F.vat)?;
        }
    }
    Ok(vat)
}

/// «Ручна операція» of the core.
pub(super) const MANUAL_OPERATION: &str = "manual_operation";
