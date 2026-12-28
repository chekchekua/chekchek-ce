pub mod calendar;
pub mod catalogs {
    pub mod critical_decision;
    pub mod employee;
    pub mod person;
    pub mod position;
    pub mod profession;
    pub mod tck;
    pub mod time_code;
    pub mod work_schedule;

    use module_sdk_ledger::prelude::*;

    /// The rows of a table of a card; a card without the table has none.
    pub(crate) fn table_rows<'a>(card: &'a Row, table: &str) -> impl Iterator<Item = &'a Row> {
        card.get(table)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
    }
}
pub mod choice;
pub mod norms;
pub mod person;
pub mod policy;
pub mod roles;
pub mod work_rate;

use module_sdk_ledger::ModuleBuilder;
use serde_json::{Map, Value};

/// A stored body (the `data` of a card or the value of a record) with its keys written one by one
/// in this order, as the seeding writes it. A `false` and an empty text are kept (a structure's
/// `write` leaves a blank value out of an empty body). The keys are the field identifiers
/// (`Data::F.x.name()`), so a misspelt key does not compile.
pub fn stored(pairs: &[(&str, Value)]) -> Value {
    let mut out = Map::new();
    for (k, v) in pairs {
        out.insert((*k).to_string(), v.clone());
    }
    Value::Object(out)
}

/// Registers the policy section `hr`, the extensions of the core cards `employee`, `position` and
/// `person` (`crate::hr::extensions`), the catalogs of this area, the employment choice predicates
/// and the conditions on the employee fields of other forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    // Registers the descriptions of the HR parameters, by which `norms.versions.set` checks a new
    // value.
    m.norms(norms::keys::DEFS);
    // Their built-in versions: the data file of the area, compiled in.
    m.norm_data(module_sdk_ledger::norm_data!("norms/hr.yaml"));
    policy::register(m);
    crate::hr::extensions::register_cards(m);
    catalogs::tck::register(m);
    catalogs::time_code::register(m);
    catalogs::work_schedule::register(m);
    catalogs::profession::register(m);
    catalogs::critical_decision::register(m);
    choice::register(m);
    crate::hr::extensions::register_choices(m);
}
