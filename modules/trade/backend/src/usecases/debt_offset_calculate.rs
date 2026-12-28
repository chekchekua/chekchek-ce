//! `trade.debtOffset.calculate {org, counterparty, date?}` — mutual debts with a counterparty in
//! the currencies of their contracts and the largest possible offset.

use crate::documents::debt_offset::DebtOffset;
use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::queries::debt_offset_suggest::{SuggestResult, debt_offset_suggest};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct DebtOffsetSuggestInput {
        org: ["required", "uuid"],
        counterparty: ["required", "uuid"],
        date: "date",
    }
}

pub struct DebtOffsetCalculate;

impl Query for DebtOffsetCalculate {
    const NAME: &'static str = "trade.debtOffset.calculate";
    /// The calculation of the form «Взаємозалік заборгованостей»: `READ` of the type (the baseline
    /// of the access plan).
    const ACCESS: Access = Access::doc::<DebtOffset>(DocAction::Read);
    const DESCRIPTION: &'static str =
        "Взаємні борги з контрагентом і найбільша можлива сума заліку";
    /// An unknown counterparty or contract.
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = DebtOffsetSuggestInput;
    type Output = SuggestResult;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: DebtOffsetSuggestInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<SuggestResult> {
        debt_offset_suggest(
            ctx,
            *input.org,
            Ref::new(*input.counterparty),
            input.date.map(Valid::into_inner),
        )
    }
}
