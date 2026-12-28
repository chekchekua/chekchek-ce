//! `profitTax.otherDifferences.set {org, year, asset, liability, note?}`: enters the amounts of the
//! deferred tax for the temporary differences that the program does not compute (НП(С)БО 17 п. 3, 7,
//! 8). The closing of December adds them to its own amounts; they stay in force in the next years
//! until others are entered.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::{Access, DryRun};

use crate::queries::other_tax_differences::{OtherDifferencesEntered, set_other_differences};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct SetOtherDifferencesInput {
        org: ["required", "uuid"],
        year: ["required", "integer"],
        asset: ["required", "amount"],
        liability: ["required", "amount"],
        note: ["trim", "string", {"max_length": 500}],
    }
}

pub struct OtherDifferencesSet;

impl Command for OtherDifferencesSet {
    const NAME: &'static str = "profitTax.otherDifferences.set";
    /// The regime dialog is an action of the month on the closing screen: `RUN` of «Закриття місяця
    /// і року», which only the `period_closing` brick grants (`restricted_run`).
    const ACCESS: Access = Access::processor("closing.month", ProcAction::Run);
    const DESCRIPTION: &'static str =
        "Введення інших тимчасових різниць на 31 грудня року для відстроченого податку";
    /// An unknown organization; the period is locked; December of the year is closed.
    const ERRORS: &'static [module_sdk_ledger::usecase::ErrorCode] = &[
        module_sdk_ledger::usecase::ErrorCode::NotFound,
        module_sdk_ledger::usecase::ErrorCode::PeriodLocked,
        module_sdk_ledger::usecase::ErrorCode::Business,
    ];
    const DETAILS: &'static str = "Суми відстроченого податкового активу (17) і зобов'язання (54) за різницями, яких програма не рахує; від'ємна сума зменшує розрахунок програми. Закриття грудня додає їх до розрахунку. Діють і в наступних роках, доки не введено інших; нулі їх припиняють. Для ненульових сум потрібне пояснення.";
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("year", "Рік"),
        ("asset", "Актив (17)"),
        ("liability", "Зобов'язання (54)"),
        ("note", "Пояснення"),
    ];
    const AUDIT_KIND: Option<module_sdk_ledger::audit::AuditKind> =
        Some(module_sdk_ledger::audit::AuditKind::Closing);
    type Input = SetOtherDifferencesInput;
    /// Changes an input of the closing of December (its fingerprint).
    const EFFECT: WriteEffect = WriteEffect::Ledger;
    const DRY_RUN: DryRun = DryRun::Person;
    /// The response is a receipt; `profitTax.otherDifferences.get` returns the state.
    type Output = OtherDifferencesEntered;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: SetOtherDifferencesInput,
        ctx: &mut WriteCtx<'_>,
    ) -> Result<OtherDifferencesEntered> {
        let year = super::check_year(input.year)?;
        super::require_org(ctx, &input.org)?;
        set_other_differences(
            ctx,
            &input.org,
            year.get(),
            *input.asset,
            *input.liability,
            input.note.as_deref(),
        )
    }
}
