//! What the analysis of a statement reads from the books: the recognition of the lines, the
//! lines entered by hand before, the checks against the ledger.

pub mod analysis;
mod contracts;
pub(super) mod entered;
mod loans;
pub mod matcher;
mod purpose;
mod repeated;
