//! The module's concepts: the policy section `closing`, its own tables and its norms of the
//! legislation ([`norms`]).

/// Code of the module (`module` of its objects in the metadata and in `rpc.discover`).
pub const MODULE: &str = "closing";

pub mod changed_rules;
pub mod norms;
pub mod policy;
pub mod roles;
pub mod schema;
pub mod visibility;

use module_sdk_ledger::ModuleBuilder;

/// Registers the policy section and the module's own tables.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    policy::register(m);
    changed_rules::register(m);
    m.migrations(schema::MIGRATIONS);
    m.tables(schema::TABLES);
    m.dated_tables(schema::DATED);
}
