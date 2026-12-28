//! `payroll.headcount.get {org, period}`: the headcount of a month: the average number of staff
//! (Інструкція № 286; J0500111 рядок 091), staff on the last day, persons with a disability,
//! employees and civil-law contractors.

use module_sdk_ledger::access::CatAction;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::usecase::Access;

use crate::hr::{Headcount, headcount};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct HeadcountInput {
        org: ["required", "uuid"],
        period: ["required", "period"],
    }
}

pub struct HeadcountGet;

impl Query for HeadcountGet {
    const NAME: &'static str = "payroll.headcount.get";
    /// The headcount is counted over the cards of the employees.
    const ACCESS: Access = Access::cat::<module_sdk_ledger::kinds::Employee>(CatAction::Read);
    const DESCRIPTION: &'static str = "Чисельність працівників за місяць";
    const DETAILS: &'static str = "Чисельність працівників за місяць: середньооблікова кількість штатних працівників (Інструкція № 286), на кінець місяця, з інвалідністю, за ЦПХ.";
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = HeadcountInput;
    type Output = Headcount;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: HeadcountInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<Headcount> {
        ctx.catalog_item_of(Organization::CODE, &input.org)
            .map_err(|_| Error::field("org", "Організацію не знайдено"))?;
        headcount(ctx, &input.org, *input.period)
    }
}
