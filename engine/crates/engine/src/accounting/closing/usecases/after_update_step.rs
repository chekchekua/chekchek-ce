//! `closing.afterUpdate.step {org, all?}`: one step over the closed months that an update of the
//! program changed (`crate::accounting::closing::after_update`). Each call tries the next such
//! month, until `more: false`: the month is current again (`KEPT`) or stays as it was closed, with
//! the reason and the difference (`LEFT`); no month is opened. The server calls it in the
//! background after it upgrades a database, and `ledgerd bases reclose-after-update` calls it from
//! the console. With `all: true` (the seeding of a demo database, «Дозаповнити демо-дані») the
//! calls reopen the closed months back to the first stale one, one month per call, and close them
//! again one per call.

use crate::prelude::*;

use serde::{Deserialize, Serialize};

use crate::accounting::closing::after_update::{Did, Scope, step};

crate::input! {
    /// `{org, all?}` of `closing.afterUpdate.step`.
    #[derive(Debug)]
    pub struct AfterUpdateInput {
        org: ["required", "uuid"],
        all: [{"default": false}, "boolean"],
    }
}

/// What a step did (`did` of `closing.afterUpdate.step`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AfterUpdateDid {
    /// Nothing to close again.
    Nothing,
    /// A month reopened (from the last back, a month a call).
    Reopened,
    /// A month of the chain was closed again.
    Closed,
    /// A stale closed month whose trial re-closing reproduced its closing row for row: it is
    /// current again without being reopened.
    Kept,
    /// A closed month is left as it was closed (`reason`: what the update changed and by how
    /// much the entries would differ).
    Left,
    /// A month did not close (`reason`): the later ones stay open.
    Failed,
    /// A month closed again was reopened meanwhile: the chain stopped.
    Stopped,
}

/// The answer of `closing.afterUpdate.step`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ClosingAfterUpdateStep")]
pub struct AfterUpdateStep {
    pub org: Id,
    pub did: AfterUpdateDid,
    /// The month the step reopened, closed, left or failed.
    pub period: Option<Period>,
    /// Why the months are left, the closing failed or the chain stopped.
    pub reason: Option<String>,
    /// The number of months in the chain (0: none).
    pub months: usize,
    /// The months of the chain closed again so far.
    pub done: usize,
    /// The chain continues: call the method again.
    pub more: bool,
}

crate::receipt! {
    /// What `closing.afterUpdate.step` did: `did` (the code of [`AfterUpdateDid`]), the month and
    /// the chain; `reason` says why the months are left, why the closing failed or why the chain
    /// stopped (one notice on the field `reason`).
    pub struct AfterUpdateDone {
        pub org: Id,
        pub did: crate::usecase::Code,
        pub period: Option<Period>,
        pub reason: crate::usecase::Messages,
        pub months: usize,
        pub done: usize,
        pub more: bool,
    }
}

pub struct ClosingAfterUpdateStep;

impl Command for ClosingAfterUpdateStep {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Ledger;
    const DRY_RUN: crate::usecase::DryRun = crate::usecase::DryRun::Person;
    const NAME: &'static str = "closing.afterUpdate.step";
    /// One month of the closing is one accounting operation.
    const HOLD: crate::usecase::Hold =
        crate::usecase::Hold::Long(crate::usecase::LongHold::MONTH_CLOSING);
    /// `RUN` of «Закриття місяця і року», as the reopening and the closing it runs.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::processor(
        crate::accounting::closing::sections::MONTH_PROCESSOR,
        crate::platform::access::ProcAction::Run,
    );
    const DESCRIPTION: &'static str = "Крок перезакриття місяців після оновлення програми";
    /// An unknown organization.
    const ERRORS: &'static [crate::usecase::ErrorCode] = &[
        crate::usecase::ErrorCode::NotFound,
        crate::usecase::ErrorCode::Business,
    ];
    const TITLE: Option<&'static str> = Some("Перезакриття місяців після оновлення програми");
    const WORKFLOW: crate::usecase::Workflow = crate::usecase::Workflow {
        next: &["closing.month.list"],
        ..crate::usecase::Workflow::NONE
    };
    const LABELS: &'static [(&'static str, &'static str)] =
        &[("all", "Відкрити й закрити місяці ще раз")];
    const HINTS: &'static [(&'static str, &'static str)] = &[(
        "all",
        "true — перезакрити місяці від першого зміненого (дозаповнення демо); інакше лише перевірити",
    )];
    type Input = AfterUpdateInput;
    type Output = AfterUpdateDone;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<AfterUpdateStep>()
    }

    fn respond(
        &self,
        done: &AfterUpdateDone,
        _ctx: &dyn crate::InteractiveReads,
    ) -> Result<serde_json::Value> {
        Ok(serde_json::to_value(AfterUpdateStep {
            org: done.org,
            did: super::done::of_code(&done.did)?,
            period: done.period,
            reason: done.reason.iter().next().map(|r| r.message.clone()),
            months: done.months,
            done: done.done,
            more: done.more,
        })?)
    }

    fn execute(&self, input: AfterUpdateInput, ctx: &mut WriteCtx<'_>) -> Result<AfterUpdateDone> {
        let scope = if input.all {
            Scope::Any
        } else {
            Scope::Builtin
        };
        let s = step(ctx, &input.org, scope)?;
        let more = s.more();
        let (did, period, reason) = match s.did {
            Did::Nothing => (AfterUpdateDid::Nothing, None, None),
            Did::Reopened(p) => (AfterUpdateDid::Reopened, Some(p), None),
            Did::Closed(p) => (AfterUpdateDid::Closed, Some(p), None),
            Did::Kept(p) => (AfterUpdateDid::Kept, Some(p), None),
            Did::Left { period, reason, .. } => (AfterUpdateDid::Left, Some(period), Some(reason)),
            Did::Failed { period, reason } => (AfterUpdateDid::Failed, Some(period), Some(reason)),
            Did::Stopped { period, reason } => {
                (AfterUpdateDid::Stopped, Some(period), Some(reason))
            }
        };
        Ok(AfterUpdateDone {
            org: *input.org,
            did: super::done::code_of(&did)?,
            period,
            reason: crate::usecase::Messages::new(
                reason
                    .into_iter()
                    .map(|r| FieldError::new("reason", r))
                    .collect(),
            ),
            months: s.months,
            done: s.done,
            more,
        })
    }
}
