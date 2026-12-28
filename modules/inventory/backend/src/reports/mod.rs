//! Reports: `inventory.stock_balance` (quantity and cost by warehouse and item, optionally by batch),
//! `inventory.stock_card` (movements with a running balance), with drill-down
//! `inventory.stock_balance` → `inventory.stock_card` → document, and `inventory.writedowns` (write-downs to net
//! realisable value and restorations by document, drill-down to the document),
//! `inventory.low_value_statement` → `inventory.low_value_card` (the low-value items in use by person
//! and place). The parameters
//! and the columns are structures (`#[derive(ReportParams)]`, `#[derive(ReportRow)]`).

mod inventory_writedowns;
mod low_value_card;
mod low_value_statement;
mod stock_balance;
mod stock_card;

pub use inventory_writedowns::{WRITEDOWNS_REPORT, WritedownsReport};
pub use low_value_card::{LOW_VALUE_CARD, LowValueCard};
use low_value_statement::print::low_value_statement_form::LowValueStatementForm;
pub use low_value_statement::{LOW_VALUE_STATEMENT, LowValueStatement};
pub use stock_balance::{STOCK_BALANCE, StockBalance};
pub use stock_card::{STOCK_CARD, StockCard, StockCardParams, card_params};

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::core_catalogs::{Item, ItemData, STOCK_ITEM_KINDS, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::Ref;

/// Registers the reports.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.report(StockBalance);
    m.report(StockCard);
    m.report(WritedownsReport);
    m.report(LowValueStatement).print(LowValueStatementForm);
    m.report(LowValueCard);
    for p in inventory_writedowns::placements() {
        m.menu(Menu::place(ItemRef::report(WRITEDOWNS_REPORT), p));
    }
    // The card of an item in a warehouse the reports of other modules open (`stock::card`).
    m.contribute::<module_sdk_ledger::stock::StockCard>(module_sdk_ledger::stock::StockCardDrill(
        stock_card::card_drill,
    ));
}

/// The choice of the item parameter of a stock report: goods, not services (a soft one).
fn stock_item_param(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::values(ItemData::F.kind.name(), STOCK_ITEM_KINDS)
            .soft()
            .message("«{value}» — послуга, її не обліковують на складі"),
    )
}

/// The filter of the `stock` register by the optional warehouse and item of the parameters.
fn stock_filter(warehouse: Option<Ref<Warehouse>>, item: Option<Ref<Item>>) -> DimFilter {
    let f = StockRecord::F;
    DimFilter::new()
        .dim_opt(f.warehouse, warehouse.as_ref())
        .dim_opt(f.item, item.as_ref())
}

/// A flow cell: a zero amount or quantity is blank (`ReportRow::amount`, `ReportRow::qty`).
fn flow<T: PartialEq + Default>(v: T) -> Option<T> {
    (v != T::default()).then_some(v)
}
