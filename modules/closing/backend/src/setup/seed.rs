//! The seeders of the module: the catalog items the closing steps rely on (the exchange
//! differences, the profit tax, the reserve for doubtful debts); the norms of the legislation are
//! [`crate::model::norms`].

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{
    ExpenseItemData, ExpenseKind, IncomeItem, IncomeItemData, TaxData,
};
use module_sdk_ledger::fx::revaluation::{GAIN_NON_OPERATING_ITEM, LOSS_NON_OPERATING_ITEM};
use module_sdk_ledger::kinds::{ExpenseItem, Tax};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Body, FieldSet, Kind};

use crate::closing::{DOUBTFUL_EXPENSE_ITEM, DOUBTFUL_INCOME_ITEM, PROVISION_RELEASE_ITEM};
use crate::documents::bad_debt_writeoff::WRITEOFF_ITEM;

/// Builds the JSON of a card's data: the structure written over an empty row.
fn card<D: FieldSet>(d: D) -> Value {
    Body::of(&d).into()
}

/// An expense item of other operating expenses on `account`.
fn expense(account: Account) -> Value {
    card(ExpenseItemData {
        account: Some(account),
        kind: Some(ExpenseKind::Other),
        cost_element: None,
    })
}

/// An income item on `account`.
fn income(account: Account) -> Value {
    card(IncomeItemData {
        account: Some(account),
    })
}

/// Catalog items the closing steps rely on; an item seeded before (some by the engine) is kept.
pub(crate) fn seed_catalog_items(ctx: &mut WriteCtx<'_>) -> Result<()> {
    for (catalog_type, code, name, data) in required() {
        module_sdk_ledger::seeding::ensure_catalog_item(ctx, catalog_type, code, name, data)?;
    }
    Ok(())
}

/// Seeder `closing.provision_items`: the income item of a decrease of a provision. A seeder of its
/// own, because [`seed_catalog_items`] has already run in the bases of the earlier releases and
/// never runs again there: without the item the entry Дт 47 Кт 719 would have no income item.
pub(crate) fn seed_provision_items(ctx: &mut WriteCtx<'_>) -> Result<()> {
    let (catalog_type, code, name, data) = provision_release();
    module_sdk_ledger::seeding::ensure_catalog_item(ctx, catalog_type, code, name, data)?;
    Ok(())
}

/// Seeder `closing.bad_debt_items`: the expense item of a debt written off to the expenses. A seeder
/// of its own for the same reason as [`seed_provision_items`].
pub(crate) fn seed_bad_debt_items(ctx: &mut WriteCtx<'_>) -> Result<()> {
    let (catalog_type, code, name, data) = bad_debt_writeoff();
    module_sdk_ledger::seeding::ensure_catalog_item(ctx, catalog_type, code, name, data)?;
    Ok(())
}

/// The predefined items of the module ([`seed_catalog_items`], [`seed_provision_items`],
/// [`seed_bad_debt_items`]): `(catalog, code)`.
pub(crate) fn predefined() -> impl Iterator<Item = (&'static str, &'static str)> {
    required()
        .into_iter()
        .chain([provision_release(), bad_debt_writeoff()])
        .map(|(catalog, code, _, _)| (catalog, code))
}

/// `(catalog, code, name, data)` of the income item of a decrease of a provision.
fn provision_release() -> (&'static str, &'static str, &'static str, Value) {
    (
        IncomeItem::CODE,
        PROVISION_RELEASE_ITEM,
        "Зменшення забезпечень майбутніх витрат",
        income(acc::OTHER_OPERATING_INCOME_ITEMS.account()),
    )
}

/// `(catalog, code, name, data)` of the expense item of a debt written off to the expenses.
fn bad_debt_writeoff() -> (&'static str, &'static str, &'static str, Value) {
    (
        ExpenseItem::CODE,
        WRITEOFF_ITEM,
        "Списання безнадійної заборгованості",
        expense(acc::BAD_DEBTS.account()),
    )
}

