//! The model of the module: its code, the operations of the money documents with their
//! directions and cash-flow items ([`ops`]), the changed rules ([`changed_rules`]) and the typed policy section `cash` ([`policy`]).

pub mod changed_rules;
pub mod ops;
pub mod policy;
pub mod settings;

use module_sdk_ledger::ModuleBuilder;

/// Code of the module (`ModuleInfo.code`, `DocumentTypeMeta.module`, the policy section).
pub const MODULE: &str = "cash";

/// Registers the section `cash` of the accounting policy.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    policy::register(m);
    settings::register(m);
    changed_rules::register(m);
}
