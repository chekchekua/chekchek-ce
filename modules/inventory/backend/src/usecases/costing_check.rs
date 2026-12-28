//! `inventory.costing.check {org, reverseKeyOrder?}` compares the stored incremental cost with a
//! full recalculation (nothing is changed: the recalculation runs in a dry run). `reverseKeyOrder`
//! runs the recalculation with the keys of one moment in reverse order; the cost must not depend on
//! it.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::ErrorCode;
use module_sdk_ledger::usecase::{Access, Trial};

use super::VERIFY_COSTING;
use crate::calculators::costing::{self, VerifyReport};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct VerifyCostingInput {
        org: ["required", "uuid"],
        reverseKeyOrder: [{"default": false}, "boolean"],
    }
}

pub struct InventoryCostingCheck;

impl Trial for InventoryCostingCheck {
    /// A full recalculation of the costing: a computation (`x-holdsWriter`).
    const CLASS: module_sdk_ledger::usecase::TrialClass =
        module_sdk_ledger::usecase::TrialClass::Computation;
    const NAME: &'static str = VERIFY_COSTING;
    /// Access to the method of the processor «Перевірити собівартість»: it stores nothing, so
    /// `VIEW`.
    const ACCESS: Access = Access::processor("inventory.costing.check", ProcAction::View);
    const DESCRIPTION: &'static str =
        "Перевірка: собівартість, розрахована під час проведення, проти повного перерахунку";
    const WORKFLOW: module_sdk_ledger::usecase::Workflow = module_sdk_ledger::usecase::Workflow {
        next: &["inventory.costing.recalculate"],
        ..module_sdk_ledger::usecase::Workflow::NONE
    };
    const LABELS: &'static [(&'static str, &'static str)] = &[(
        "reverseKeyOrder",
        "Перерахувати у зворотному порядку ключів (контроль незалежності від порядку)",
    )];
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Input = VerifyCostingInput;
    type Output = VerifyReport;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: VerifyCostingInput, ctx: &mut WriteCtx<'_>) -> Result<VerifyReport> {
        ctx.catalog_item_of(
            <module_sdk_ledger::kinds::Organization as module_sdk_ledger::typed::Kind>::CODE,
            &input.org,
        )?;
        let org = *input.org;
        let order = if input.reverse_key_order {
            costing::KeyOrder::Reversed
        } else {
            costing::KeyOrder::Natural
        };
        // The business date before the scope of the calculator, which forbids reading it.
        let today = ctx.today();
        // The full recalculation in a dry run through the scope of the calculator.
        ctx.derived(module_sdk_ledger::stock::COSTING, &org, |d| {
            costing::verify_in(d, &org, today, order)
        })
    }
}
