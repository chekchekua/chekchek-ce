//! Periodic information records, the exchange rates, the accounting policy of the core

// surface: A stored information record
pub use engine::info::InfoRecord;
// surface: Which records `WriteCtx::delete_info_records` removes by their writer
pub use engine::info::InfoSource;
// surface: Register of accounting policies per organization
pub use engine::info::ACCOUNTING_POLICY;
// surface: Register of exchange rates: `d1` = currency code, value `{"rate": "41.2500"}`
pub use engine::info::EXCHANGE_RATES;
// surface: National currency code
pub use engine::info::UAH;
