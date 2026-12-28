//! The ports of the core this module provides. (The opening data of a year is provided next to its
//! document, `documents::fop_opening`.)

use module_sdk_ledger::ModuleBuilder;

mod own_tax_debt;
mod status_activities;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::ports::OwnTaxDebt>(own_tax_debt::EsvSelfDebt);
    m.contribute::<dyn module_sdk_ledger::ports::StatusActivities>(
        status_activities::ActivitiesOfStatus,
    );
}
