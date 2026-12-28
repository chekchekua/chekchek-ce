//! `vat.erpnStatusTotals.get {org, period}`: a month's totals of the register of tax invoices and
//! adjustments (`vat.erpnStatus.list` with the same input): the amount with VAT and the VAT, with
//! the sign of an adjustment, and the penalties for late registration.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::invoices::registers::erpn::status_lines::{
    PeriodTotals, issued_documents, period_totals,
};

use super::ErpnStatusInput;

pub struct ErpnStatusTotalsGet;

impl Query for ErpnStatusTotalsGet {
    const NAME: &'static str = "vat.erpnStatusTotals.get";
    /// A method of the processor «Реєстр ПН і ЄРПН»: `VIEW`, like its list.
    const ACCESS: Access = Access::processor("vat.registry", ProcAction::View);
    const DESCRIPTION: &'static str = "Підсумки реєстру ПН / РК за період: сума з ПДВ і ПДВ (РК на зменшення — з мінусом), штрафи за несвоєчасну реєстрацію";
    const STABILITY: module_sdk_ledger::usecase::Stability =
        module_sdk_ledger::usecase::Stability::Beta;
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = ErpnStatusInput;
    type Output = PeriodTotals;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: ErpnStatusInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<PeriodTotals> {
        super::require_org(ctx, &input.org)?;
        let docs = issued_documents(
            ctx,
            &input.org,
            input.period.first_day(),
            input.period.last_day(),
        )?;
        period_totals(ctx, &docs, ctx.today())
    }
}
