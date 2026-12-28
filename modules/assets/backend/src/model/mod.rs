//! The model of the module: its code and menu section, the accounts ([`accounts`]), the account
//! classes and tax groups ([`groups`]), the typed policy section `assets` ([`policy`]), the
//! extension of the core card `fixed_asset` with its typed view ([`catalogs`]), the choice
//! predicate `@assetState` of the asset fields ([`choice`]), the legal norms outside the tax
//! groups ([`norms`]), and the rules a release changed ([`changed_rules`]).

pub mod accounts;
pub mod catalogs;
pub mod changed_rules;
pub mod choice;
pub mod groups;
pub mod norms;
pub mod policy;

pub use catalogs::fixed_asset::{AssetCard, CATALOG};

use module_sdk_ledger::ModuleBuilder;

/// Code of the module (`ModuleInfo.code`, `DocumentTypeMeta.module`, the RPC prefix and the
/// policy section).
pub const MODULE: &str = "assets";
/// Section of the user interface the module places its types in.
pub const SECTION: &str = "assets";

/// Registers the policy section, the extensions of the core card of a fixed asset and the choice
/// predicate.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    // The `assets` section of the accounting policy: the typed options on the policy form
    // (`policy.set` refuses what their reader refuses).
    policy::register(m);
    changed_rules::register(m);
    crate::extensions::register(m);
    choice::register(m);
}
