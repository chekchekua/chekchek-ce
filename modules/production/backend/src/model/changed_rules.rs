//! The rules of the cost accounting that a release changed and that a database of an earlier release
//! takes up from the first month neither closed nor filed ([`module_sdk_ledger::rule_start`]).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, changed};

/// The base «Основна заробітна плата» of the overhead takes the basic wage only (Інструкція зі
/// статистики заробітної плати № 5 п. 2.1). Formerly it took the whole article of the wages, with the
/// bonuses, the vacation pay and the compensation of an unused vacation.
pub const BASIC_WAGE_BASE: ChangedRule = ChangedRule {
    code: "production.basic_wage_base",
    change: "база «Основна заробітна плата» для загальновиробничих витрат не включає премій, відпускних і компенсацій",
    given_in: &[GivenIn::Result],
};

/// The costs of an object of the mode «Капіталізується» are a part of an asset (НП(С)БО 8 п. 7): the
/// levels leave them on 23 for the capitalization. Formerly they were divided between the products.
/// It starts together with the capitalization of `closing`, which waits for the same day.
pub const DEVELOPMENT_APART: ChangedRule = ChangedRule {
    code: "production.development_apart",
    change: "витрати на розробку, що капіталізується, не входять у собівартість продукції",
    given_in: &[GivenIn::Result],
};

/// Registers the seeders that record the start of the rules in a database of an earlier release.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    changed(m, &BASIC_WAGE_BASE);
    changed(m, &DEVELOPMENT_APART);
}
