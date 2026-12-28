//! What the financial statements add to the closing of the core (`module_sdk_ledger::closing`):
//! the control relations of the statements checked by the closing of a year
//! ([`statement_checks`], a contribution to `YearCloseChecks`, НП(С)БО 1).

pub mod statement_checks;

use chrono::NaiveDate;

use module_sdk_ledger::closing::{YearCloseCheck, YearCloseChecks};
use module_sdk_ledger::prelude::*;

/// The year-end check of the financial statements.
struct StatementChecks;

impl YearCloseCheck for StatementChecks {
    fn check(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<Diagnostic>> {
        statement_checks::statement_checks(ctx, org, from, to)
    }
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<YearCloseChecks>(StatementChecks);
}
