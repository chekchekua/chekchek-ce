//! Stock accounts by item kind (the core's `module_sdk_ledger::stock`, shared with `mod-fuel`) and
//! shops at sale prices, recognised through the retail module's port
//! `module_sdk_ledger::stock::RetailPricing`.

use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::retail;
use module_sdk_ledger::typed::{FieldId, Ref};

pub use module_sdk_ledger::stock::{DEFAULT_STOCK, StockAccounts};

/// The name of the shop at sale prices kept on a warehouse, if any (the port `RetailPricing`;
/// without its provider there are no such shops). The retail module keeps the shop's goods on 282
/// at sale prices, so this module's documents do not apply to it.
pub fn sale_store(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    warehouse: &Ref<Warehouse>,
) -> Result<Option<String>> {
    Ok(retail::sale_store(ctx, org, warehouse)?.map(|s| s.name))
}

/// Rejects a document of this module for a shop at sale prices.
pub fn refuse_sale_store(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    field: FieldId<Ref<Warehouse>, impl Sized>,
    warehouse: Option<Ref<Warehouse>>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if let Some(wh) = warehouse
        && let Some(name) = sale_store(ctx, org, &wh)?
    {
        errors.push(FieldError::new(
            field.name(),
            format!(
                "«{name}» — магазин у цінах продажу. Для магазину в цінах продажу використовуйте документи модуля «Роздріб»"
            ),
        ));
    }
    Ok(())
}
