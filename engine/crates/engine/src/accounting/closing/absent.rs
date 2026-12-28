//! The closing in a build that lacks a regulated module the database has seen (the mode «модуль
//! відсутній», [`crate::platform::modules_seen`]).
//!
//! * **A month with rows of the module** is neither closed, closed again nor reopened: the closing
//!   would run without the steps of the module and drop what they wrote, and a reopened month could
//!   not be closed again in this build. Every way to a closing asks [`refuse`]: the closing itself,
//!   its preview and trials ([`super::orchestrator::run_month`]), the reopening, the plan of the
//!   screen ([`super::plan`]) and the chain after an update ([`super::after_update`]).
//! * **A month without them** is closed as usual. If the module has written something in an earlier
//!   closing, [`steps_notice`] warns that its steps will not run now. The month keeps the versions
//!   of the steps that closed it, so a build with the module again shows it as «потребує
//!   перезакриття».
//! * **A closed month stays current.** The build cannot compute the fingerprint of its inputs as the
//!   closing did, because the inputs of the module are not declared here. The months are compared by
//!   the parts of their inputs instead ([`changed`]), leaving out the parts that only a build with
//!   the module can read. The data of the module are read-only, so those parts have not changed.

use std::collections::{BTreeMap, BTreeSet};

use kernel::{Id, Period};

use super::fingerprint::KeptClosing;
use super::orchestrator::StepResult;
use crate::accounting::format::period_title;
use crate::ctx::ReadCtx;
use crate::error::{Error, Result};
use crate::platform::modules_seen::{self, AbsentModule};
use crate::typed::DataClass;

/// What the build cannot do with a month that has rows of a module it lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Close,
    Reopen,
}

impl Operation {
    fn verb(self) -> &'static str {
        match self {
            Operation::Close => "закрити",
            Operation::Reopen => "відкрити",
        }
    }
}

/// Why `operation` of the month `period` is refused because a regulated module the build lacks
/// wrote rows of its books; `None` if none did.
pub(crate) fn refusal(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    operation: Operation,
) -> Result<Option<String>> {
    Ok(ctx.absent_author_of_month(org, period)?.map(|m| {
        format!(
            "{} не можна {}: частину проводок і рухів цього місяця записав модуль «{}» версії {}, якого немає в цій збірці програми. Відкрийте базу збіркою з цим модулем",
            period_title(period),
            operation.verb(),
            m.label,
            m.version
        )
    }))
}

/// [`refusal`] as an error.
pub(crate) fn refuse(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    operation: Operation,
) -> Result<()> {
    match refusal(ctx, org, period, operation)? {
        Some(why) => Err(Error::business(why)),
        None => Ok(()),
    }
}

/// The warning before the closing of a month: the steps of modules the build lacks that wrote
/// something in the last recorded closing `before` it (the depreciation, the vacation reserve) will
/// not run.
pub(super) fn steps_notice(ctx: &ReadCtx<'_>, before: &[StepResult]) -> Result<Option<String>> {
    if before
        .iter()
        .all(|s| s.movements == 0 || has_step(ctx, &s.code))
    {
        return Ok(None);
    }
    let absent = modules_seen::absent_ledger(ctx.conn(), ctx.app())?;
    let mut lost: BTreeMap<&str, (String, Vec<String>)> = BTreeMap::new();
    for step in before {
        if step.movements == 0 || has_step(ctx, &step.code) {
            continue;
        }
        if let Some(m) = absent.iter().find(|m| m.owns(&step.code)) {
            lost.entry(&m.code)
                .or_insert_with(|| (m.named(), Vec::new()))
                .1
                .push(format!("«{}»", step.label));
        }
    }
    if lost.is_empty() {
        return Ok(None);
    }
    let parts: Vec<String> = lost
        .into_values()
        .map(|(module, steps)| format!("модуль {module} — {}", steps.join(", ")))
        .collect();
    Ok(Some(format!(
        "У цій збірці програми немає модулів, які закривали попередній місяць, тож їхні кроки не виконаються: {}. Закрийте місяць збіркою з цими модулями",
        parts.join("; ")
    )))
}

fn has_step(ctx: &ReadCtx<'_>, code: &str) -> bool {
    ctx.app().closing_steps().iter().any(|s| s.code() == code)
}

/// Whether the inputs of a closed month changed, compared by their parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Changed {
    /// The regulated fingerprint of a build with the module would differ.
    pub(super) inputs: bool,
    /// The full one would.
    pub(super) analytics: bool,
}

/// Compares the parts of the inputs that the closing `kept` stored with `now`, the current ones, in
/// a build without the modules `absent`. A part is left out if only a build with the module reads
/// it: a table of the module; the records of its register that the closing did not take as an input;
/// the closing documents, whose rows are in the ledger part. The organization card has the fields of
/// the module in its part, so the journal of changes tells whether a field of this build changed
/// ([`super::causes::card_changed`]).
pub(super) fn changed(
    ctx: &ReadCtx<'_>,
    org: &Id,
    kept: &KeptClosing<'_>,
    absent: &[AbsentModule],
    now: &BTreeMap<String, String>,
) -> Result<Changed> {
    const UNREAD: Changed = Changed {
        inputs: true,
        analytics: true,
    };
    // A closing that stored no parts can be compared only as a whole.
    let Some(sections) = kept.sections else {
        return Ok(UNREAD);
    };
    let then: BTreeMap<String, String> = serde_json::from_str(sections)?;

    let mut analytics = false;
    for part in then.keys().chain(now.keys()).collect::<BTreeSet<_>>() {
        if then.get(part) == now.get(part) {
            continue;
        }
        if part == "excluded" {
            continue;
        }
        if part == "org" {
            if super::causes::card_changed(ctx, org, kept.period, kept.closed_at)? {
                return Ok(UNREAD);
            }
            continue;
        }
        if let Some(code) = part.strip_prefix("module:")
            && modules_seen::is_of_absent(absent, code)
        {
            continue;
        }
        if let Some(register) = part.strip_prefix("info:") {
            match ctx.app().info_register_def(register) {
                None if !then.contains_key(part) => continue,
                Some(d) if d.class == DataClass::Analytic => {
                    analytics = true;
                    continue;
                }
                None | Some(_) => {}
            }
        }
        return Ok(UNREAD);
    }

    Ok(Changed {
        inputs: false,
        analytics,
    })
}
