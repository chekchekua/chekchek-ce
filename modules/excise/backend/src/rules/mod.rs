//! The module's notices ([`notices`]).

pub mod notices;

use module_sdk_ledger::ModuleBuilder;

/// Registers the notices.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.notices::<notices::ExciseNotice>();
}
