//! The module's seeder: the expense item «Комісійна винагорода» (рах. 93), the income item
//! «Відшкодування раніше списаних активів» (716) for claims on a shortage and the expense item of
//! the minimum VAT base (949, the core's `module_sdk_ledger::vat::min_base::EXPENSE_ITEM`), each
//! «create if missing» (`module_sdk_ledger::seeding`). The builder of the print samples is in
//! [`samples`].

pub mod samples;

use module_sdk_ledger::acc;
use module_sdk_ledger::app::Seed;
use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::core_catalogs::{ExpenseItemData, ExpenseKind, IncomeItemData};
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::samples::{Samples, sample};
use module_sdk_ledger::rule_start::changed;
use module_sdk_ledger::seeding::ensure_catalog_item;
use module_sdk_ledger::typed::{FieldSet, Kind};
use module_sdk_ledger::vat::min_base;

use crate::calculators::off_balance::AGENT_SHORTAGE_BY_COVER_DATE;
use crate::documents::codes;
use crate::model::COMMISSION_FEE;

/// Builds a card's data: the structure written over an empty row.
fn data<D: FieldSet>(d: D) -> Value {
    let mut row = Row::new();
    d.write(&mut row);
    Value::Object(row)
}

/// Seeds the items the documents of the module default to.
fn seed(ctx: &mut WriteCtx<'_>) -> Result<()> {
    // Інструкція № 291, рах. 93: «комісійні продавцям, торговим агентам»
    ensure_catalog_item(
        ctx,
        ExpenseItem::CODE,
        COMMISSION_FEE.code(),
        "Комісійна винагорода",
        data(ExpenseItemData {
            account: Some(acc::SELLING_EXPENSES.account()),
            kind: Some(ExpenseKind::Selling),
            cost_element: None,
        }),
    )?;
    // Інструкція № 291, субрах. 716 is for recovering a loss from a culpable person.
    ensure_catalog_item(
        ctx,
        IncomeItem::CODE,
        IncomeItem::LOSS_RECOVERY.code(),
        "Відшкодування раніше списаних активів",
        data(IncomeItemData {
            account: Some(acc::WRITTEN_OFF_ASSETS_RECOVERED.account()),
        }),
    )?;
    // Creates the expense item for the liabilities on the minimum base of a transfer (п. 188.1 ПКУ,
    // 949).
    ensure_catalog_item(
        ctx,
        ExpenseItem::CODE,
        min_base::EXPENSE_ITEM,
        min_base::EXPENSE_ITEM_NAME,
        data(ExpenseItemData {
            account: Some(acc::OTHER_OPERATING_EXPENSE_ITEMS.account()),
            kind: Some(ExpenseKind::Other),
            cost_element: None,
        }),
    )?;
    Ok(())
}

/// Registers the seeder and the builder of the print samples.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<Samples>(sample(codes::TYPES, samples::build));
    m.predefined(
        ExpenseItem::CODE,
        [COMMISSION_FEE.code(), min_base::EXPENSE_ITEM],
    );
    m.predefined(IncomeItem::CODE, [IncomeItem::LOSS_RECOVERY.code()]);
    m.seed(Seed::run("consignment.items", seed));
    changed(m, &AGENT_SHORTAGE_BY_COVER_DATE);
}
