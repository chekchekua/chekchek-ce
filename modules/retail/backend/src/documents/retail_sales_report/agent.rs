//! What a Z-report takes from the card of its store: the payment agent of «Інша форма оплати» (a
//! delivery service, an aggregator) and the ПРРО of the shop.
//!
//! The money of an agent is a claim on it, 377 [agent, contract], until «Надходження від платіжного
//! агента», and not money in transit (Інструкція № 291: 33 is money paid in and not credited yet).
//! `fill` marks the reports kept by these rules (`checkedByStoreCard`). A report booked before them
//! is reposted as it was: its cash on the desk without 308, no liabilities on the goods sold without
//! VAT. Saving it again takes up the current rules.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, TypedRow};

use super::lines::Payments;
use super::meta::{RetailSalesReport, ZReportHeader};
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;

/// Marks the report as kept by the rules of the store card. The agent itself is a derived field
/// (`documents::derived::Z_REPORT_AGENT`).
pub(super) fn fill(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    doc: &mut Document,
    store: Option<&Store>,
) -> Result<()> {
    let h = ZReportHeader::F;
    doc.header.write(h.checked_by_store_card, true);
    if is_of_store(ctx, doc, store)? {
        doc.header.write(h.prro_of_store, true);
    } else {
        doc.header.unset(h.prro_of_store);
    }
    Ok(())
}

/// Whether the ПРРО of the report is one of its shop: the card allows it, or the report has already
/// been accepted with it. The number is that of the fiscal report, and the shop may have replaced the
/// ПРРО since.
fn is_of_store(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    doc: &Document,
    store: Option<&Store>,
) -> Result<bool> {
    let h = ZReportHeader::F;
    let (Some(store), Some(prro)) = (store, doc.header.read(h.prro_fiscal_number)?) else {
        return Ok(false);
    };
    if store.prro_problem(ctx, &prro)?.is_none() {
        return Ok(true);
    }
    let Some(kept) = ctx.document_opt(&doc.id)? else {
        return Ok(false);
    };
    let accepted = kept.is_posted() || kept.header.read(h.prro_of_store)? == Some(true);
    Ok(accepted
        && kept.header.read(h.store.store)? == Some(store.id)
        && kept.header.read(h.prro_fiscal_number)? == Some(prro))
}

/// The report is of a ПРРО of its shop, and the other form of payment has its agent.
pub(super) fn check(
    draft: &DocDraft<RetailSalesReport>,
    ctx: &dyn PostingReads,
    store: Option<&Store>,
    payments: &Payments,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let (header, h) = (&draft.header, ZReportHeader::F);
    if header.agent.is_some() && header.agent_contract.is_none() {
        errors.push(FieldError::new(
            h.agent_contract.name(),
            "Вкажіть договір з платіжним агентом",
        ));
    }
    if header.checked_by_store_card != Some(true) {
        return Ok(());
    }
    if let (Some(store), Some(prro)) = (store, &header.prro_fiscal_number)
        && header.prro_of_store != Some(true)
        && let Some(problem) = store.prro_problem(ctx, prro)?
    {
        errors.push(FieldError::new(h.prro_fiscal_number.name(), problem));
    }
    let paid_otherwise = !payments.sales_other.is_zero() || !payments.returns_other.is_zero();
    if paid_otherwise
        && header.agent.is_none()
        && !RetailPolicy::for_org(ctx, &draft.doc.org, draft.doc.date)?
            .other_payment_without_agent()
    {
        errors.push(FieldError::new(
            h.agent.name(),
            "Вкажіть платіжного агента чи службу доставки, що прийняли «іншу форму оплати», — тут або в картці магазину. Якщо це перекази покупців на ваш рахунок, вкажіть 333 в обліковій політиці, поле «Інша форма оплати Z-звіту без платіжного агента»",
        ));
    }
    Ok(())
}
