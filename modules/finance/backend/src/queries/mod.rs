//! Reads of the module shared by several places:
//!
//! * [`balances`]: a part of `finance.debt`, the interest of a period in `finance.accrual`, the net
//!   ledger balance of a contract account;
//! * [`timeline`]: a contract's principal day by day, the schedule in force, the interest periods
//!   and the overdue principal;
//! * [`interest_periods`]: the interest periods over days, that is what a period accrues by a given
//!   day and over a range of days, with one function for the closing and «Довідка-розрахунок
//!   відсотків»;
//! * [`accrual`]: the interest each period still lacks and the entries that post it;
//! * [`opening_day`]: the day of the opening balances of a contract, from which the closing accrues;
//! * [`interest_tax`]: the ПДФО and the military levy withheld from the interest of a loan received
//!   from an individual and the 4ДФ rows of the lenders;
//! * [`loan_principal`]: the 4ДФ rows of the loans returned and lent to individuals;
//! * [`lease_settlement`]: the debt and the advance of a currency operating lease on the contract
//!   account, and the payments that made up the advance;
//! * [`lease_expense`]: the history of the cost address of an operating lease taken;
//! * [`fee`]: the loan origination fee in the amortised cost of the liability;
//! * [`dividends`]: the dividend rates, the exemption of пп. 170.5.5 ПКУ, the payments of accrued
//!   dividends and the 4ДФ rows of individual participants;
//! * the read models of the RPC methods, reports and print forms: [`schedule`]
//!   (`finance.schedule.calculate`), [`contract_state`] (`finance.contractState.get`),
//!   [`lease_measure`] (`finance.lease.calculate`), [`interest_calc`]
//!   (`finance.interest.calculate`).

pub mod accrual;
pub mod balances;
pub mod capital;
pub mod contract_state;
pub mod dividends;
pub mod fee;
pub mod interest_calc;
pub mod interest_periods;
pub mod interest_tax;
pub mod lease_expense;
pub mod lease_measure;
pub mod lease_settlement;
pub mod lease_vat;
pub mod lessor_books;
pub mod lessor_month;
pub mod loan_principal;
pub mod opening_day;
pub mod schedule;
pub mod timeline;
