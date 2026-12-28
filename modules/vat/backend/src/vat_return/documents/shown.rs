//! What the prints of the documents show of a field that a draft leaves blank.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;

/// A blank field prints blank.
pub(super) fn text(value: Option<impl ToString>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

/// A blank amount prints as zero.
pub(super) fn amount(value: Option<Amount>) -> String {
    // saturate: the form shows a blank amount as zero, and the print shows what the form does
    format::amount(value.unwrap_or(Amount::ZERO))
}
