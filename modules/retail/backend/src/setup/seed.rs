//! The seeder `retail.defaults`: the conditional buyer «Неплатник», the contract «Роздрібна
//! торгівля» of every organization, and expense and income items.

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{
    ExpenseItemData, ExpenseKind, IncomeItem, IncomeItemData, TaxData,
};
use module_sdk_ledger::kinds::{ExpenseItem, Organization, Tax};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::seeding::ensure_catalog_item;
use module_sdk_ledger::typed::{Body, Kind};

use crate::model::excise;
use crate::model::items::{
    ACQUIRING_FEE_ITEM, CASH_ROUNDING_ITEM, NATURAL_LOSS_ITEM, PAYMENT_AGENT_FEE_ITEM,
    RECOVERY_ITEM, SURPLUS_ITEM,
};
use crate::model::nonpayer::{ensure_contract, nonpayer};

/// `(code, name, account, kind)` of the module's expense items (the markdown below cost,
/// `inventory_writedown`, is a core item).
const EXPENSE_ITEMS: &[(&str, &str, acc::AnyAccount, ExpenseKind)] = &[
    (
        NATURAL_LOSS_ITEM,
        "Природний убуток у межах норм",
        acc::SHORTAGES_AND_SPOILAGE.any(),
        ExpenseKind::Other,
    ),
    (
        ACQUIRING_FEE_ITEM,
        "Комісія за еквайринг",
        acc::ADMINISTRATIVE_EXPENSES.any(),
        ExpenseKind::Admin,
    ),
    // The VAT of a return whose adjustment is past the 1095 days of п. 192.1 ПКУ.
    (
        crate::documents::retail_sales_report::EXPIRED_RETURN_VAT_ITEM,
        "ПДВ повернень без розрахунку коригування (п. 192.1 ПКУ)",
        acc::OTHER_OPERATING_EXPENSE_ITEMS.any(),
        ExpenseKind::Other,
    ),
];

/// `(code, name, account)` of the income items the module needs.
const INCOME_ITEMS: &[(&str, &str, acc::AnyAccount)] = &[
    (
        RECOVERY_ITEM,
        "Відшкодування раніше списаних активів",
        acc::WRITTEN_OFF_ASSETS_RECOVERED.any(),
    ),
    (
        SURPLUS_ITEM,
        "Оприбуткування лишків",
        acc::OTHER_OPERATING_INCOME_ITEMS.any(),
    ),
];

/// The predefined items the module seeds ([`seed_defaults`], [`seed_payment_agent_fee`]):
/// `(catalog, code)`.
pub fn predefined() -> impl Iterator<Item = (&'static str, &'static str)> {
    EXPENSE_ITEMS
        .iter()
        .map(|(code, ..)| *code)
        .chain([
            PAYMENT_AGENT_FEE_ITEM,
            CASH_ROUNDING_ITEM,
            excise::LOSS_ITEM,
        ])
        .map(|code| (ExpenseItem::CODE, code))
        .chain(
            INCOME_ITEMS
                .iter()
                .map(|(code, ..)| *code)
                .chain([CASH_ROUNDING_ITEM])
                .map(|code| (IncomeItem::CODE, code)),
        )
        // «Неплатник» and the contract «Роздрібна торгівля», which the first retail document
        // creates (`model::nonpayer`), are found by their codes, so their codes must not change.
        .chain([
            (Tax::CODE, excise::TAX.code()),
            (
                module_sdk_ledger::kinds::Counterparty::CODE,
                crate::model::nonpayer::NONPAYER,
            ),
            (
                module_sdk_ledger::kinds::Contract::CODE,
                crate::model::nonpayer::RETAIL_CONTRACT,
            ),
        ])
}

