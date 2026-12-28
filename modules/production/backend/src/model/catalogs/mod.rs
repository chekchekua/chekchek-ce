//! Catalogs of the module.

pub mod prod_bom;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::core_catalogs::FilledInResponses;

/// Registers the catalog types with their invariants.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.catalog(prod_bom::BomCatalog)
        .place(crate::model::SECTION, 10)
        .filled_in_responses()
        .typed::<prod_bom::Bom>()
        .invariants();
}