/// `(catalog, code, name, data)` of the items the closing steps rely on.
fn required() -> [(&'static str, &'static str, &'static str, Value); 7] {
    [
        (
            IncomeItem::CODE,
            IncomeItem::FX_GAIN.code(),
            "Дохід від курсових різниць",
            income(acc::OPERATING_EXCHANGE_GAINS.account()),
        ),
        (
            ExpenseItem::CODE,
            ExpenseItem::FX_LOSS.code(),
            "Втрати від курсових різниць",
            expense(acc::OPERATING_EXCHANGE_LOSSES.account()),
        ),
        (
            IncomeItem::CODE,
            GAIN_NON_OPERATING_ITEM,
            "Дохід від неопераційної курсової різниці",
            income(acc::NON_OPERATING_EXCHANGE_GAINS.account()),
        ),
        (
            ExpenseItem::CODE,
            LOSS_NON_OPERATING_ITEM,
            "Втрати від неопераційних курсових різниць",
            expense(acc::NON_OPERATING_EXCHANGE_LOSSES.account()),
        ),
        (
            Tax::CODE,
            Tax::PROFIT_TAX.code(),
            "Податок на прибуток",
            card(TaxData {
                account: acc::TAXES.account(),
                budget_code: Some("11021000".to_string()),
                payee_name: None,
                payee_code: None,
                payee_iban: None,
            }),
        ),
        (
            ExpenseItem::CODE,
            DOUBTFUL_EXPENSE_ITEM,
            "Резерв сумнівних боргів",
            expense(acc::BAD_DEBTS.account()),
        ),
        (
            IncomeItem::CODE,
            DOUBTFUL_INCOME_ITEM,
            "Зменшення резерву сумнівних боргів",
            income(acc::OTHER_OPERATING_INCOME_ITEMS.account()),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::testing::TestApp;

    /// A base of an earlier release has run `closing.catalog_items` and has no item of the decrease
    /// of a provision: the next opening adds it.
    #[test]
    fn a_base_of_an_earlier_release_gets_the_item_of_the_provisions() {
        let mut t = TestApp::builder()
            .module(crate::ports::income_statement::stub::Statements)
            .module(crate::ClosingModule)
            .build();
        t.write(|ctx| {
            module_sdk_ledger::testing::unguarded(|| {
                ctx.test_conn().execute_batch(
                    "UPDATE pri_core_catalog_items SET code = 'absent_' || code
                      WHERE code = 'provision_release';
                     DELETE FROM sys_core_seeders WHERE name = 'closing.provision_items';
                     DELETE FROM sys_core_base_meta WHERE key = 'revision';",
                )
            })?;
            Ok(())
        });
        let app = t.app.clone();
        app.init(&mut t.conn).unwrap();
        let id = t.by_code(IncomeItem::CODE, PROVISION_RELEASE_ITEM);
        let item = t.read(|ctx| ctx.catalog_item(&id));
        assert_eq!(item.data["account"], "719");
    }

    #[test]
    fn seeder_is_idempotent_and_items_exist() {
        let mut t = TestApp::builder()
            .module(crate::ports::income_statement::stub::Statements)
            .module(crate::ClosingModule)
            .build();
        let before = t.ok("catalog.list", json!({"type": "tax"}))["total"].clone();
        t.write(seed_catalog_items);
        let after = t.ok("catalog.list", json!({"type": "tax"}))["total"].clone();
        assert_eq!(before, after);
        for (ty, code) in [
            ("income_item", "fx_gain"),
            ("expense_item", "fx_loss"),
            ("income_item", GAIN_NON_OPERATING_ITEM),
            ("expense_item", LOSS_NON_OPERATING_ITEM),
            ("tax", "profit_tax"),
        ] {
            t.by_code(ty, code);
        }
    }
}
