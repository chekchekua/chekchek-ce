//! `production.divisionSettings.get {org, date?}` returns the production settings of the divisions
//! of production of an organization in force on a date (default: today): closing level, WIP method,
//! allocation bases, normal capacity. A division of another kind (an administration, a sales
//! office) is there only when a document has given it such settings.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::usecase::Access;

use super::DIVISION_SETTINGS;
use crate::model::divisions::{DivisionSettings, all_settings};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct DivisionSettingsInput {
        org: ["required", "uuid"],
        date: "date",
    }
}

pub struct DivisionSettingsGet;

impl Query for DivisionSettingsGet {
    const NAME: &'static str = DIVISION_SETTINGS;
    /// A method of the «Налаштування виробничих підрозділів» processor.
    const ACCESS: Access = Access::processor("production.divisionSettings.get", ProcAction::View);
    const DESCRIPTION: &'static str = "Налаштування виробничих підрозділів на дату";
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = DivisionSettingsInput;
    type Output = Vec<DivisionSettings>;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: DivisionSettingsInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<Vec<DivisionSettings>> {
        ctx.catalog_item_of(Organization::CODE, &input.org)?;
        let date = input
            .date
            .map(Valid::into_inner)
            .unwrap_or_else(|| ctx.today());
        all_settings(ctx, &input.org, date)
    }
}
