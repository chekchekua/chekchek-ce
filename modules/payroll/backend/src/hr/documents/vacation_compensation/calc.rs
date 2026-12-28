//! The compensation of unused vacation days. One calculation serves the dismissal (ч. 1 ст. 24
//! Закону «Про відпустки»), the call-up (ч. 2 ст. 24) and the replacement of a part of the annual
//! vacation (ч. 5 ст. 24): the average of Порядок № 100 (п. 2 абз. 1, п. 7) by the days. Since
//! 12.09.2023 (абз. 2 п. 2, постанова КМУ № 957; the norm `payroll.compensation_base_2023`), the
//! days the employee earned by 31.12.2023 are compensated by the payments of 2023, which makes two
//! rows of the accrual, each rounded (the letter of Мінекономіки of 01.02.2024: «саму компенсацію
//! ділити на дві частини»). [`crate::hr::queries::vacation_rights::days_before_2024`] tells which
//! days were earned by 31.12.2023 (a working year across that date).

use chrono::NaiveDate;
use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::kernel::Days;
use module_sdk_ledger::kernel::FractionalDays;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::trace::{Calc, Source, Trace, Unit, Val};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use rust_decimal_macros::dec;

use crate::hr::documents::common::preview_inputs;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::norms::keys as norms;
use crate::hr::model::policy::VacationDaysRounding;
use crate::hr::queries::vacation_rights::{Rights, days_before_2024, round_days, whole_days};
use crate::payroll::explain_average as rule;
use crate::payroll::{AccrualRow, AverageResult, T_ACCRUALS};

/// One part of the compensation: its days and its average. A preliminary average pays too; its
/// gaps are the warnings of the document.
struct Part {
    days: i64,
    average: AverageResult,
    /// The days earned by 31.12.2023, by the payments of 2023 (абз. 2 п. 2 Порядку № 100).
    before_2024: bool,
}

/// The rows of the compensation of a document and what its header shows.
pub struct Compensation {
    /// One row, or two when a part of the days was earned by 31.12.2023.
    pub rows: Vec<AccrualRow>,
    /// Traces for the compensation field, the daily average and the cells of the rows (their
    /// indices start at `first_row`).
    pub traces: Vec<(Subject, Option<Trace>)>,
    pub amount: Amount,
    /// The daily average of the 12 months (the part after 31.12.2023), or of the only part.
    pub avg_daily: Amount,
    /// The text of the calculation (the field «Розрахунок»).
    pub notes: Vec<String>,
    /// Warnings on the average field about gaps in the 12-month base, when that average is computed
    /// (the part after 31.12.2023); these are the warnings of the open document. With them go the
    /// fingerprints of the bases (the calculation stamp, [`crate::domain::average_stamp`]).
    pub gaps: Option<Vec<FieldError>>,
    pub prints: Vec<serde_json::Value>,
}

/// The unused days a document compensates and what their averages depend on.
pub struct UnusedDays<'a> {
    pub employee: &'a Employee,
    /// The employee's vacation rights; without them no day counts as earned by 31.12.2023.
    pub rights: Option<&'a Rights>,
    /// The day of payment: the average is that of its month (Порядок № 100, п. 2).
    pub date: NaiveDate,
    pub days: i64,
    pub rounding: VacationDaysRounding,
}

/// The names of the fields of a form that the compensation fills or takes its days from.
pub struct FormFields {
    pub days: &'static str,
    pub compensation: &'static str,
    pub average: &'static str,
}

/// Where the rows of the compensation go: the index of the first one in the accrual table and
/// their accrual kind.
pub struct RowsPlace {
    pub first_row: usize,
    pub kind: Id,
}

/// The parts of the compensation with their averages, and what the calculation stamp keeps of them.
#[derive(Default)]
struct Averages {
    parts: Vec<Part>,
    gaps: Option<Vec<FieldError>>,
    prints: Vec<serde_json::Value>,
}

impl Part {
    /// `average × days` of the part (rule `payroll.vacation_compensation`).
    fn pay_t(&self, c: &mut Calc, days_source: Source) -> Val {
        let days = c.days("days", self.days, || days_source);
        let hundred = c.operand("percent", dec!(100), Unit::Percent, Source::Constant);
        self.average.average().pay_t(c, &days, &hundred)
    }

