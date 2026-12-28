//! The cash order number of a Z-report, for the form command
//! `retail.salesReport.reserveCashOrderNumber` and the Z-report import: the next number in the
//! continuous numbering of the organization's cash orders. It comes from the core numbering service
//! `module_sdk_ledger::cash::reserve_order_number`, which draws on the same sequence as the cash
//! order documents of mod-cash (Положення НБУ № 148, п. 39 розд. IV: every receipt of the cash desk
//! is recorded in the cash book under its order number). A number already given is kept.
//!
//! The cash of the checks is in the ПРРО (308); the cash book records only what the cash desk
//! receives from it or issues to its cashier ([`Handover`]): a receipt order (ПКО) for the proceeds
//! handed in, an expense order (ВКО) for the cash the refunds lacked (Положення НБУ № 148, п. 25–27
//! розд. III, п. 40 розд. IV; Інструкція № 291, рах. 30). The refund itself is paid to the buyer by
//! the fiscal check, not by an expense order (п. 24 розд. III).

use module_sdk_ledger::acc;
use module_sdk_ledger::cash::{CashDeskData, OrderKind};
use module_sdk_ledger::kinds::CashDesk;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use super::CASH_ORDER_FIELD;
use super::lines::Payments;
use super::meta::{ZReportHeader, desk_of};
use crate::model::catalogs::Store;

/// The cash that passes between the ПРРО and the cash desk for a shift.
///
/// The usual order is meant: the shift hands in all its cash, and the desk issues what the refunds
/// lack. So a shift has one order at most; [`Handover::of`] is the only place that decides it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Handover {
    /// The proceeds less the refunds are handed to the desk.
    HandedIn(Amount),
    /// The desk issued the cash that the refunds lacked.
    Issued(Amount),
}

impl Handover {
    pub fn of(payments: &Payments) -> Option<Handover> {
        let net = payments.net_cash();
        if net.is_zero() {
            None
        } else if net.is_negative() {
            Some(Handover::Issued(-net))
        } else {
            Some(Handover::HandedIn(net))
        }
    }

    pub fn amount(self) -> Amount {
        match self {
            Handover::HandedIn(amount) | Handover::Issued(amount) => amount,
        }
    }

    pub fn order(self) -> OrderKind {
        match self {
            Handover::HandedIn(_) => OrderKind::Receipt,
            Handover::Issued(_) => OrderKind::Expense,
        }
    }
}

/// The handover of a Z-report. A report whose cash desk is the cash of the ПРРО itself (308 on its
/// card) has none: its cash is handed over by separate cash orders.
pub fn handover_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Handover>> {
    let Some(handover) = Handover::of(&Payments::of(doc)?) else {
        return Ok(None);
    };
    let Some(store) = doc.header.read(ZReportHeader::F.store.store)? else {
        return Ok(Some(handover));
    };
    let store = Store::load(ctx, &doc.org, &store, ZReportHeader::F.store.store.name())?;
    let chosen = doc.header.read(ZReportHeader::F.cash_desk)?;
    let Some(desk) = desk_of(chosen, &store) else {
        return Ok(Some(handover));
    };
    let account = desk_account(ctx, desk)?;
    Ok((!is_prro_cash(&ctx.chart()?, &account)).then_some(handover))
}

/// The account of a cash desk: 301 unless its card names another.
pub(super) fn desk_account(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    desk: Ref<CashDesk>,
) -> Result<String> {
    let card = ctx.catalog_item_of(CashDesk::CODE, &desk.id())?;
    Ok(card
        .data_draft::<CashDeskData>()
        .strict()?
        .account
        .map(|account| account.code().to_string())
        .filter(|account| !account.trim().is_empty())
        .unwrap_or_else(|| acc::CASH_UAH.code().into()))
}

/// Whether the account is the cash of the ПРРО (308).
pub(super) fn is_prro_cash(chart: &Chart, account: &str) -> bool {
    chart.is_under(account, acc::CASH_UAH_RRO.code())
}

