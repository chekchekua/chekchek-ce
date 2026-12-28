//! The bounds of the data: the dates a query takes when it covers everything the books hold.

use chrono::NaiveDate;

/// The first day of the books: 1 January of the earliest year the program accepts.
pub const DATA_START: NaiveDate =
    module_sdk_ledger::kernel::date!(module_sdk_ledger::kernel::MIN_YEAR, 1, 1);

/// The last day of the books: 31 December of the last year the program accepts.
pub const DATA_END: NaiveDate =
    module_sdk_ledger::kernel::date!(module_sdk_ledger::kernel::MAX_YEAR, 12, 31);
