//! The sample documents of the counts for the print samples (`super::samples`): the acts of the
//! cash desk, of the money in the banks and of the settlements, and the protocol of the commission,
//! by the books of the demo year.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::cash::{Holder, HolderKind};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::samples;
use module_sdk_ledger::stored_id;
use module_sdk_ledger::typed::{Account, Body, Ref};

use super::samples::{commission, date, largest_debt, post};
use crate::documents::bank_count::{self, BANK_COUNT, BankCountRow, BankCountTables};
use crate::documents::cash_count::{self, CASH_COUNT, CashCountHeader, CashCountTables};
use crate::documents::count_common::CountOrder;
use crate::documents::count_protocol::{
    COUNT_PROTOCOL, ProtocolHeader, ProtocolRow, ProtocolTables,
};
use crate::documents::settlement_count::{SETTLEMENT_COUNT, SettlementRow, SettlementTables};

/// Builds one sample of the year.
type Build = fn(&mut WriteCtx<'_>, Id, i32) -> Result<Id>;

/// Registers the builders, one per document type.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    fn add(m: &mut ModuleBuilder<'_>, codes: &'static [&'static str; 1], build: Build) {
        m.contribute::<samples::Samples>(samples::sample(codes, move |ctx, org, year| {
            Ok(BTreeMap::from([(codes[0], build(ctx, org, year)?)]))
        }));
    }
    add(m, &[CASH_COUNT], cash);
    add(m, &[BANK_COUNT], bank);
    add(m, &[SETTLEMENT_COUNT], settlements);
    add(m, &[COUNT_PROTOCOL], protocol);
}

/// The header with the order of the counts.
fn ordered(year: i32) -> Result<Body> {
    let o = CountOrder::F;
    Ok(Body::new()
        .set(o.order_number, "15-І".to_string())
        .set(o.order_date, date(year, 12, 1)?))
}

/// The first holder of the kind of the organization, by code.
fn first_holder(ctx: &WriteCtx<'_>, org: Id, kind: HolderKind) -> Result<Holder> {
    let read = ctx.read();
    let mut cards = read.catalog_items(kind.catalog(), Some(&org))?;
    cards.retain(|c| !c.is_group && !c.deletion_mark);
    cards.sort_by(|a, b| a.code.cmp(&b.code));
    let Some(card) = cards.first() else {
        return Err(Error::business(
            "у демо-даних немає каси чи банківського рахунку",
        ));
    };
    Holder::from_item(&read, kind, card)
}

/// A cash desk whose money agrees with the books.
fn cash(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let on = date(year, 12, 31)?;
    let desk = first_holder(ctx, org, HolderKind::Cash)?;
    let book = cash_count::book_balance(&ctx.read(), &org, &desk, MomentBound::end_of_day(on))?;
    let h = CashCountHeader::F;
    let header = ordered(year)?
        .set(h.cash_desk, Ref::new(desk.id))
        .cur_text(h.actual_amount, book);
    let tables = Body::new().table(CashCountTables::F.commission, commission(ctx, org, on)?);
    post(ctx, CASH_COUNT, org, on, header, tables)
}

/// A bank account whose balance agrees with the statement.
fn bank(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let on = date(year, 12, 31)?;
    let account = first_holder(ctx, org, HolderKind::Bank)?;
    let book = bank_count::book_balance(&ctx.read(), &org, &account, on)?;
    let r = BankCountRow::F;
    let row = Body::new()
        .set(r.bank_account, Ref::new(account.id))
        .cur_text(r.statement_balance, book)
        .set(r.statement_date, on);
    let tables = Body::new()
        .table(BankCountTables::F.bank_accounts, [row])
        .table(BankCountTables::F.commission, commission(ctx, org, on)?);
    post(ctx, BANK_COUNT, org, on, ordered(year)?, tables)
}

/// The largest debt to a supplier on 631, or none.
fn supplier_debt(ctx: &WriteCtx<'_>, org: Id, on: Date) -> Result<Option<Body>> {
    let read = ctx.read();
    let rows = read.account_balance(
        &org,
        &AccountQuery::new(acc::SUPPLIERS.code()).by_subconto(2),
        MomentBound::end_of_day(on),
    )?;
    let Some(debt) = rows
        .iter()
        .filter(|r| r.net().is_negative() && r.sub[0].is_some())
        .min_by_key(|r| r.net())
    else {
        return Ok(None);
    };
    let [counterparty, contract, _] = &debt.sub;
    let Some(counterparty) = stored_id(counterparty.as_deref(), "аналітика «Контрагент» проводки")?
    else {
        return Ok(None);
    };
    let contract = stored_id(contract.as_deref(), "аналітика «Договір» проводки")?;
    let amount = debt.net().abs();
    let r = SettlementRow::F;
    Ok(Some(
        Body::new()
            .set(r.account, Account::parse(&debt.account, &read.chart()?)?)
            .set(r.counterparty, Ref::new(counterparty))
            .set_or_null(r.contract, contract.map(Ref::new))
            .set(r.agreed_amount, amount)
            .set(r.expired_amount, amount)
            .set(r.debt_subject, "Послуги (зразок)".to_string())
            .set(r.debt_since, date(2020, 1, 15)?),
    ))
}

/// The largest debts of a customer and to a supplier, the second past the limitation period, so
/// that the act of the payables prints too.
fn settlements(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let on = date(year, 12, 31)?;
    let (account, counterparty, contract, debt) = largest_debt(ctx, org, on)?;
    let r = SettlementRow::F;
    let customer = Body::new()
        .set(r.account, Account::parse(&account, &ctx.read().chart()?)?)
        .set(r.counterparty, Ref::new(counterparty))
        .set_or_null(r.contract, contract.map(Ref::new))
        .set(r.agreed_amount, debt)
        .set(r.debt_subject, "Товари (зразок)".to_string());
    let rows: Vec<Body> = [Some(customer), supplier_debt(ctx, org, on)?]
        .into_iter()
        .flatten()
        .collect();
    let tables = Body::new()
        .table(SettlementTables::F.counted_debts, rows)
        .table(SettlementTables::F.commission, commission(ctx, org, on)?);
    post(ctx, SETTLEMENT_COUNT, org, on, ordered(year)?, tables)
}

/// The protocol of one count without a difference.
fn protocol(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let on = date(year, 12, 31)?;
    let h = ProtocolHeader::F;
    let header = ordered(year)?.set(h.count_completed_on, on).set(
        h.commission_conclusion,
        "Умови зберігання запасів належні".to_string(),
    );
    let r = ProtocolRow::F;
    let row = Body::new()
        .set(r.count_act, "Інвентаризація каси № 1 (зразок)".to_string())
        .set(r.shortage_amount, Amount::ZERO)
        .set(r.surplus_amount, Amount::ZERO)
        .set(r.proposal, "Затвердити без зауважень".to_string());
    let tables = Body::new()
        .table(ProtocolTables::F.count_results, [row])
        .table(ProtocolTables::F.commission, commission(ctx, org, on)?);
    post(ctx, COUNT_PROTOCOL, org, on, header, tables)
}
