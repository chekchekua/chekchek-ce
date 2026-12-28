//! Registers of the HR records: the information registers of the employment terms, the staffing
//! table, the regular allowances, the notices to the ТЦК, the disciplinary actions and the reservations, the turnovers of the worked time, the hours by cost object, the vacation days and the
//! planned accruals of the incentive orders. One file per register: its code and its definition.

pub mod hr_allowances;
pub mod hr_disciplinary;
pub mod hr_hours_by_cost_object;
pub mod hr_reservations;
pub mod hr_staff_schedule;
pub mod hr_tck_notices;
pub mod hr_vacation_days;
pub mod hr_worked_time;
pub mod payroll_hr;
pub mod payroll_planned;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::fields::value;
use module_sdk_ledger::info::InfoRecord;
use module_sdk_ledger::meta::{FieldKind, FieldMeta};
use module_sdk_ledger::prelude::{Error, Id, Result, Row, Value};
use module_sdk_ledger::registers::DimDef;
use module_sdk_ledger::typed::{DimValue, FieldValue};

/// The type of a dimension or a value that names a document of any type (a personnel order, a
/// notice): `ref_type` «document». It is the document id, typed separately from the other ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct DocId(pub Id);

/// The fields of an information record. A record whose value is not an object is damaged: an error,
/// not a record without values.
pub(crate) fn record_value(r: &InfoRecord) -> Result<&Row> {
    r.value.as_object().ok_or_else(|| {
        Error::internal(format!(
            "запис регістру «{}» від {} пошкоджено",
            r.register, r.period
        ))
    })
}

/// Any document (`ref_type` of a dimension or a field).
const ANY_DOCUMENT: &str = "document";

impl DimValue for DocId {
    fn dim_def(name: &str, label: &str) -> DimDef {
        DimDef::new(name, label, Some(ANY_DOCUMENT))
    }
    fn dim_text(&self) -> String {
        self.0.to_string()
    }
    fn from_dim(key: &str, text: Option<&str>) -> Result<Option<Self>> {
        match text.filter(|t| !t.is_empty()) {
            None => Ok(None),
            Some(t) => Id::parse(t)
                .map(|id| Some(DocId(id)))
                .map_err(|e| module_sdk_ledger::Error::field(key, e.to_string())),
        }
    }
}

impl FieldValue for DocId {
    const KINDS: &'static [FieldKind] = &[FieldKind::Ref];
    fn field_meta(name: &str, label: &str) -> FieldMeta {
        FieldMeta::reference(name, label, ANY_DOCUMENT)
    }
    fn read_value(key: &str, v: Option<&Value>) -> Result<Option<Self>> {
        Ok(value::get_id(key, v)?.map(DocId))
    }
    fn write_value(&self) -> Value {
        Value::String(self.0.to_string())
    }
}

/// The write of the typed information record `r` of the organization `org` from `period`: the
/// dimensions `d1…` and the value of the record, as the structure writes them.
pub fn info_write<R: module_sdk_ledger::typed::InfoRecordValue>(
    r: &R,
    org: Id,
    period: chrono::NaiveDate,
) -> module_sdk_ledger::InfoWrite {
    module_sdk_ledger::InfoWrite {
        register: R::CODE.to_string(),
        org: Some(org),
        period,
        dims: r.dims().into_iter().flatten().collect(),
        value: r.value(),
    }
}

/// Registers the information registers (described for the report builder).
pub fn register_info(m: &mut ModuleBuilder<'_>) {
    m.register(payroll_hr::def());
    m.register(hr_staff_schedule::def());
    m.register(hr_tck_notices::def());
    m.register(hr_tck_notices::change_def());
    // Written by the disciplinary orders and the reservation (an undeclared register has no owner
    // for `engine.info_written_by_owner`).
    m.register(hr_disciplinary::def());
    m.register(hr_reservations::def());
    // The regular allowances of the orders.
    m.register(hr_allowances::def());
}

/// Registers the accumulation registers.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.register(hr_worked_time::def());
    m.register(hr_hours_by_cost_object::def());
    m.register(hr_vacation_days::def());
    m.register(payroll_planned::def());
}
