//! What the module adds to objects it does not own, one file per target.
//!
//! * [`dividend_payment`]: the advance payment of the profit tax on a payment of dividends (bank,
//!   cash desk) (ПКУ пп. 57.1-1.2): the object of the year, whether its tax is paid, the advance
//!   and the warning;
//! * [`tax_payment`]: the kind of the profit tax payment «Авансовий внесок при виплаті дивідендів»
//!   on a bank payment of a tax.

pub mod dividend_payment;
pub mod tax_payment;

use module_sdk_ledger::ModuleBuilder;

/// Registers the extensions.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.extend::<dividend_payment::DividendAdvanceOnPayment<module_sdk_ledger::ports::DividendPaymentBank>>()
        .extend::<dividend_payment::DividendAdvanceOnPayment<module_sdk_ledger::ports::DividendPaymentCash>>()
        .extend::<tax_payment::ProfitTaxPaymentKind>();
}
