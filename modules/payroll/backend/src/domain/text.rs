//! The Ukrainian notation of dates and amounts in the messages, the warnings and the reports of
//! both areas.

/// `12345.6` → `12 345,60` with no-break spaces (the core's
/// `module_sdk_ledger::format::amount_nbsp`).
pub use module_sdk_ledger::format::amount_nbsp as fmt_amount;

use chrono::NaiveDate;

/// A date as `08.11.2026`.
pub(crate) fn fmt_date(d: NaiveDate) -> String {
    module_sdk_ledger::kernel::format_date_ua(d)
}

/// The text that a form, a report or a message shows for a value that was not entered: blank. It
/// takes a value already read, so a damaged one has been reported by its read before.
pub(crate) trait OrBlank {
    fn or_blank(self) -> String;
}

impl OrBlank for Option<String> {
    fn or_blank(self) -> String {
        // saturate: a value that was not entered shows as blank, which is what the trait is for
        self.unwrap_or_default()
    }
}

impl OrBlank for Option<&str> {
    fn or_blank(self) -> String {
        self.map_or_else(String::new, str::to_string)
    }
}

impl OrBlank for Option<NaiveDate> {
    fn or_blank(self) -> String {
        self.map(fmt_date).or_blank()
    }
}

/// Formats an unrounded intermediate amount, such as the daily (average monthly) earnings that a
/// payment is computed from, with enough digits that multiplying it by the days gives the rounded
/// payment: six decimals, cut off and followed by «…» (`657,534246…`). A whole number of kopecks
/// (up to the noise of the division) is formatted as by [`fmt_amount`] (`23 000,00`). This is the
/// core's shared rule ([`kernel::format_amount_exact_ua`]), the same one the calculation in one
/// line uses (`module_sdk_ledger::explain::text`), with no-break spaces.
pub use module_sdk_ledger::format::amount_exact_nbsp as fmt_exact;

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn exact_amounts_show_six_decimals_with_no_break_spaces() {
        assert_eq!(fmt_exact(dec!(240000) / dec!(365)), "657,534246…");
        assert_eq!(fmt_exact(dec!(44000) / dec!(43)), "1\u{a0}023,255813…");
        assert_eq!(
            fmt_exact(dec!(46000) / dec!(43) * dec!(43) / dec!(2)),
            "23\u{a0}000,00"
        );
    }
}
