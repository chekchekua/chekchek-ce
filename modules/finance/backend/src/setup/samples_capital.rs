//! The sample documents of the share capital and of the capitalized borrowing costs (see
//! [`super::samples`]). In December of the demo year two fictional participants register a capital,
//! one of them contributes a machine and goods for the stake and then leaves the company. The demo
//! company is a micro enterprise, which capitalizes no borrowing costs (НП(С)БО 31 п. 4), so that
//! sample belongs to a medium enterprise of its own.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{
    CONTRACT_KIND_OTHER, CashFlowActivity, ContractData, CounterpartyData, CounterpartyKind,
    EnterpriseCategory, ItemData, ItemKind, OrgKind, OrgTaxSystem, OrganizationData, Unit,
    WarehouseData, WarehouseKind,
};
use module_sdk_ledger::core_docs::{EntryLine, ManualOperation, ManualOperationTables};
use module_sdk_ledger::kernel::{CurAmount, Percent, Qty};
use module_sdk_ledger::kinds::{Contract, Counterparty, Item, Organization, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Body, Kind, Ref, SubcontoValue};

use super::samples::{SampleAsset, company, counterparty, december, post, post_noted, post_with};
use crate::documents::capital_change::{
    CapitalChange, CapitalChangeDoc, ChangeHeader, ChangeRow, ChangeTables,
};
use crate::documents::capital_contribution::{
    AssetRow, CapitalContribution, ContributionHeader, ContributionTables, StockRow,
};
use crate::documents::interest_capitalization::{CapitalizationHeader, InterestCapitalization};
use crate::documents::participant_exit::{ExitHeader, ParticipantExit};
use crate::domain::dates::PayDay;
use crate::domain::interest::DayCount;
use crate::domain::schedule::ScheduleMethod;
use crate::extensions::contract::ContractTerms;
use crate::model::fin_kind::FinKind;
use crate::queries::capital;

/// Document types the builder covers.
pub const TYPES: &[&str] = &[
    CapitalChangeDoc::CODE,
    CapitalContribution::CODE,
    ParticipantExit::CODE,
    InterestCapitalization::CODE,
];

/// The decision of the participants the documents of the capital name.
const DECISION: &str = "Протокол загальних зборів учасників № 2 (зразок)";

/// Builds the samples for `org` in December of `year`.
pub fn build(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<BTreeMap<&'static str, Id>> {
    let stays = participant(ctx, "Зразкова Марія Олегівна (зразок)", "3011122233")?;
    let leaves = participant(ctx, "Зразковий Петро Іванович (зразок)", "2900000016")?;
    let stake = |counterparty, amount| {
        Body::of(&ChangeRow {
            counterparty,
            amount: Amount::from_int(amount),
        })
    };
    let registered = post_with(
        ctx,
        CapitalChangeDoc::CODE,
        org,
        december(year, 1)?,
        Body::of(&ChangeHeader {
            operation: CapitalChange::Registration,
            decision: DECISION.to_string(),
        }),
        Body::new().table(
            ChangeTables::F.participants,
            [stake(stays, 60_000), stake(leaves, 40_000)],
        ),
    )?;
    let contributed = contribution(ctx, org, year, leaves)?;
    let left = exit(ctx, org, year, leaves)?;
    let capitalized = capitalization(ctx, year)?;

    Ok(BTreeMap::from([
        (CapitalChangeDoc::CODE, registered),
        (CapitalContribution::CODE, contributed),
        (ParticipantExit::CODE, left),
        (InterestCapitalization::CODE, capitalized),
    ]))
}

/// A participant who is an individual (a fictional РНОКПП with a valid check digit).
fn participant(ctx: &mut WriteCtx<'_>, name: &str, rnokpp: &str) -> Result<Ref<Counterparty>> {
    let c = CounterpartyData::F;
    let card = Body::new()
        .set(c.kind, CounterpartyKind::Person)
        .set(c.edrpou, rnokpp.to_string());
    counterparty(ctx, name, card)
}

/// The stake of 40 000,00 contributed by a machine of 36 000,00 and goods of 4 000,00.
fn contribution(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    year: i32,
    counterparty: Ref<Counterparty>,
) -> Result<Id> {
    let machine = SampleAsset {
        name: "Верстат фрезерний (зразок)",
        number: "ВК-З01",
        account: acc::MACHINERY.account(),
        expense: acc::OVERHEADS.account(),
        useful_life: 60,
        tax_group: "4",
    };
    let machine = AssetRow {
        asset: machine.create(ctx, org)?,
        agreed_value: Amount::from_int(36_000),
    };
    let goods = StockRow {
        item: tile(ctx)?,
        warehouse: warehouse(ctx)?,
        qty: Qty::from_int(40),
        agreed_value: Amount::from_int(4_000),
    };
    let t = ContributionTables::F;
    post_with(
        ctx,
        CapitalContribution::CODE,
        org,
        december(year, 5)?,
        Body::of(&ContributionHeader {
            counterparty,
            decision: DECISION.to_string(),
            contract: None,
            valuation: None,
            above_share: None,
        }),
        Body::new()
            .table(t.assets, [Body::of(&machine)])
            .table(t.goods, [Body::of(&goods)]),
    )
}

/// The goods of [`contribution`].
fn tile(ctx: &mut WriteCtx<'_>) -> Result<Ref<Item>> {
    let pcs = ctx.read().require_catalog_by_code(Unit::CODE, "pcs")?.id;
    let i = ItemData::F;
    let card = Body::new()
        .set(i.kind, ItemKind::Goods)
        .set(i.unit, Ref::new(pcs));
    let name = "Плитка керамічна (зразок)";
    Ok(Ref::new(
        ctx.create_catalog_item(Item::CODE, "", name, card.into())?
            .id,
    ))
}

