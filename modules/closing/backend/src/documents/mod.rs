//! Documents of the closing module that feed the closing steps:
//! * [`DoubtfulDebtAssessment`] (`closing.doubtful_debt_assessment`), «Оцінка сумнівної
//!   дебіторської заборгованості»: the absolute sum of the doubtful debt by debtor, for the reserve
//!   of step `closing.doubtful_debts_reserve` (П(С)БО 10 п. 8);
//! * [`ProvisionReview`] (`closing.provision_review`), «Перегляд забезпечень»: what the provisions of
//!   the future expenses must be on a balance date, for the step `closing.provisions` (НП(С)БО 11
//!   п. 17);
//! * [`LoanSchedule`] (`closing.loan_schedule`), «Графік погашення довгострокової заборгованості»:
//!   the repayment schedule of a long-term loan for the reclassification of its current part to 611
//!   by step `closing.liabilities_reclassification` (Інструкція 291, субрахунок 611);
//! * [`CapitalWithdrawal`] (`closing.capital_withdrawal`), «Операція з виведення капіталу (Дія
//!   Сіті)»: the tax on withdrawn capital of a Дія Сіті resident on the special conditions (see
//!   [`crate::queries::capital_tax`]);
//! * [`CapitalWithdrawalReturn`] (`closing.capital_withdrawal_return`), «Повернення за операцією з
//!   виведення капіталу (Дія Сіті)»: the decrease of that tax when the funds (property) of the
//!   operation come back (пп. 137.10.5 ПКУ; rows 41–45 of the appendix ДІЯ);
//! * [`ServiceWipCount`] (`closing.service_wip_count`), «Інвентаризація незавершених послуг»: the
//!   work in progress of services by object of costs that the step `closing.services_cost` keeps on
//!   23 (НП(С)БО 9 п. 6);
//! * [`CashCount`] (`closing.cash_count`), [`BankCount`] (`closing.bank_count`) and
//!   [`SettlementCount`] (`closing.settlement_count`): the acts of the counts of the cash desks, of
//!   the money in the banks and of the settlements, and [`CountProtocol`]
//!   (`closing.count_protocol`), the protocol of the commission (Положення № 879);
//! * the write-off of bad debts ([`bad_debt_writeoff`]): Дт 38 / Дт 944 Кт 34–37.
//!
//! The first three post no entries: the closing steps read the posted documents. The withdrawal posts
//! the tax on the date of the operation, and the return its storno on the date of the return. The count
//! of the work in progress posts none either: the step reads it through the port
//! `module_sdk_ledger::ports::WipCount`. The acts of the counts and the protocol post none: the
//! documents entered by them do.

pub mod bad_debt_writeoff;
pub mod bank_count;
pub mod capital_withdrawal;
pub mod capital_withdrawal_return;
pub mod cash_count;
pub mod common;
pub(crate) mod count_common;
pub mod count_protocol;
pub mod doubtful_debt_assessment;
pub mod loan_schedule;
pub mod provision_review;
pub mod service_wip_count;
pub mod settlement_count;

pub use bad_debt_writeoff::{BAD_DEBT_WRITEOFF, BadDebtWriteoff};
pub use bank_count::{BANK_COUNT, BankCount};
pub use capital_withdrawal::CapitalWithdrawal;
pub use capital_withdrawal_return::CapitalWithdrawalReturn;
pub use cash_count::{CASH_COUNT, CashCount};
pub use count_protocol::{COUNT_PROTOCOL, CountProtocol};
pub use doubtful_debt_assessment::{
    DEBTS, DOUBTFUL_ASSESSMENT, DoubtfulDebtAssessment, assessed_amounts, latest_assessment,
};
pub use loan_schedule::{LOAN_SCHEDULE, LoanSchedule, ScheduleItem, current_schedules};
pub use provision_review::{PROVISION_REVIEW, ProvisionReview};
pub use service_wip_count::{SERVICE_WIP_COUNT, ServiceWipCount};
pub use settlement_count::{SETTLEMENT_COUNT, SettlementCount};

use module_sdk_ledger::ModuleBuilder;

/// Registers the documents in their order, each with its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    doubtful_debt_assessment::register(m);
    bad_debt_writeoff::register(m);
    provision_review::register(m);
    loan_schedule::register(m);
    capital_withdrawal::register(m);
    capital_withdrawal_return::register(m);
    service_wip_count::register(m);
    cash_count::register(m);
    bank_count::register(m);
    settlement_count::register(m);
    count_protocol::register(m);
}