    fn row(&self, unused: &UnusedDays<'_>, kind: Id, amount: Amount) -> AccrualRow {
        let average = self.average.average();
        let mut row = AccrualRow::new(
            unused.employee.reference(),
            Ref::new(kind),
            Period::of(unused.date),
            amount,
        );
        row.to = Some(unused.date);
        row.days = self.days;
        row.base = Some(average.daily);
        row.percent = Some(Percent::new(dec!(100)));
        row.note = if self.before_2024 {
            format!(
                "Компенсація {} дн. невикористаної відпустки, право на які набуто до 31.12.2023, — з виплат 2023 року (абз. 2 п. 2 Порядку № 100); {}",
                self.days,
                average.explain()
            )
        } else {
            format!(
                "Компенсація {} дн. невикористаної відпустки; {}",
                self.days,
                average.explain()
            )
        };
        row
    }

    /// The text of the calculation of the part; the days are named when there are two parts.
    fn note(&self, only: bool) -> String {
        let average = self.average.average().explain();
        if only {
            average
        } else if self.before_2024 {
            format!("{} дн., набуті до 31.12.2023: {average}", self.days)
        } else {
            format!("{} дн.: {average}", self.days)
        }
    }
}

/// The days of cell `days` of the accrual row `index`.
fn row_days(index: usize) -> Source {
    Source::field(format!("{T_ACCRUALS}/{index}/days"))
}

/// Computes the compensation of the unused days. When the norm `payroll.compensation_base_2023` is
/// in force on the day of payment, the days are split by the employee's rights into those earned by
/// 31.12.2023 and the others.
pub fn compensate(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    unused: &UnusedDays<'_>,
    fields: &FormFields,
    place: &RowsPlace,
) -> Result<Compensation> {
    let Averages {
        parts,
        gaps,
        prints,
    } = averages(ctx, doc, unused, fields.average)?;

    let ex = ctx.explain();
    let mut rows = Vec::new();
    let mut traces = Vec::new();
    let mut amount = Amount::ZERO;
    for (index, part) in (place.first_row..).zip(&parts) {
        let mut c = ex.calc();
        let pay = part.pay_t(&mut c, row_days(index));
        amount += pay.amount();
        if ex.is_on() {
            traces.push((
                Subject::cell(T_ACCRUALS, index, "amount"),
                c.finish(rule::VACATION_COMPENSATION, &pay),
            ));
        }
        rows.push(part.row(unused, place.kind, pay.amount()));
    }

    if ex.is_on() {
        traces.extend(header_traces(&parts, fields, place.first_row));
    }

    let only = parts.len() == 1;
    Ok(Compensation {
        rows,
        traces,
        amount,
        avg_daily: match parts.last() {
            Some(part) => part.average.average().daily,
            None => Amount::ZERO,
        },
        notes: parts.iter().map(|part| part.note(only)).collect(),
        gaps,
        prints,
    })
}

/// Splits the days into the parts and computes the average of each, the part of the payments of
/// 2023 first.
fn averages(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    unused: &UnusedDays<'_>,
    average_field: &str,
) -> Result<Averages> {
    let mut out = Averages::default();
    let (emp, date) = (unused.employee, unused.date);
    let before = earned_before_2024(ctx, unused)?;

    // saturate: without the split no day counts as earned by 31.12.2023
    let before_days = before.map_or(0, |(days, _)| days);

    if let Some((days, cut)) = before {
        // The gaps of this average are warned about by `before_2024_gap_warning`.
        let (average, print) = preview_inputs(ctx, doc, emp, |i| {
            let average = i.order_100_rights_before_2024(ctx, date, cut)?;
            let print = i.base_print(average.average())?;
            Ok((average, print))
        })?;
        out.prints.extend(print);
        out.parts.push(Part {
            days,
            average,
            before_2024: true,
        });
    }

    if unused.days > before_days {
        let (average, print) = preview_inputs(ctx, doc, emp, |i| {
            let average = i.order_100(ctx, date)?;
            let print = i.base_print(average.average())?;
            Ok((average, print))
        })?;
        out.gaps = Some(average.gap_warnings(average_field));
        out.prints.extend(print);
        out.parts.push(Part {
            days: unused.days - before_days,
            average,
            before_2024: false,
        });
    }

    Ok(out)
}

