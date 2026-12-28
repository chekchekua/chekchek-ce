//! «Перевірка обліку» of the module: the deadlines of the report № 1-ОП for the panel «Потребує
//! уваги» ([`crate::queries::deadlines`]).

use module_sdk_ledger::access::{DocAction, Perm};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::review::{
    Deadline, DeadlineAction, DeadlineMeta, DeadlineSource, RemarkObject, ReviewCtx,
};
use serde::Serialize;

use crate::documents::TurnoverReport;
use crate::queries::deadlines::{Task, deadlines, fine};

/// The code of the source.
pub const CODE: &str = "excise.turnover_report";

/// Who sees it: whoever sees the reports.
const SUBJECTS: &[Perm] = &[Perm::document::<TurnoverReport>(DocAction::Read)];

/// What a deadline is about: the month of the report.
#[derive(Serialize)]
struct Key {
    month: Period,
}

/// The deadlines of the report № 1-ОП.
pub struct ReportDeadlines;

impl DeadlineSource for ReportDeadlines {
    fn meta(&self) -> DeadlineMeta {
        DeadlineMeta::new(CODE, "Строки звіту № 1-ОП", SUBJECTS)
    }

    fn list(
        &self,
        ctx: &ReviewCtx<'_>,
        org: &Id,
        _from: Date,
        to: Date,
        out: &mut Vec<Deadline>,
    ) -> Result<()> {
        let read = ctx.read();
        for due in deadlines(&read, org, ctx.today())? {
            if due.date > to {
                continue;
            }
            let (code, why) = match due.task {
                Task::File => (
                    "file",
                    format!(
                        "За неподання, запізнення чи недостовірні дані — {}",
                        fine(&read, ctx.today())?
                    ),
                ),
                Task::Clarify => (
                    "clarify",
                    "Документи поданого місяця змінено. Уточнений звіт до кінця наступного місяця — без штрафу"
                        .to_string(),
                ),
            };
            let mut line = Deadline::new(code, DeadlineAction::File, due.label(), due.date)
                .key(serde_json::to_value(Key { month: due.month })?)
                .period(due.month.to_string())
                .object(RemarkObject::form("1-ОП", "Звіт № 1-ОП"))
                .why(why);
            if due.is_overdue {
                line = line.overdue();
            }
            out.push(line);
        }
        Ok(())
    }
}

/// Registers the source.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.deadlines(ReportDeadlines);
}
