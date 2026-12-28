//! The ports the module provides: the payments under financial contracts and the current part of
//! long-term liabilities (`module_sdk_ledger::ports::DebtSettlement`), so that the money documents
//! of the cash module and the closing post them without depending on this crate; the dividends of
//! the participants and the interest and the principal of the loans (`PersonIncome`, `DividendPayments`, [`person_income`]) for the 4ДФ of the
//! payroll and the tax on withdrawn capital of the closing; the objects of the finance leases
//! ([`leased_assets`]) for the depreciation of an entrepreneur; the returnable financial aid given
//! ([`aid_payments`]) for the reminders of the tax on withdrawn capital.

pub mod aid_payments;
pub mod debt_settlement;
pub mod leased_assets;
pub mod person_income;

use module_sdk_ledger::prelude::*;

pub use aid_payments::FinancialAid;
pub use debt_settlement::FinanceService;
pub use leased_assets::LeasedObjects;
pub use person_income::{DividendsService, LenderInterest, LoanPrincipal, ParticipantsCapital};

/// Provides the module's ports. Bank documents that post through them move the debt and interest
/// registers through extensions of those document types ([`crate::extensions::debt_on_bank`]).
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::ports::DebtSettlement>(FinanceService);
    m.contribute::<dyn module_sdk_ledger::ports::PersonIncome>(DividendsService);
    m.contribute::<dyn module_sdk_ledger::ports::PersonIncome>(LenderInterest);
    m.contribute::<dyn module_sdk_ledger::ports::PersonIncome>(LoanPrincipal);
    m.contribute::<dyn module_sdk_ledger::ports::PersonIncome>(ParticipantsCapital);
    m.contribute::<dyn module_sdk_ledger::ports::DividendPayments>(DividendsService);
    m.contribute::<dyn module_sdk_ledger::ports::AidPayments>(FinancialAid);
    m.contribute::<dyn module_sdk_ledger::ports::LeasedAssets>(LeasedObjects);
}
