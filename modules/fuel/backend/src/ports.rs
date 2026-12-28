//! The port the module provides: the kilometres and the trips of the waybills
//! ([`module_sdk_ledger::ports::MeasuredWorks`]). The payroll pays the drivers by them without
//! depending on this crate.

use module_sdk_ledger::kernel::trace::DocRef;
use module_sdk_ledger::kernel::{Exact, Qty};
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::ports::{MeasuredWork, MeasuredWorks, WorkMeasure, WorkOf};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use crate::documents::waybill::meta::{T, Waybill, WaybillHeader};
use crate::domain::norms::Km;

/// [`MeasuredWorks`] over the posted waybills.
pub struct WaybillWorks;

impl MeasuredWorks for WaybillWorks {
    fn works(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: Ref<Organization>,
        from: Date,
        to: Date,
    ) -> Result<Vec<MeasuredWork>> {
        let f = WaybillHeader::F;
        let mut out = Vec::new();
        for doc in ctx.documents_of_period(&org.id(), Waybill::CODE, from, to)? {
            let driver = doc.header.read_req(f.driver)?;
            // A waybill proves one trip; the payroll warns of the assumed one.
            let (trips, is_trip_assumed) = match doc.header.read(f.trips)? {
                Some(trips) => (Qty::from_int(trips), false),
                None => (Qty::from_int(1), true),
            };
            for (measure, quantity, is_assumed) in [
                (
                    WorkMeasure::Mileage,
                    Exact::new(mileage(&doc)?.value()),
                    false,
                ),
                (WorkMeasure::Trips, trips.into(), is_trip_assumed),
            ] {
                out.push(MeasuredWork {
                    document: DocRef::new(doc.id, &doc.doc_type, &doc.number, doc.date),
                    of: WorkOf::Employee(driver),
                    measure,
                    quantity,
                    is_assumed,
                });
            }
        }
        Ok(out)
    }
}

/// The mileage by the odometer; without it, that of the routes (as in the register of the work).
fn mileage(doc: &Document) -> Result<Km> {
    if let Some(km) = doc.header.read(WaybillHeader::F.mileage)? {
        return Ok(km);
    }
    let routes = doc.table_draft(T.routes).strict()?;
    Ok(routes.iter().filter_map(|r| r.km).sum())
}

/// Provides the port of the module.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn MeasuredWorks>(WaybillWorks);
}