/// The warehouse the goods of [`contribution`] come to.
fn warehouse(ctx: &mut WriteCtx<'_>) -> Result<Ref<Warehouse>> {
    let card = Body::new().set(WarehouseData::F.kind, WarehouseKind::Wholesale);
    let name = "Склад внесків (зразок)";
    Ok(Ref::new(
        ctx.create_catalog_item(Warehouse::CODE, "", name, card.into())?
            .id,
    ))
}

/// The participant leaves with 45 000,00 for the stake of 40 000,00; the capital is the smaller by
/// the stake.
fn exit(ctx: &mut WriteCtx<'_>, org: Id, year: i32, counterparty: Ref<Counterparty>) -> Result<Id> {
    let date = december(year, 20)?;
    let before = -ctx.read().account_net(
        &org,
        &AccountQuery::new(capital::CAPITAL),
        MomentBound::end_of_day(date),
    )?;
    post(
        ctx,
        ParticipantExit::CODE,
        org,
        date,
        Body::of(&ExitHeader {
            counterparty,
            basis: "Заява про вихід (зразок)".to_string(),
            nominal: None,
            unpaid: None,
            share_value: Amount::from_int(45_000),
            to_pay: None,
            registered_capital: before - Amount::from_int(40_000),
            use_contributed: None,
        }),
    )
}

/// A medium enterprise builds a workshop on a loan of 1 200 000,00 at 15 % a year: the bank pays the
/// builder on 1 December, and the interest of the month, 15 287,67, goes into the cost of the
/// workshop.
fn capitalization(ctx: &mut WriteCtx<'_>, year: i32) -> Result<Id> {
    let (first, last) = (december(year, 1)?, december(year, 31)?);
    let o = OrganizationData::F;
    let card = Body::new()
        .set(o.kind, OrgKind::Legal)
        .set(o.edrpou, "44000003".to_string())
        .set(o.vat_payer, false)
        .set(o.tax_system, OrgTaxSystem::General)
        .set(o.enterprise_category, EnterpriseCategory::Medium)
        .set(o.director, "Зразковий Олег Іванович".to_string())
        .set(o.accounting_start_date, first);
    let name = "ТОВ «Приклад-Буд» (зразок)";
    let org = ctx
        .create_catalog_item(Organization::CODE, "", name, card.into())?
        .id;
    let bank = counterparty(ctx, "АТ «Приклад-Банк» (зразок)", company("44000004"))?;
    let workshop = SampleAsset {
        name: "Цех (зразок)",
        number: "КФ-З01",
        account: acc::BUILDINGS.account(),
        expense: acc::OVERHEADS.account(),
        useful_life: 240,
        tax_group: "3.1",
    };
    let workshop = workshop.create(ctx, org)?;
    let contract = loan(ctx, org, year, bank)?;

    // The bank pays the builder straight from the loan.
    let e = EntryLine::F;
    let paid = Body::new()
        .set(e.dr, acc::CAPITAL_CONSTRUCTION.account())
        .set(e.dr_sub1, SubcontoValue::Ref(workshop.id()))
        .set(e.cr, acc::LONG_TERM_BANK_LOANS_UAH.account())
        .set(e.cr_sub1, SubcontoValue::Ref(bank.id()))
        .set(e.cr_sub2, SubcontoValue::Ref(contract.id()))
        .set(e.amount, Amount::from_int(1_200_000));
    post_noted(
        ctx,
        ManualOperation::CODE,
        org,
        first,
        "Оплата підряднику за будівництво цеху за рахунок кредиту (зразок)",
        Body::new(),
        Body::new().table(ManualOperationTables::F.entries, [paid]),
    )?;
    post(
        ctx,
        InterestCapitalization::CODE,
        org,
        last,
        Body::of(&CapitalizationHeader {
            contract,
            qualifying_asset: workshop,
            date_from: first,
            date_to: last,
            interest: None,
            investment_income: None,
            capitalized: None,
        }),
    )
}

/// The loan contract of [`capitalization`]: five years, the principal at the end.
fn loan(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    year: i32,
    bank: Ref<Counterparty>,
) -> Result<Ref<Contract>> {
    let (k, t) = (ContractData::F, ContractTerms::F);
    let card = Body::new()
        .set(k.org, Ref::new(org))
        .set(k.counterparty, bank)
        .set(k.kind, CONTRACT_KIND_OTHER.to_string())
        .set(k.activity, CashFlowActivity::Financing)
        .set(t.fin_kind, FinKind::LoanReceived)
        .set(t.account, acc::LONG_TERM_BANK_LOANS_UAH.account())
        .cur_text(t.principal, CurAmount::uah(Amount::from_int(1_200_000)))
        .set(t.rate, Percent::from_int(15))
        .set(t.day_count, DayCount::Act365)
        .set(t.schedule_method, ScheduleMethod::Bullet)
        .set(t.start_date, december(year, 1)?)
        .set(t.maturity_date, december(year + 5, 1)?)
        .set(t.payment_day, PayDay::Last)
        .set(t.first_payment_date, december(year, 31)?);
    let name = "Кредитний договір № К-З1 (зразок)";
    let item = ctx.create_catalog_item(Contract::CODE, "", name, card.into())?;
    Ok(Ref::new(item.id))
}
