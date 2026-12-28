//! The module's catalog: the kinds of product of the report № 1-ОП.

pub mod product_kind;

pub use product_kind::{ProductKind, ProductKindData};

use module_sdk_ledger::ModuleBuilder;

/// Registers the catalog.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.catalog(ProductKind).typed::<ProductKind>();
}
