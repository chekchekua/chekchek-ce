//! `vat.advanceGoods.list {org, period}`: the payments of a month for a part of an invoice for
//! payment that have no tax invoice yet, with the rows of the invoice and the part of the payment
//! for each. «Сформувати ПН» lets the accountant name the rows (`advanceRows` of
//! `vat.taxInvoice.generate`).

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::invoices::documents::generator::advance_goods::{AdvanceGoods, pending};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct AdvanceGoodsInput {
        org: ["required", "uuid"],
        period: ["required", "period"],
    }
}

pub struct AdvanceGoodsList;

impl Query for AdvanceGoodsList {
    const NAME: &'static str = "vat.advanceGoods.list";
    /// What the processor «Сформувати ПН за період» would work on: `VIEW`.
    const ACCESS: Access = Access::processor("vat.generate", ProcAction::View);
    const DESCRIPTION: &'static str =
        "Часткові передоплати місяця за рахунками: позиції рахунка для податкової накладної";
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    /// It walks the first events of the organization.
    type Speed = SlowOnLargeData;
    type Input = AdvanceGoodsInput;
    type Output = Vec<AdvanceGoods>;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: AdvanceGoodsInput, ctx: &ReadCtx<'_>) -> Result<Vec<AdvanceGoods>> {
        super::require_org(ctx, &input.org)?;
        pending(ctx, &input.org, *input.period)
    }
}
