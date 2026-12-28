//! `template.balance.get {org, date?, counterparty?}`: an organization's values on safekeeping at
//! the end of a day, by owner and item. A thin use case: it checks the input and the organization,
//! then calls the read model in `queries` that the report also uses.

use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref};
use module_sdk_ledger::usecase::{Access, ErrorCode};

use crate::queries::{Balance, balances};
use crate::reports::TEMPLATE_STATEMENT;

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct BalanceGetInput {
        org: ["required", "uuid"],
        date: ["date"],
        counterparty: ["uuid"],
    }
}

/// The method.
pub struct BalanceGet;

impl Query for BalanceGet {
    const NAME: &'static str = "template.balance.get";
    const DESCRIPTION: &'static str = "Цінності на відповідальному зберіганні на кінець дня: кількість і вартість за поклажодавцями й цінностями (субрахунок 023)";
    /// The method returns what the statement shows (the same read model, `queries::balances`), so
    /// it requires the report's right, a closed one (`crate::model::access`), named by the report's
    /// code.
    const ACCESS: Access = Access::report_of(TEMPLATE_STATEMENT);
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("org", "Організація"),
        ("date", "Дата"),
        ("counterparty", "Поклажодавець"),
    ];
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = BalanceGetInput;
    type Output = Balance;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: BalanceGetInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<Balance> {
        let org = ctx.catalog_item_of(Organization::CODE, &input.org)?.id;
        let date = input
            .date
            .map(Valid::into_inner)
            .unwrap_or_else(|| ctx.today());
        balances(
            ctx,
            &org,
            date,
            input.counterparty.map(|c| Ref::new(c.into_inner())),
        )
    }
}
