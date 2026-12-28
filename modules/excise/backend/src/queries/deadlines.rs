//! Until when the report № 1-ОП is filed: the day of the next month that the norm names, moved from
//! a day off to the next working day, by every holder of a wholesale licence, with operations or without
//! (Закон № 3817-IX, ст. 72 ч. 3). A filed report may be clarified without a fine until the end of
//! the month after the reported one; that day is not moved.

use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::kernel::{DayOfMonth, Period, format_amount_ua};
use module_sdk_ledger::norms::keys::MIN_WAGE;
use module_sdk_ledger::prelude::*;

use super::{changes, filed};
use crate::extensions::organization::licences_in;
use crate::model::norms::{REPORT_DUE_DAY, REPORT_FINE_WAGES};

/// What is to be done about a month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Task {
    File,
    /// The documents of a filed month were changed.
    Clarify,
}

/// A deadline of the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    pub month: Period,
    pub task: Task,
    pub date: Date,
    pub is_overdue: bool,
}

impl Due {
    /// «Звіт № 1-ОП за грудень 2026».
    pub fn label(&self) -> String {
        match self.task {
            Task::File => format!("Звіт № 1-ОП за {}", self.month.label_ua()),
            Task::Clarify => format!(
                "Уточнити звіт № 1-ОП за {} без штрафу",
                self.month.label_ua()
            ),
        }
    }
}

/// The deadlines of `org` on `today`: the last month over, the months before it left without a
/// report since the first one made in the program, and the filed months whose books have changed.
pub fn deadlines(ctx: &dyn PostingReads, org: &Id, today: Date) -> Result<Vec<Due>> {
    let last = Period::of(today).prev();
    let mut first = last;
    for doc in filed::posted(ctx, Some(org))? {
        if let Some(month) = filed::month_of(&doc)? {
            first = first.min(month);
        }
    }

    let calendar = NormCalendar::load(ctx)?;
    let mut out = Vec::new();
    for month in first.through(last) {
        if licences_in(ctx, org, month)?.is_empty() {
            continue;
        }
        if let Some(due) = due_of(ctx, org, month, (today, &calendar))? {
            out.push(due);
        }
    }
    Ok(out)
}

/// The deadline of a month, if something is left to do; none for a month before the form.
fn due_of(
    ctx: &dyn PostingReads,
    org: &Id,
    month: Period,
    (today, calendar): (Date, &NormCalendar),
) -> Result<Option<Due>> {
    let next = month.next();
    let mut submitted = None;
    for doc in filed::of_month(ctx, org, month, None)? {
        if filed::is_submitted(&doc)? {
            submitted = Some(doc);
        }
    }
    let Some(submitted) = submitted else {
        let Some(day) = REPORT_DUE_DAY.on(ctx, month.last_day())? else {
            return Ok(None);
        };
        let day = DayOfMonth::new(day).map_err(|e| Error::validation(e.to_string()))?;
        let date = calendar.next_working_day(day.in_month(next));
        return Ok(Some(Due {
            month,
            task: Task::File,
            date,
            is_overdue: date < today,
        }));
    };
    let date = next.last_day();
    if date < today || changes::since(ctx, &submitted)?.is_empty() {
        return Ok(None);
    }
    Ok(Some(Due {
        month,
        task: Task::Clarify,
        date,
        is_overdue: false,
    }))
}

/// What a report not filed, late or untrue costs: the minimum wages of the year in which it is found
/// ([`REPORT_FINE_WAGES`]; Закон № 3817-IX, ст. 73). In words until the wage of that year is in the program.
pub fn fine(ctx: &dyn BoundedReads, today: Date) -> Result<String> {
    let Some(times) = REPORT_FINE_WAGES.on(ctx, today)? else {
        return Ok("штраф".into());
    };
    let times = times.exact().decimal().normalize();
    let words = format!("штраф у розмірі {times} мінімальних заробітних плат");

    let january = Period::of(today).year_start().first_day();
    let wage = MIN_WAGE.version(ctx, january)?;
    Ok(match wage {
        Some((wage, version)) if version.valid_from == january => {
            format!("{words} ({} грн)", format_amount_ua(wage.mul_dec(times)))
        }
        Some(_) | None => words,
    })
}
