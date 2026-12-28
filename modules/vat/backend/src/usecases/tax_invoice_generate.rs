//! `vat.taxInvoice.generate {org, period, post?}`: generates a month's tax invoices and adjustments
//! by the first event (п. 187.1 ПКУ), as drafts unless `post` is set. `advanceRows` names the rows
//! of the invoices for payment that the partial prepayments pay for (`vat.advanceGoods.list`).

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::{DryRun, ErrorCode};

use crate::invoices::documents::generator::advance_goods::PickedRow;
use crate::invoices::documents::generator::{self, GenerateResult, Generated};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct GenerateTaxInvoicesInput {
        org: ["required", "uuid"],
        period: ["required", "period"],
        post: [{"default": false}, "boolean"],
        advanceRows: {"list_of_objects": {
            source: ["required", "uuid"],
            line: ["required", "positive_integer"],
            amount: "amount",
        }},
    }
}

pub struct TaxInvoiceGenerate;

impl Command for TaxInvoiceGenerate {
    const NAME: &'static str = "vat.taxInvoice.generate";
    /// The method of the processor «Сформувати ПН за період» that writes the tax invoices: `RUN`.
    const ACCESS: Access = Access::processor("vat.generate", ProcAction::Run);
    const DESCRIPTION: &'static str = "Сформувати податкові накладні та РК за першою подією";
    const WORKFLOW: module_sdk_ledger::usecase::Workflow = module_sdk_ledger::usecase::Workflow {
        next: &["vat.erpn.submit"],
        ..module_sdk_ledger::usecase::Workflow::NONE
    };
    /// The command writes documents, so it is journaled in the «Документи» group of the change
    /// journal.
    const AUDIT_KIND: Option<module_sdk_ledger::audit::AuditKind> =
        Some(module_sdk_ledger::audit::AuditKind::Document);
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("advanceRows", "Позиції рахунків, які покриває передоплата"),
        ("advanceRows.source", "Оплата"),
        ("advanceRows.line", "№ позиції рахунка"),
        ("advanceRows.amount", "Сума з ПДВ"),
    ];
    /// No such organization (1004); a document dated in a closed period (1002).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound, ErrorCode::PeriodLocked];
    /// It saves (and with `post` posts) the tax invoices and adjustments.
    const EFFECT: WriteEffect = WriteEffect::Ledger;
    const DRY_RUN: DryRun = DryRun::Person;
    type Input = GenerateTaxInvoicesInput;
    /// The saved documents, the skipped sources and the warnings; [`generator::answer`] builds the
    /// response.
    type Output = Generated;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<GenerateResult>()
    }

    fn respond(&self, done: &Generated, ctx: &dyn InteractiveReads) -> Result<Value> {
        Ok(serde_json::to_value(generator::answer(ctx, done)?)?)
    }

    fn execute(
        &self,
        input: GenerateTaxInvoicesInput,
        ctx: &mut WriteCtx<'_>,
    ) -> Result<Generated> {
        let picks = input
            .advance_rows
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, r)| PickedRow {
                index,
                source: *r.source,
                line: r.line,
                amount: r.amount.map(|a| *a),
            })
            .collect();
        generator::generate(ctx, &input.org, *input.period, input.post, picks)
    }
}
