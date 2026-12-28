//! The DPS forms of the HR records: «Повідомлення про прийняття працівника на роботу», J3001005 of
//! a legal entity and F3001005 of a sole proprietor.

pub mod j3001005;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::xml::registry;

/// Registers the two forms (their values: `regforms.values.get {form: "J3001005"}`).
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(
        crate::model::filed_by_employers(j3001005::j3001005_package()),
        j3001005::fill_j3001005,
    ));
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(
        crate::model::filed_by_employers(j3001005::f3001005_package()),
        j3001005::fill_f3001005,
    ));
}
