//! The port for the kinds of economic activity an organization declared in its «Податковий статус»
//! documents: a payer of the single tax names them in the application and changes them with a new
//! one, so they have a date, while the card of the organization keeps one list without dates.
//!
//! The module of the single tax owns the table of the document and provides the port; the core puts
//! the activities of a date into the card, the forms and the files of that date
//! ([`crate::accounting::tax_profile::activities`]). Without a provider the card applies.

use kernel::{Date, Id};

use crate::accounting::catalogs::ActivityRow;
use crate::error::Result;
use crate::posting::BoundedReads;

/// The kinds of economic activity of an organization by its dated tax status.
#[engine_macros::scoped]
pub trait StatusActivities: Send + Sync {
    /// The activities of the latest status of `org` in force from `on` or earlier that names any:
    /// a status without them (a move to the general system) keeps those of the one before. Exactly
    /// one of them is the main one. Empty if no status names any.
    fn activities_on(&self, ctx: &dyn BoundedReads, org: &Id, on: Date)
    -> Result<Vec<ActivityRow>>;
}
