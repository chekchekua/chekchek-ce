//! `assets.taxBase.list {org, date}` — carrying amount and tax base of every asset on the balance
//! sheet at the end of a day: the temporary differences of П(С)БО 17 for the deferred tax
//! (closing step `closing.deferred_tax`).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::queries::tax_bases::{TaxBases, tax_bases};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct TaxBasesInput {
        org: ["required", "uuid"],
        date: ["required", "date"],
    }
}

pub struct TaxBaseList;

impl Query for TaxBaseList {
    const NAME: &'static str = "assets.taxBase.list";
    /// The data of the report «Відомість необоротних активів» in the form of the API; the method
    /// has no object of its own.
    const ACCESS: Access = Access::report_of("assets.list");
    const DESCRIPTION: &'static str = "Балансова вартість і податкова база необоротних активів на дату (тимчасові різниці НП(С)БО 17)";
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = TaxBasesInput;
    type Output = TaxBases;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: TaxBasesInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<TaxBases> {
        tax_bases(ctx, &input.org, *input.date)
    }
}
