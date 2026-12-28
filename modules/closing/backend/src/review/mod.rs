//! The closing module's part in «Перевірка обліку» and on the workplace of «Закриття»: signals on
//! the closing state of the months ([`signals`]) and on the work in progress of services that has
//! no movement ([`service_wip`]), and on the counts before the annual statements ([`annual_count`]).

pub mod annual_count;
pub mod service_wip;
pub mod signals;

/// Registers the signals of the module.
pub(crate) fn register(m: &mut module_sdk_ledger::ModuleBuilder<'_>) {
    signals::register(m);
    service_wip::register(m);
    annual_count::register(m);
}
