//! The opening balances, the same for the wizard and the migration

// surface: The VAT inside a debt on the opening date when the accountant gave none
pub use engine::opening::debt_vat_default;
// surface: A debt of a counterparty on the opening date (a row of `opening_balance.settlements`
// with a positive amount)
pub use engine::opening::OpeningDebt;
