//! The period an entrepreneur's payment of ЄСВ за себе is for (the extension point
//! [`OwnTaxDebt`]).

use module_sdk_ledger::ports::{OwnTaxDebt, TaxDebtPeriod};
use module_sdk_ledger::prelude::*;

use crate::model::taxes::FopTax;
use crate::queries::esv_debt;

pub(crate) struct EsvSelfDebt;

impl OwnTaxDebt for EsvSelfDebt {
    fn paid_period(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        tax: &CatalogItem,
    ) -> Result<Option<TaxDebtPeriod>> {
        match FopTax::of_code(&tax.code) {
            Some(FopTax::EsvSelf) => esv_debt::paid_quarter(ctx, doc),
            Some(_) | None => Ok(None),
        }
    }
}
