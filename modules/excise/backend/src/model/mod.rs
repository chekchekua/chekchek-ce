//! The module's model: its code, the catalog of the kinds of product ([`catalogs`]), the licences
//! of the trade ([`licences`]) and the norms of the report ([`norms`]).

pub mod catalogs;
pub mod licences;
pub mod norms;

use module_sdk_ledger::ModuleBuilder;

/// The module code: the prefix of its methods, objects and notices.
pub const MODULE: &str = "excise";

/// Registers the catalog and the norms.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    catalogs::register(m);
    norms::register(m);
}