/// Reserves the number of the cash order of a Z-report (when it has none and the cash moved).
pub fn reserve_cash_order(ctx: &mut WriteCtx<'_>, doc: &mut Document) -> Result<()> {
    // Keeps a number already given (by the accountant or an earlier save).
    if let Some(number) = doc.header.read(CASH_ORDER_FIELD)?
        && !number.trim().is_empty()
    {
        return Ok(());
    }
    let Some(handover) = handover_of(&ctx.read(), doc)? else {
        return Ok(());
    };
    let kind = handover.order();
    let Some(number) =
        module_sdk_ledger::cash::reserve_order_number(ctx, &doc.org, kind, doc.date)?
    else {
        return Err(Error::business(
            "Нумерація касових ордерів недоступна: модуль «Банк і каса» не підключено",
        ));
    };
    doc.header.write(CASH_ORDER_FIELD, number);
    Ok(())
}

/// Writes the kind of the Z-report's cash order next to its number (cash order numbering is keyed
/// by organization, year, kind and number). Without a number there is no kind.
pub fn write_kind(doc: &mut Document) -> Result<()> {
    let number = doc.header.read_or_default(CASH_ORDER_FIELD)?;
    if number.trim().is_empty() {
        doc.header.unset(super::CASH_ORDER_KIND_FIELD);
        return Ok(());
    }
    let kind = match Handover::of(&Payments::of(doc)?) {
        Some(handover) => handover.order(),
        // Nothing passes: the number given is that of the usual receipt order.
        None => OrderKind::Receipt,
    };
    doc.header
        .write(super::CASH_ORDER_KIND_FIELD, kind.code().to_string());
    Ok(())
}

/// The cash of a Z-report handed over without a cash order yet. The cash of an enterprise is recorded
/// in its cash book by a cash order (Положення НБУ № 148, п. 11 розд. II, п. 39, 40 розд. IV);
/// «фізичні особи-підприємці касової книги не ведуть» (п. 39 розд. IV). The program does not know
/// which stores are separate divisions without a cash book, so the message names them.
pub fn without_cash_order(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Handover>> {
    let number = doc.header.read_or_default(CASH_ORDER_FIELD)?;
    if !number.trim().is_empty() || ctx.tax_profile(&doc.org, doc.date)?.is_fop() {
        return Ok(None);
    }
    handover_of(ctx, doc)
}

/// The cash of a shift that stays in the ПРРО though the shop has a cash desk that keeps its own cash.
pub struct LeftInPrro {
    /// What the desk of the shop would receive or issue.
    pub handover: Handover,
    /// The name of the cash desk of the shop.
    pub desk: String,
}

/// The cash of a Z-report whose desk is the cash of the ПРРО (308) while the desk of its store is not:
/// the report hands nothing over and has no cash order, and the accountant may not expect it, because
/// the desk is taken by the number of the ПРРО on its card (Інструкція № 291, рах. 30).
pub fn left_in_prro(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    chosen: Option<Ref<CashDesk>>,
    store: &Store,
) -> Result<Option<LeftInPrro>> {
    let (Some(chosen), Some(of_store)) = (chosen, store.cash_desk) else {
        return Ok(None);
    };
    let Some(handover) = Handover::of(&Payments::of(doc)?) else {
        return Ok(None);
    };

    let chart = ctx.chart()?;
    let kept = is_prro_cash(&chart, &desk_account(ctx, chosen)?);
    if !kept || is_prro_cash(&chart, &desk_account(ctx, of_store)?) {
        return Ok(None);
    }

    let desk = ctx.catalog_item_of(CashDesk::CODE, &of_store.id())?.name;
    Ok(Some(LeftInPrro { handover, desk }))
}

/// Whether the application numbers the cash orders (the documents of the cash orders are
/// registered).
pub fn numbering_available(ctx: &ReadCtx<'_>) -> bool {
    OrderKind::Receipt.doc_type(ctx).is_some()
}