/// The seeder `retail.payment_agent_fee`: the expense item of the fee that a payment agent or a
/// delivery service withholds (93, П(С)БО 16 п. 19). It is a separate seeder, not a row of
/// `retail.defaults`, because that one has already run on the databases of an earlier release,
/// while a new seeder runs once on every database, the existing ones included
/// (`ModuleBuilder::seed`). Without the item the fee is still booked on 93
/// (`retail_agent_settlement::fee_expense`).
pub fn seed_payment_agent_fee(ctx: &mut WriteCtx<'_>) -> Result<()> {
    let data = Body::new()
        .set(ExpenseItemData::F.account, acc::SELLING_EXPENSES.account())
        .set(ExpenseItemData::F.kind, ExpenseKind::Selling);
    ensure_catalog_item(
        ctx,
        ExpenseItem::CODE,
        PAYMENT_AGENT_FEE_ITEM,
        "Комісія платіжних агентів і служб доставки",
        data.into(),
    )?;
    Ok(())
}

/// The seeder `retail.cash_rounding`: the items of the rounding of cash in the checks, an expense
/// (949) and an income (719) one. A seeder of its own, as [`seed_payment_agent_fee`].
pub fn seed_cash_rounding(ctx: &mut WriteCtx<'_>) -> Result<()> {
    const NAME: &str = "Заокруглення готівки в чеках";
    let expense = Body::new()
        .set(
            ExpenseItemData::F.account,
            acc::OTHER_OPERATING_EXPENSE_ITEMS.account(),
        )
        .set(ExpenseItemData::F.kind, ExpenseKind::Other);
    ensure_catalog_item(
        ctx,
        ExpenseItem::CODE,
        CASH_ROUNDING_ITEM,
        NAME,
        expense.into(),
    )?;
    let income = Body::new().set(
        IncomeItemData::F.account,
        acc::OTHER_OPERATING_INCOME_ITEMS.account(),
    );
    ensure_catalog_item(
        ctx,
        IncomeItem::CODE,
        CASH_ROUNDING_ITEM,
        NAME,
        income.into(),
    )?;
    Ok(())
}

/// The seeder `retail.excise`: the tax of the retail excise (641) and the expense item of the
/// excise on spoiled and missing goods. A seeder of its own, as [`seed_payment_agent_fee`].
pub fn seed_excise(ctx: &mut WriteCtx<'_>) -> Result<()> {
    let tax = Body::of(&TaxData {
        account: acc::TAXES.account(),
        budget_code: Some(excise::BUDGET_CODE.to_string()),
        payee_name: None,
        payee_code: None,
        payee_iban: None,
    });
    ensure_catalog_item(
        ctx,
        Tax::CODE,
        excise::TAX.code(),
        "Акцизний податок з роздрібного продажу",
        tax.into(),
    )?;
    let losses = Body::new()
        .set(
            ExpenseItemData::F.account,
            acc::OTHER_OPERATING_EXPENSE_ITEMS.account(),
        )
        .set(ExpenseItemData::F.kind, ExpenseKind::Other);
    ensure_catalog_item(
        ctx,
        ExpenseItem::CODE,
        excise::LOSS_ITEM,
        "Акцизний податок із зіпсованих і відсутніх товарів",
        losses.into(),
    )?;
    Ok(())
}

/// The seeder `retail.defaults`.
pub fn seed_defaults(ctx: &mut WriteCtx<'_>) -> Result<()> {
    for (code, name, account, kind) in EXPENSE_ITEMS {
        let data = Body::new()
            .set(ExpenseItemData::F.account, account.account())
            .set(ExpenseItemData::F.kind, *kind);
        ensure_catalog_item(ctx, ExpenseItem::CODE, code, name, data.into())?;
    }
    for (code, name, account) in INCOME_ITEMS {
        let data = Body::new().set(IncomeItemData::F.account, account.account());
        ensure_catalog_item(ctx, IncomeItem::CODE, code, name, data.into())?;
    }
    nonpayer(ctx)?;
    for org in ctx.catalog_items(Organization::CODE, None)? {
        if !org.is_group && !org.deletion_mark {
            ensure_contract(ctx, &org.id)?;
        }
    }
    Ok(())
}
