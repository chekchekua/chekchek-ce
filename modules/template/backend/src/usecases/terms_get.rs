//! `template.terms.get {date?}`: the module's legal norms in force on a day, one of each form
//! (`model::norms`). A thin use case over `queries::terms`.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;

use crate::queries::{Terms, terms};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct TermsGetInput {
        date: ["date"],
    }
}

/// The method.
pub struct TermsGet;

impl Query for TermsGet {
    const NAME: &'static str = "template.terms.get";
    const DESCRIPTION: &'static str = "Норми зберігання на дату — по одній кожного виду: строк повідомлення, гранична плата, перенесення строку з вихідного, порядок повернення, класи цінностей";
    /// Any signed-in user may read legal norms: the method involves no object of the module and
    /// needs no separate permission.
    const ACCESS: Access = Access::Public;
    const LABELS: &'static [(&'static str, &'static str)] = &[("date", "Дата")];
    type Speed = module_sdk_ledger::usecase::Fast;
    type Input = TermsGetInput;
    type Output = Terms;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: TermsGetInput,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
    ) -> Result<Terms> {
        let date = match input.date {
            Some(d) => d.into_inner(),
            None => ctx.today(),
        };
        terms(ctx, date)
    }
}
