//! Algorithm R (the presented values of a form in units of its step, rounded top-down by the
//! largest remainder method) is in `module_sdk_ledger::kernel::thousands`: the shared rule of a
//! presented value for every form, and the only maker of a computed
//! [`module_sdk_ledger::kernel::Thousands`]. The statements call it through this path.

pub use module_sdk_ledger::kernel::thousands::{Moved, Residual, RoundSpec, Rounded, round};
