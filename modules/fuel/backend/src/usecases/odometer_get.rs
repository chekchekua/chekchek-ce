//! `fuel.odometer.get {org, vehicle, date, excludeDoc?}` — the odometer reading on return of the
//! last posted waybill of a vehicle up to a day, or the reading at the start of accounting.

use crate::documents::waybill::Waybill;
use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::queries::last_odometer::{self, LastOdometerResult};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct LastOdometerInput {
        org: ["required", "uuid"],
        vehicle: ["required", "uuid"],
        date: ["required", "date"],
        excludeDoc: "uuid",
    }
}

pub struct OdometerGet;

impl Query for OdometerGet {
    const NAME: &'static str = "fuel.odometer.get";
    /// A value for the «Подорожній лист» form: needs `READ` on the type.
    const ACCESS: Access = Access::doc::<Waybill>(DocAction::Read);
    const DESCRIPTION: &'static str = "Показник одометра при поверненні в останньому проведеному подорожньому листі ТЗ (або на початок обліку)";
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("vehicle", "Транспортний засіб"),
        ("excludeDoc", "Документ, який не враховувати"),
    ];
    /// No such vehicle in the organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = LastOdometerInput;
    type Output = LastOdometerResult;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: LastOdometerInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<LastOdometerResult> {
        last_odometer::last_odometer(
            ctx,
            &input.org,
            Ref::new(*input.vehicle),
            *input.date,
            input
                .exclude_doc
                .map(|d| module_sdk_ledger::typed::AnyDocRef(Valid::into_inner(d))),
        )
    }
}
