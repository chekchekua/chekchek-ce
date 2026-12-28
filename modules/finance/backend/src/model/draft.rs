//! How the documents of the module read a form, a card or a draft before it is saved: a field may be
//! blank or malformed there, and the save reports it by its name.

use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Currencies, FieldSet, TableId};

/// The header as the form holds it: a malformed field is blank.
pub(crate) fn header_of<H: FieldSet>(row: &Row) -> H::Draft {
    // saturate(input): the document is not saved yet, and the generic check of the save reports a
    // malformed field
    H::read_draft(row).value
}

/// [`header_of`] with the currencies of its amounts in a currency.
pub(crate) fn header_in<H: FieldSet>(row: &Row, currencies: &Currencies<'_>) -> H::Draft {
    // saturate(input): as `header_of`
    H::read_draft_in(row, currencies).value
}

/// The rows of a table as the form holds them, as [`header_of`].
pub(crate) fn rows_of<R: FieldSet>(doc: &Document, table: TableId<R, impl Sized>) -> Vec<R::Draft> {
    // saturate(input): as `header_of`, for the cells
    doc.table_draft(table).value
}

/// The moment a document reads the state of the books at: before itself. A document not saved yet has
/// no place in its day and comes last there, as the save will put it: the form shows what the
/// movements of the same day left, and the saved document shows the same.
pub(crate) fn before(doc: &Document) -> MomentBound {
    if doc.seq == 0 {
        MomentBound::end_of_day(doc.date)
    } else {
        MomentBound::Before(doc.moment())
    }
}

/// An amount of a draft: a blank one is zero, as the form shows it and the recalculation takes it.
pub(crate) fn or_zero(amount: Option<Amount>) -> Amount {
    match amount {
        Some(amount) => amount,
        None => Amount::ZERO,
    }
}

/// The number of an amount in a currency, as [`or_zero`].
pub(crate) fn number_or_zero(amount: Option<CurAmount>) -> Amount {
    or_zero(amount.map(CurAmount::amount))
}
