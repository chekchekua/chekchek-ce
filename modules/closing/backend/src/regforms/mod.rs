//! DPS forms of the module, one file per form.

mod cells;
pub mod j0100130;
mod j0100130_correction;
pub mod j0100130_dia;
mod j0100130_periods;
pub mod j0110630;
pub mod j0111630;
pub mod j0114830;
mod open;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::xml::FormArea;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    // The tab «Податок на прибуток», shared with the financial statements filed with the return.
    m.contribute::<module_sdk_ledger::xml::FormAreas>(FormArea::new(
        module_sdk_ledger::closing::FORMS_AREA,
        module_sdk_ledger::closing::FORMS_AREA_LABEL,
    ));
    j0100130::register(m);
}
