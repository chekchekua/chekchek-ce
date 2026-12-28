//! `finance.lease.calculate {contract | terms}`: the lessee's measurement of a finance lease, that
//! is the minimum lease payments, their present value and the amount recognized (the lesser of the
//! present value and the fair value; НП(С)БО 14 розд. II п. 1).

use crate::documents::lease_recognition::RecognitionDoc;
use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::model::{contract, terms};
use crate::queries::lease_measure::{LeaseMeasure, lease_measure};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct LeaseMeasureInput {
        contract: ["uuid"],
        terms: "object",
    }
    by_metadata { terms: crate::model::terms::TermsSchema }
}

pub struct LeaseCalculate;

impl Query for LeaseCalculate {
    const NAME: &'static str = "finance.lease.calculate";
    /// The calculation of the form «Отримання в оренду»: `READ` of the type (the baseline of the
    /// access plan).
    const ACCESS: Access = Access::doc::<RecognitionDoc>(DocAction::Read);
    const DESCRIPTION: &'static str =
        "Оцінка фінансової оренди: мінімальні орендні платежі, теперішня вартість, сума визнання";
    const LABELS: &'static [(&'static str, &'static str)] =
        &[("contract", "Договір"), ("terms", "Умови договору")];
    /// No such contract (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = LeaseMeasureInput;
    type Output = LeaseMeasure;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: LeaseMeasureInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<LeaseMeasure> {
        let terms = match (input.contract.as_deref(), input.terms.as_ref()) {
            (Some(id), _) => contract::required(ctx, id)?.terms,
            (None, Some(row)) => terms::from_params(ctx, row)?,
            (None, None) => {
                return Err(Error::field(
                    "contract",
                    "Вкажіть договір фінансової оренди або його умови (terms)",
                ));
            }
        };
        lease_measure(&terms)
    }
}
