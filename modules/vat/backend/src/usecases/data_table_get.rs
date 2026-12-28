//! `vat.dataTable.get {org}`: a VAT payer's data table (goods codes by УКТЗЕД / ДКПП and activity
//! codes by КВЕД, used by the ЄРПН risk criteria).

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::invoices::registers::erpn::data_table::{self, DataTable};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct DataTableGetInput {
        org: ["required", "uuid"],
    }
}

pub struct DataTableGet;

impl Query for DataTableGet {
    const NAME: &'static str = "vat.dataTable.get";
    /// A method of the processor «Таблиця даних платника ПДВ»: `VIEW`.
    const ACCESS: Access = Access::processor("vat.dataTable", ProcAction::View);
    const DESCRIPTION: &'static str = "Таблиця даних платника ПДВ";
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = DataTableGetInput;
    type Output = DataTable;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: DataTableGetInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<DataTable> {
        super::require_org(ctx, &input.org)?;
        data_table::load(ctx, &input.org)
    }
}
