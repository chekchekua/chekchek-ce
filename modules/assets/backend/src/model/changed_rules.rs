//! The rules of the assets that a release changed and that a database of an earlier release takes up
//! from the first month neither closed nor filed ([`module_sdk_ledger::rule_start`]).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, changed};

/// The depreciation from a revalued or impaired amount starts in the month after the change
/// (НП(С)БО 7 п. 16, 29; [`crate::queries::value_changes`]). Formerly a revaluation acted from its
/// own month and an impairment loss started no plan.
pub const CHANGED_VALUE_FROM_NEXT_MONTH: ChangedRule = ChangedRule {
    code: "assets.changed_value_from_next_month",
    change: "амортизація після переоцінки чи зменшення корисності рахується від нової вартості з наступного місяця",
    given_in: &[GivenIn::Result],
};

/// Registers the rule with the seeder that records its start in a database of an earlier release.
pub fn register(m: &mut ModuleBuilder<'_>) {
    changed(m, &CHANGED_VALUE_FROM_NEXT_MONTH);
}
