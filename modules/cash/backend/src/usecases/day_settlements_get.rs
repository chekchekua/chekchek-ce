//! `cash.daySettlements.get {org, date, counterparty?}`: a day's cash settlements per counterparty
//! and direction, with the limit of п. 6 розд. II Положення НБУ № 148 (10 000 грн with businesses,
//! 50 000 грн with individuals) and the amount still available. It lets the client warn before a
//! cash order is saved.

use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::queries::limits::{DayTotal, day_totals};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct DaySettlementsInput {
        org: ["required", "uuid"],
        date: ["required", "date"],
        counterparty: "uuid",
    }
}

pub struct DaySettlementsGet;

impl Query for DaySettlementsGet {
    const NAME: &'static str = "cash.daySettlements.get";
    /// The data of the report «Розрахунки готівкою з контрагентами (гранична сума)».
    const ACCESS: Access = Access::report_of("cash.settlements_limit");
    const DESCRIPTION: &'static str = "Розрахунки готівкою за день з контрагентами і гранична сума (п. 6 розд. II Положення НБУ № 148)";
    const LABELS: &'static [(&'static str, &'static str)] = &[("counterparty", "Контрагент")];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = DaySettlementsInput;
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Output = Vec<DayTotal>;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: DaySettlementsInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<Vec<DayTotal>> {
        ctx.catalog_item_of(Organization::CODE, &input.org)?;
        day_totals(
            ctx,
            &input.org,
            *input.date,
            input.counterparty.map(|c| Ref::new(Valid::into_inner(c))),
        )
    }
}
