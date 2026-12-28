//! The coefficient of labour participation of a worker of a brigade («КТУ»): how much of the common
//! earnings the brigade gives him against the others with the same hours. A value object: it is not
//! a rate of employment, a percent or hours. JSON: a decimal as a string without trailing zeros.

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::meta::{FieldKind, FieldMeta};
use module_sdk_ledger::prelude::{Result, Value};
use module_sdk_ledger::typed::FieldValue;
use rust_decimal_macros::dec;

/// «КТУ»: 1 is the ordinary participation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Participation(Exact);

impl Participation {
    /// The ordinary participation, the default of a worker.
    pub fn ordinary() -> Self {
        Participation(Exact::new(dec!(1)))
    }

    /// The coefficient as a factor of a weight.
    pub fn exact(self) -> Exact {
        self.0
    }

    /// A coefficient the earnings can be divided by: above zero.
    pub fn is_positive(self) -> bool {
        self.0 > Exact::ZERO
    }
}

impl FieldValue for Participation {
    const KINDS: &'static [FieldKind] = Exact::KINDS;

    fn field_meta(name: &str, label: &str) -> FieldMeta {
        Exact::field_meta(name, label)
    }

    fn read_value(key: &str, v: Option<&Value>) -> Result<Option<Self>> {
        Ok(Exact::read_value(key, v)?.map(Participation))
    }

    fn write_value(&self) -> Value {
        Value::String(self.0.decimal().normalize().to_string())
    }
}
