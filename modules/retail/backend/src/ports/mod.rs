//! The ports the module provides. Shops at sale prices (`module_sdk_ledger::stock::RetailPricing`):
//! through this port trade receives goods straight into a shop and inventory rejects its documents
//! for a shop, without depending on this crate. The group of a Z-report's daily tax invoice
//! (`module_sdk_ledger::vat::daily_invoice`): the VAT module uses it to issue its tax invoices of
//! type 11. The goods of the shops for an entrepreneur's «Облік товарних запасів»
//! (`module_sdk_ledger::ports::GoodsPapers`). The goods the shops sold exempt, for Д4 of the VAT
//! return (`module_sdk_ledger::ports::ExemptGoods`). The shops to count before the annual statements
//! (`module_sdk_ledger::ports::InventoryCounts`). The revenue of the shops for the pay of the
//! sellers (`module_sdk_ledger::ports::MeasuredWorks`).

mod exempt_goods;
mod goods_flows;
mod goods_papers;
mod inventory_counts;
mod measured_works;
mod retail_pricing;

use module_sdk_ledger::prelude::*;

use crate::documents::retail_sales_report::RetailSalesReport;

pub use retail_pricing::Shops;

/// Provides the ports of the module (a purchase received into a shop through the port moves the
/// registers of the shop: the extension `crate::extensions::purchase`).
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::stock::RetailPricing>(Shops);
    m.contribute::<dyn module_sdk_ledger::ports::ExemptGoods>(exempt_goods::StoreExemptGoods);
    m.contribute::<dyn module_sdk_ledger::ports::InventoryCounts>(inventory_counts::ShopCounts);
    goods_papers::register(m);
    m.contribute::<dyn module_sdk_ledger::ports::GoodsFlows>(goods_flows::ShopTransfers);
    m.contribute::<dyn module_sdk_ledger::ports::MeasuredWorks>(measured_works::ShopRevenue);
    // The module's option `retail.taxInvoiceGrouping` (п. 201.4 ПКУ) decides which Z-reports of a
    // day share a tax invoice of type 11; the VAT module does not read it itself.
    let group: module_sdk_ledger::vat::DailyGroup = crate::model::policy::daily_invoice_group;
    m.contribute::<module_sdk_ledger::vat::DailyInvoiceGroups>(
        module_sdk_ledger::app::ByDocType::of::<RetailSalesReport>(group),
    );
}
