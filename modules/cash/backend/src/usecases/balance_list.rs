//! `cash.balance.list {org, date?}` — balances of the bank accounts and cash desks of an organization
//! at the end of a day (today by default).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::queries::balances;
use crate::queries::balances::Balance;

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct BalancesInput {
        org: ["required", "uuid"],
        date: "date",
    }
}

pub struct BalanceList;

impl Query for BalanceList {
    const NAME: &'static str = "cash.balance.list";
    /// The balances of the bank accounts and cash desks need the right of the report «Касова
    /// книга», as the method has no object of its own.
    const ACCESS: Access = Access::report_of("cash.book");
    const DESCRIPTION: &'static str = "Залишки на банківських рахунках і в касах організації";
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = BalancesInput;
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Output = Vec<Balance>;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: BalancesInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<Vec<Balance>> {
        let date = input.date.map_or_else(|| ctx.today(), Valid::into_inner);
        balances(ctx, &input.org, date)
    }
}