/// The days earned by 31.12.2023 with the last day of that base; `None` if there are none or the
/// norm is not in force.
fn earned_before_2024(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    unused: &UnusedDays<'_>,
) -> Result<Option<(i64, NaiveDate)>> {
    let cut = norms::compensation_base_last_day(ctx, unused.date)?;
    let (Some(rights), Some(cut)) = (unused.rights, cut) else {
        return Ok(None);
    };
    let earned = days_before_2024(
        ctx,
        rights,
        FractionalDays::from(Days::new(unused.days)),
        unused.rounding,
        cut,
    )?;
    // The balance of a year may have a fraction (the days of the earlier program): it is rounded as
    // all the days of the compensation are, by the policy.
    let days = whole_days(round_days(earned, unused.rounding))?.clamp(0, unused.days);
    Ok((days > 0).then_some((days, cut)))
}

/// The traces of the fields of the header: the compensation (the sum of its parts) and the daily
/// average of the last part.
fn header_traces(
    parts: &[Part],
    fields: &FormFields,
    first_row: usize,
) -> Vec<(Subject, Option<Trace>)> {
    let mut traces = Vec::new();
    let mut c = Calc::on();
    let pays: Vec<Val> = match parts {
        [only] => vec![only.pay_t(&mut c, Source::field(fields.days))],
        many => (first_row..)
            .zip(many)
            .map(|(index, part)| part.pay_t(&mut c, row_days(index)))
            .collect(),
    };
    let total = match pays.as_slice() {
        [] => None,
        [only] => Some(only.clone()),
        many => Some(c.sum(many)),
    };
    if let Some(total) = total {
        traces.push((
            Subject::field(fields.compensation),
            c.finish(rule::VACATION_COMPENSATION, &total),
        ));
    }
    if let Some(part) = parts.last() {
        traces.push((
            Subject::field(fields.average),
            part.average.average().shown_trace(),
        ));
    }
    traces
}

/// Warns about months of 2023 with no earnings in the program when part of the days is compensated
/// by the payments of 2023 (абз. 2 п. 2 Порядку № 100). The average of that part is then taken from
/// the salary (п. 4) until the «Початкові дані для середнього заробітку» of 2023 are entered
/// ([`AverageResult::missing`]).
pub fn before_2024_gap_warning(
    ctx: &dyn PostingReads,
    doc: &Document,
    r: Option<&Rights>,
    date: NaiveDate,
    days: i64,
    rounding: VacationDaysRounding,
    field: &str,
) -> Result<Vec<module_sdk_ledger::notice::Notice>> {
    let Some(r) = r else {
        return Ok(Vec::new());
    };
    if days <= 0 {
        return Ok(Vec::new());
    }
    let Some(cut) = norms::compensation_base_last_day(ctx, date)? else {
        return Ok(Vec::new());
    };
    let before = days_before_2024(ctx, r, FractionalDays::from(Days::new(days)), rounding, cut)?;
    if !before.is_positive() {
        return Ok(Vec::new());
    }
    let w = crate::hr::documents::common::average_gap_warning(ctx, doc, field, |i| {
        i.order_100_rights_before_2024(ctx, date, cut)
            .map(|r| r.gap_warnings(field))
    })?;

    // Gaps in the 2023 average keep their own gap code (one rule covers the gaps of an average,
    // `AverageResult::gap_warnings`); the message names the days before 2024.
    crate::payroll::PayrollNotice::kept(w)?
        .into_iter()
        .map(|n| {
            let prefixed = format!(
                "Компенсація днів, набутих до 31.12.2023 (абз. 2 п. 2 Порядку № 100), — з виплат 2023 року: {}",
                n.message()
            );
            crate::payroll::PayrollNotice::of_message(&FieldError {
                message: prefixed,
                ..n.into_field_error()
            })
            .ok_or_else(|| Error::internal("a gap of the average without its code"))
        })
        .collect()
}
