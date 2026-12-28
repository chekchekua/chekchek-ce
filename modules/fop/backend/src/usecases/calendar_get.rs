//! `fop.calendar.get {org, year}` — the tax calendar of a single tax payer: ЄП, ВЗ, ЄСВ, ПДФО and
//! declarations with deadlines, the amounts accrued and paid, and the balance.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;
use module_sdk_ledger::verdict::escalation;

use crate::queries::obligations::Obligation;

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct CalendarInput {
        org: ["required", "uuid"],
        year: ["required", "positive_integer"],
    }
}

pub struct CalendarGet;

impl Query for CalendarGet {
    const NAME: &'static str = "fop.calendar.get";
    /// The data of the report «Податковий календар» (its panel calls it).
    const ACCESS: Access = Access::report_of("fop.tax_calendar");
    const DESCRIPTION: &'static str =
        "Податковий календар ФОП і платника єдиного податку: строки, нараховано, сплачено";
    const LABELS: &'static [(&'static str, &'static str)] = &[("year", "Рік")];
    /// No such organization (1004); a year before 01.01.2016, for which the program does not
    /// calculate the contribution (1006).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound, ErrorCode::Business];
    /// The answer remembered (M3 Memo, [`super::kept`]); a computation only when it must be
    /// computed again.
    type Speed = module_sdk_ledger::usecase::FastOrComputes;
    type Input = CalendarInput;
    /// The obligations ([`Obligation`]) as kept.
    type Output = Value;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Vec<Obligation>>()
    }

    fn execute<'c>(
        &self,
        input: CalendarInput,
        phase: &'c module_sdk_ledger::usecase::Phase<'c>,
    ) -> Result<module_sdk_ledger::usecase::FastOrComputesAnswer<Value>> {
        escalation::fast_or_computes(phase, |ctx| {
            super::require_org(ctx, &input.org)?;
            let year = crate::domain::calendar::year_field(input.year, "year", "Некоректний рік")?;
            super::kept::calendar(ctx, &input.org, year)
        })
    }
}
