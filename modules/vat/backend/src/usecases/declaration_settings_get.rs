//! `vat.declarationSettings.get {org, period}`: the settings of a month's VAT return, namely the
//! amount of п. 200¹.3 ПКУ, the tax debt (line 20.1), the budget refund (lines 20.2.1, 20.2.2).

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::vat_return::registers::settings::{self, ReturnSettings};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct ReturnSettingsGetInput {
        org: ["required", "uuid"],
        period: ["required", "period"],
    }
}

pub struct DeclarationSettingsGet;

impl Query for DeclarationSettingsGet {
    const NAME: &'static str = "vat.declarationSettings.get";
    /// The settings on the screen of the processor «Декларація з ПДВ»: `VIEW`.
    const ACCESS: Access = Access::processor("vat.declaration.get", ProcAction::View);
    const DESCRIPTION: &'static str =
        "Налаштування декларації з ПДВ за місяць (податковий борг, бюджетне відшкодування)";
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::Fast;
    type Input = ReturnSettingsGetInput;
    type Output = ReturnSettings;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: ReturnSettingsGetInput,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
    ) -> Result<ReturnSettings> {
        super::require_org(ctx, &input.org)?;
        settings::load(ctx, &input.org, *input.period)
    }
}
