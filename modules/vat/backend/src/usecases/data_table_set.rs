//! `vat.dataTable.set {org, codes: [{kind: "UKTZED" | "KVED", code}]}`: replaces a VAT payer's data
//! table; the module checks the codes.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::{DryRun, ErrorCode};

use crate::invoices::registers::erpn::data_table::{self, DataCode, DataTable};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct DataTableSetInput {
        org: ["required", "uuid"],
        codes: ["required", {"list_of_objects": {
            kind: ["required", "string"],
            code: ["required", "string"],
        }}],
    }
}

pub struct DataTableSet;

impl Command for DataTableSet {
    const NAME: &'static str = "vat.dataTable.set";
    /// Writes the table of the processor «Таблиця даних платника ПДВ»: `RUN`.
    const ACCESS: Access = Access::processor("vat.dataTable", ProcAction::Run);
    const DESCRIPTION: &'static str = "Записати таблицю даних платника ПДВ";
    const LABELS: &'static [(&'static str, &'static str)] =
        &[("codes", "Коди таблиці даних"), ("codes.kind", "Вид коду")];
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    /// The journal group: the table of data of the VAT return.
    const AUDIT_KIND: Option<module_sdk_ledger::audit::AuditKind> =
        Some(module_sdk_ledger::audit::AuditKind::Settings);
    /// It replaces the table of the organization.
    const EFFECT: WriteEffect = WriteEffect::Data;
    const DRY_RUN: DryRun = DryRun::Person;
    type Input = DataTableSetInput;
    /// The organization whose table is written; the response is the table read back.
    type Output = Id;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<DataTable>()
    }

    fn respond(&self, org: &Id, ctx: &dyn InteractiveReads) -> Result<Value> {
        Ok(serde_json::to_value(data_table::load(ctx, org)?)?)
    }

    fn execute(&self, input: DataTableSetInput, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let codes: Vec<DataCode> = input
            .codes
            .into_iter()
            .map(|c| DataCode {
                kind: c.kind,
                code: c.code,
            })
            .collect();
        data_table::save(ctx, &input.org, &codes)?;
        Ok(*input.org)
    }
}
