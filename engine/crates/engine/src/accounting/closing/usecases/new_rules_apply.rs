//! `closing.newRules.apply {org, from}`: the accountant exported the report only to look at it, so
//! the rules an update of the program brought act from the open month `from` on
//! (`crate::accounting::closing::new_rules`). The journal of the reports keeps the file as
//! exported; closed months and filed reports stay as they are. The documents of the open months
//! are not posted again: that is `doc.repost`.

use crate::prelude::*;

use crate::accounting::closing::new_rules::apply;
use crate::usecase::Code;

crate::input! {
    /// `{org, from}`.
    #[derive(Debug)]
    pub struct NewRulesInput {
        org: ["required", "uuid"],
        from: ["required", "period"],
    }
}

crate::receipt! {
    /// Result of `closing.newRules.apply`, which is also its receipt.
    #[derive(PartialEq, Eq, schemars::JsonSchema)]
    #[schemars(rename = "ClosingNewRulesApplied")]
    pub struct NewRulesApplied {
        pub org: Id,
        pub from: Period,
        /// The rules that act now from the month `from`, or from the first month after a filed
        /// report of theirs; empty if they acted already.
        #[schemars(with = "Vec<String>")]
        pub rules: Vec<Code>,
    }
}

pub struct ClosingNewRulesApply;

impl Command for ClosingNewRulesApply {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Data;
    const NAME: &'static str = "closing.newRules.apply";
    /// `RUN` of «Закриття місяця і року», as for closing a month.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::processor(
        crate::accounting::closing::sections::MONTH_PROCESSOR,
        crate::platform::access::ProcAction::Run,
    );
    const DESCRIPTION: &'static str = "Вмикає нові правила програми з відкритого місяця";
    const DETAILS: &'static str = "Потрібно, коли звіт за місяць лише вивантажено, а не подано: через вивантажений файл місяць рахується за попередніми правилами.";
    /// An unknown organization; a report of the month is filed; the month was closed at the update.
    const ERRORS: &'static [crate::usecase::ErrorCode] = &[
        crate::usecase::ErrorCode::NotFound,
        crate::usecase::ErrorCode::Business,
    ];
    const TITLE: Option<&'static str> = Some("Нові правила програми[ з {from:month}]");
    const LABELS: &'static [(&'static str, &'static str)] = &[("from", "З місяця")];
    const WORKFLOW: crate::usecase::Workflow = crate::usecase::Workflow {
        next: &["doc.repost", "closing.month.preview"],
        ..crate::usecase::Workflow::NONE
    };
    type Input = NewRulesInput;
    type Output = NewRulesApplied;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: NewRulesInput, ctx: &mut WriteCtx<'_>) -> Result<NewRulesApplied> {
        let (org, from) = (*input.org, *input.from);
        let rules = apply(ctx, &org, from)?;
        let codes = rules.iter().map(|r| Code::new(r.code));
        Ok(NewRulesApplied {
            org,
            from,
            rules: codes.collect::<Result<_>>()?,
        })
    }
}
