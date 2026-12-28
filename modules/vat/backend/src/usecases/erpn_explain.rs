//! `vat.erpn.explain {id, text, date?}`: the explanation of a suspended document; the commission
//! registers it, and timeliness is judged by the original submission. It is a registration, like
//! `vat.erpn.submit`: the state and the registration number are stored and the entries booked. It
//! is declared as one, because the seal of the call rejects rows kept by a method declared without
//! changes (`x-effect: NONE`).

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::DryRun;
use module_sdk_ledger::usecase::ErrorCode;

use crate::invoices::registers::erpn::simulator::{self, Registration};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct ErpnExplainInput {
        id: ["required", "uuid"],
        text: ["required", "string"],
        date: "date",
    }
}

pub struct ErpnExplain;

impl Command for ErpnExplain {
    const NAME: &'static str = "vat.erpn.explain";
    /// The registration after an explanation is an action of the register «Реєстр ПН і ЄРПН», as
    /// `vat.erpn.submit`: `RUN`.
    const ACCESS: Access = Access::processor("vat.registry", ProcAction::Run);
    const DESCRIPTION: &'static str = "Пояснення до зупиненої ПН / РК";
    const STABILITY: module_sdk_ledger::usecase::Stability =
        module_sdk_ledger::usecase::Stability::Beta;
    const LABELS: &'static [(&'static str, &'static str)] = super::ERPN_LABELS;
    /// No such document (1004); the document is not suspended (1006).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound, ErrorCode::Business];
    /// The journal group: the registration of a tax invoice in the ЄРПН.
    const AUDIT_KIND: Option<module_sdk_ledger::audit::AuditKind> =
        Some(module_sdk_ledger::audit::AuditKind::Reporting);
    /// The registration books the entries dated with it, as `vat.erpn.submit`.
    const EFFECT: WriteEffect = WriteEffect::Ledger;
    const DRY_RUN: DryRun = DryRun::Person;
    type Input = ErpnExplainInput;
    /// The ЄРПН state record and the call's warnings; [`simulator::answer`] builds the response.
    type Output = Registration;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<simulator::SubmitResult>()
    }

    fn respond(&self, done: &Registration, ctx: &dyn InteractiveReads) -> Result<Value> {
        Ok(serde_json::to_value(simulator::answer(ctx, done)?)?)
    }

    fn execute(&self, input: ErpnExplainInput, ctx: &mut WriteCtx<'_>) -> Result<Registration> {
        simulator::explain(
            ctx,
            &input.id,
            &input.text,
            input.date.map(Valid::into_inner),
        )
    }
}
