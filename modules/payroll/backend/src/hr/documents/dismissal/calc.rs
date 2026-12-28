//! The calculation of a dismissal: the compensation for the unused vacation (rule
//! `payroll.vacation_compensation`) and the severance pay (ст. 44 КЗпП, rule `payroll.severance`),
//! with their withholdings, traces and the calculation stamp.

use chrono::NaiveDate;
use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::kernel::Days as DayCount;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::FractionalDays;
use module_sdk_ledger::kernel::trace::{Calc, Source, Trace};
use module_sdk_ledger::norms::keys;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};

use super::model::{DismissalBasis, DismissalHeader};
use super::{days_rounding, norms, proposed_days, rights, unused_days};
use crate::domain::average_stamp::{self, CalcWarnings};
use crate::domain::text::{fmt_amount, fmt_date, fmt_exact};
use crate::hr::documents::average_check;
use crate::hr::documents::common::{load_employee_opt, preview_inputs, put_withholdings};
use crate::hr::documents::vacation_compensation::calc::{
    FormFields, RowsPlace, UnusedDays, compensate,
};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::queries::employment::Timeline;
use crate::hr::queries::vacation_rights::{Rights, YearBalance, rights as vacation_rights, whole};
use crate::payroll::explain_average as rule;
use crate::payroll::interim;
use crate::payroll::{AccrualRow, Kinds, Rates, T_ACCRUALS, kind_codes};

/// The fill of the form ([`engine::DocumentType::fill`]) and the computation the check of a posted
/// document repeats (`average_check`): one body over the bounded reads.
pub(crate) fn compute(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    // A decided overpayment keeps the sums.
    if average_check::fill_decided(ctx, doc, |c| compute(ctx, c))?.is_some() {
        return Ok(());
    }

    fill_compensated_days(ctx, doc)?;
    let severance = propose_severance(ctx, doc)?;
    let basis_in_force = basis_in_force(ctx, doc)?;
    clear_calculated(doc);

    let f = DismissalHeader::F;
    let (Some(employee), Some(date)) = (
        load_employee_opt(ctx, doc)?,
        doc.header.read(f.dismissal_date)?,
    ) else {
        return Ok(());
    };
    let days = unused_days(doc)?;
    let months = doc.header.read_or_default(f.severance_months)?;

    // A severance in average monthly earnings is requested (ст. 44 КЗпП).
    let by_months = months > Exact::ZERO;

    let mut pay = FinalPay::new(ctx, &employee, date)?;
    pay.trace_months_minimum(doc)?;
    pay.add_month_pay(doc)?;
    if days > 0 {
        pay.add_compensation(doc, days)?;
    }
    if let Some(norms::SeveranceRow {
        kind: norms::SeveranceKind::MinWages,
        value,
        basis,
    }) = severance
    {
        pay.add_severance_in_min_wages(doc, value, basis)?;
    } else if by_months && basis_in_force {
        pay.add_severance_in_average_months(doc, months)?;
    }
    if pay.rows.is_empty() {
        return Ok(());
    }

    pay.write(doc)?;
    pay.stamp(doc, days, by_months)
}

/// Proposes the days of the balance. The compensated days follow them (ст. 83 КЗпП, ст. 24 Закону
/// «Про відпустки»: compensation for all unused days); the default 0 would leave the compensation
/// empty until the accountant retyped the balance. A value the accountant typed (other than the
/// previous proposal) stays.
fn fill_compensated_days(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
) -> Result<()> {
    let f = DismissalHeader::F;
    let before = proposed_days(ctx, doc)?;
    rights::propose_dismissal_days(ctx, doc)?;

    if let Some(now) = proposed_days(ctx, doc)? {
        let typed = doc.header.read(f.unused_vacation_days)?.map(DayCount::get);
        // No value yet, or the previous proposal untouched.
        let follows = match (typed, before) {
            (None, _) => true,
            (Some(t), Some(b)) => t == b,
            (Some(_), None) => false,
        };
        if follows {
            doc.header.write(f.unused_vacation_days, DayCount::new(now));
        }
    }
    Ok(())
}

/// Whether the basis exists in law on the dismissal date (a blank basis or date is not judged).
fn basis_in_force(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    let f = DismissalHeader::F;
    Ok(
        match (
            doc.header.read(f.basis_code)?,
            doc.header.read(f.dismissal_date)?,
        ) {
            (Some(basis), Some(date)) => norms::basis_not_in_force(ctx, basis, date)?.is_none(),
            _ => true,
        },
    )
}

/// The calculated fields and tables are calculated anew. A fill that computes no average leaves no
/// calculation stamp.
fn clear_calculated(doc: &mut Document) {
    let f = DismissalHeader::F;
    doc.header.unset(f.month_pay);
    doc.header.unset(f.severance_min_wages);
    doc.header.unset(f.min_wage);
    doc.header.unset(f.avg_daily);
    doc.header.unset(f.compensation);
    doc.header.unset(f.avg_monthly);
    doc.header.unset(f.severance);
    doc.header.unset(f.pdfo);
    doc.header.unset(f.military_levy);
    doc.header.unset(f.to_pay);
    doc.header.unset(f.calculation);
    interim::clear(doc);
    average_stamp::clear(doc);
}

/// The severance for the basis on the dismissal date (the norm `hr.severance_minimums`): `None`
/// without a basis, a date or a severance. Its minimum in average monthly earnings goes to
/// `severanceMonthsMin` and is proposed in `severanceMonths` while that field holds the previous
/// proposal or nothing (a number the accountant typed stays: ст. 44 sets only the minimum).
fn propose_severance(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
) -> Result<Option<norms::SeveranceRow>> {
    let f = DismissalHeader::F;
    let before = doc.header.read(f.severance_months_min)?;
    let row = match (
        doc.header.read(f.basis_code)?,
        doc.header.read(f.dismissal_date)?,
    ) {
        // A basis that did not exist in law on the date gets no severance; the invariant reports
        // its error (the averages of a date before the norms are not computed).
        (Some(basis), Some(date)) if norms::basis_not_in_force(ctx, basis, date)?.is_none() => {
            norms::severance_of(ctx, basis, date)?
        }
        _ => None,
    };
    let minimum = match row {
        Some(norms::SeveranceRow {
            kind: norms::SeveranceKind::AvgMonthsMin,
            value,
            ..
        }) => Some(value),
        Some(norms::SeveranceRow {
            kind: norms::SeveranceKind::MinWages,
            ..
        })
        | None => None,
    };
    let typed = doc.header.read(f.severance_months)?;
    let follows = match (typed, before) {
        (None, _) => true,
        (Some(t), Some(b)) => t == Exact::new(Decimal::from(b)),
        (Some(_), None) => false,
    };
    if follows {
        match minimum {
            Some(m) => doc
                .header
                .write(f.severance_months, Exact::new(Decimal::from(m))),
            None => doc.header.unset(f.severance_months),
        }
    }
    match minimum {
        Some(m) => doc.header.write(f.severance_months_min, i64::from(m)),
        None => doc.header.unset(f.severance_months_min),
    }

    Ok(row)
}

/// The accruals of the dismissal while they are collected: the rows, the text of the calculation,
/// the traces to put once the rows are written, and what the calculation stamp keeps (the gaps of
/// the averages and the fingerprints of their bases).
struct FinalPay<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    employee: &'a Employee,
    date: NaiveDate,
    kinds: Kinds,
    rows: Vec<AccrualRow>,
    notes: Vec<String>,
    traces: Vec<(Subject, Option<Trace>)>,
    daily_gaps: Option<Vec<FieldError>>,
    monthly_gaps: Option<Vec<FieldError>>,
    prints: Vec<serde_json::Value>,
}

impl<'a> FinalPay<'a> {
    fn new(
        ctx: &'a dyn module_sdk_ledger::BoundedReads,
        employee: &'a Employee,
        date: NaiveDate,
    ) -> Result<Self> {
        Ok(FinalPay {
            ctx,
            employee,
            date,
            kinds: Kinds::load(ctx)?,
            rows: Vec::new(),
            notes: Vec::new(),
            traces: Vec::new(),
            daily_gaps: None,
            monthly_gaps: None,
            prints: Vec::new(),
        })
    }

    /// The minimum of the basis: the number ст. 44 КЗпП writes («тримісячного», «шестимісячний»),
    /// read from the norm `hr.severance_minimums`.
    fn trace_months_minimum(&mut self, doc: &Document) -> Result<()> {
        let field = DismissalHeader::F.severance_months_min;
        if self.ctx.explain().is_on()
            && let Some(minimum) = doc.header.read(field)?
        {
            let mut c = Calc::on();
            let v = c.coef(field.name(), minimum.into(), || Source::Constant);
            self.traces
                .push((Subject::field(field.name()), c.finish(rule::SEVERANCE, &v)));
        }
        Ok(())
    }

    /// The pay for the days of the month up to the last working day, when the order accrues it
    /// ([`crate::payroll::final_month`]). It comes first, so its rows are complete (with the
    /// indexation and the top-up to the minimum wage) before the other rows get their places.
    fn add_month_pay(&mut self, doc: &mut Document) -> Result<()> {
        let f = DismissalHeader::F;
        // The storno of the vacation pay is limited by the wages of the whole month (ч. 1 ст. 128
        // КЗпП), so the payroll of the month accrues that month. The payroll of the dates before its
        // norms is not computed: those settlements are opening balances (`super::month_pay_notice`).
        if !doc.header.read_or_default(f.accrue_salary)?
            || DismissalHeader::reverses_advance_vacation(&doc.header)?
            || !Rates::computed_on(self.ctx, self.date)?
        {
            return Ok(());
        }
        let month = crate::payroll::final_month(self.ctx, doc, self.employee, self.date)?;
        if month.rows.is_empty() {
            return Ok(());
        }
        let total: Amount = month.rows.iter().map(|r| r.amount).sum();
        doc.header.write(f.month_pay, total);

        if self.ctx.explain().is_on() {
            let mut c = Calc::on();
            let rows: Vec<_> = month
                .rows
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    c.amount("row", r.amount, || {
                        Source::field(format!("{T_ACCRUALS}/{i}/amount"))
                    })
                })
                .collect();
            let sum = c.sum(&rows);
            let trace = c.finish(crate::payroll::FINAL_MONTH_PAY, &sum);
            self.traces
                .push((Subject::field(f.month_pay.name()), trace));
        }

        self.notes.push(format!(
            "зарплата за {} до {} включно {}",
            Period::of(self.date).label_ua(),
            fmt_date(self.date),
            fmt_amount(total)
        ));
        self.rows.extend(month.rows);
        self.traces.extend(month.traces);
        Ok(())
    }

    /// The compensation for the unused vacation, a calculation shared with «Компенсація відпустки»:
    /// since 12.09.2023 the days earned by 31.12.2023 are computed from the payments of 2023, in a
    /// separate row (абз. 2 п. 2 Порядку № 100).
    fn add_compensation(&mut self, doc: &mut Document, days: i64) -> Result<()> {
        let f = DismissalHeader::F;
        let kind = self.kinds.by_code(kind_codes::VACATION_COMPENSATION)?.id;
        let rights = rights_at_dismissal(self.ctx, doc, self.employee, self.date)?;
        let c = compensate(
            self.ctx,
            doc,
            &UnusedDays {
                employee: self.employee,
                rights: rights.as_ref(),
                date: self.date,
                days,
                rounding: days_rounding(self.ctx, doc)?,
            },
            &FormFields {
                days: f.unused_vacation_days.name(),
                compensation: f.compensation.name(),
                average: f.avg_daily.name(),
            },
            &RowsPlace {
                first_row: self.rows.len(),
                kind,
            },
        )?;

        // Перелік № 146, п. 12 пп. 2: the compensation is outside the alimony base, except for a
        // vacation not used over several (working) years.
        let years = rights
            .as_ref()
            // saturate: without the balances the days are of one working year
            .map_or(1, |r| compensated_work_years(r, days));
        for mut row in c.rows {
            if years > 1 {
                row.alimony_base = Some(true);
                row.note = row.note.replacen(
                    " невикористаної відпустки",
                    &format!(
                        " невикористаної відпустки за {years} робочі роки (входить у базу аліментів)"
                    ),
                    1,
                );
            }
            if let Some(percent) = row.percent.filter(|_| self.ctx.explain().is_on()) {
                let mut c = Calc::on();
                let v = c.percent("wholePercent", percent.value(), || Source::Constant);
                self.traces.push((
                    Subject::cell(T_ACCRUALS, self.rows.len(), "percent"),
                    c.finish(rule::VACATION_COMPENSATION, &v),
                ));
            }
            self.rows.push(row);
        }

        doc.header.write(f.avg_daily, c.avg_daily);
        doc.header.write(f.compensation, c.amount);
        self.traces.extend(c.traces);
        self.notes.extend(c.notes);
        self.daily_gaps = c.gaps;
        self.prints.extend(c.prints);
        Ok(())
    }

    /// The severance of `number` minimum wages. ст. 44 КЗпП: for п. 3 ст. 36 it is «у розмірі двох
    /// мінімальних заробітних плат», the ones in force on the day of dismissal (ч. 1 ст. 116 КЗпП:
    /// the day of the payment).
    fn add_severance_in_min_wages(
        &mut self,
        doc: &mut Document,
        number: u32,
        basis: DismissalBasis,
    ) -> Result<()> {
        let f = DismissalHeader::F;
        let key = keys::MIN_WAGE;
        let min_wage = key.on(self.ctx, self.date)?;
        let source = match key.version(self.ctx, self.date)? {
            Some((_, v)) => Source::norm(key.code(), v.valid_from, v.legal_ref),
            None => Source::Input,
        };

        let mut c = Calc::on();
        let wage = c.amount("minWage", min_wage, || source.clone());

        // The number from the row of the norm `hr.severance_minimums`, kept in its field.
        let times = c.coef(f.severance_min_wages.name(), number.into(), || {
            Source::field(f.severance_min_wages.name())
        });
        let product = c.mul(&wage, &times);
        let severance = c.money(&product);
        let amount = severance.amount();
        self.trace_severance(c.finish(rule::SEVERANCE, &severance));
        self.trace_min_wages(min_wage, source, number);

        let mut row = self.severance_row(amount)?;
        row.base = Some(min_wage);
        row.note = format!(
            "Вихідна допомога ({}): {} × мінімальна заробітна плата {}",
            basis.article(),
            number,
            fmt_amount(min_wage)
        );
        self.rows.push(row);

        doc.header.write(f.severance_min_wages, i64::from(number));
        doc.header.write(f.min_wage, min_wage);
        doc.header.write(f.severance, amount);
        self.notes.push(format!(
            "вихідна допомога {} × {} = {} (мінімальна заробітна плата на {}, ст. 44 КЗпП)",
            fmt_amount(min_wage),
            number,
            fmt_amount(amount),
            fmt_date(self.date)
        ));
        Ok(())
    }

    /// The severance of `months` average monthly earnings (ст. 44 КЗпП; Порядок № 100, п. 2, 8):
    /// `round2(monthly × months)`, the average monthly earnings nested in its trace.
    fn add_severance_in_average_months(&mut self, doc: &mut Document, months: Exact) -> Result<()> {
        let f = DismissalHeader::F;

        // The kind comes first: without it nothing is computed.
        self.kinds.by_code(kind_codes::SEVERANCE)?;
        let (ctx, date) = (self.ctx, self.date);

        // The gaps are the warnings of the document (`average_gap_warning`), which the calculation
        // stamp keeps with the fingerprint of the base.
        let (result, monthly, print) = preview_inputs(ctx, doc, self.employee, |i| {
            let (result, monthly) = i.order_100_other(ctx, date)?;
            let print = i.base_print(result.average())?;
            Ok((result, monthly, print))
        })?;
        self.monthly_gaps = Some(result.gap_warnings(f.avg_monthly.name()));
        self.prints.extend(print);
        let average = result.average();

        let mut c = Calc::on();
        let mut nested = c.nested();
        let earnings = average.monthly_t(&mut nested);
        let earnings = c.child(
            "monthly",
            nested.finish(average.rule(), &earnings),
            &earnings,
        );
        let times = c.coef(f.severance_months.name(), months.decimal(), || {
            Source::field(f.severance_months.name())
        });
        let product = c.mul(&earnings, &times);
        let severance = c.money(&product);
        let amount = severance.amount();
        let trace = c.finish(rule::SEVERANCE, &severance);
        let shown = trace.as_ref().map(rule::severance_line);
        if ctx.explain().is_on() {
            self.traces.push((
                Subject::field(f.avg_monthly.name()),
                average.monthly_trace(),
            ));
        }
        self.trace_severance(trace);

        let mut row = self.severance_row(amount)?;
        row.base = Some(monthly);
        row.note = format!(
            "Вихідна допомога: {} середнього місячного заробітку {}; {}",
            months.decimal().normalize(),
            fmt_amount(monthly),
            average.explain()
        );
        self.rows.push(row);

        doc.header.write(f.avg_monthly, monthly);
        doc.header.write(f.severance, amount);

        // Shows the unrounded average monthly earnings, so that the product gives the sum.
        let (monthly, months, amount) = match shown {
            Some(line) => line,
            None => (monthly.decimal(), months.decimal(), amount),
        };
        self.notes.push(format!(
            "вихідна допомога {} × {} = {}",
            fmt_exact(monthly),
            months.normalize(),
            fmt_amount(amount)
        ));
        Ok(())
    }

    /// A row of the severance accrued in the month of the dismissal.
    fn severance_row(&self, amount: Amount) -> Result<AccrualRow> {
        let kind = self.kinds.by_code(kind_codes::SEVERANCE)?;
        let mut row = AccrualRow::new(
            self.employee.reference(),
            kind.reference(),
            Period::of(self.date),
            amount,
        );
        row.to = Some(self.date);
        Ok(row)
    }

    /// The trace of the severance on its field and on the amount of the row to be added.
    fn trace_severance(&mut self, trace: Option<Trace>) {
        if self.ctx.explain().is_on() {
            let field = DismissalHeader::F.severance.name();
            self.traces.push((Subject::field(field), trace.clone()));
            self.traces
                .push((Subject::cell(T_ACCRUALS, self.rows.len(), "amount"), trace));
        }
    }

    /// The minimum wage of the dismissal date and the number ст. 44 КЗпП writes («двох»).
    fn trace_min_wages(&mut self, min_wage: Amount, source: Source, number: u32) {
        if !self.ctx.explain().is_on() {
            return;
        }
        let f = DismissalHeader::F;
        let mut c = Calc::on();
        let wage = c.amount("minWage", min_wage, || source);
        self.traces.push((
            Subject::field(f.min_wage.name()),
            c.finish(rule::SEVERANCE, &wage),
        ));

        let mut c = Calc::on();
        let times = c.coef(f.severance_min_wages.name(), number.into(), || {
            Source::Constant
        });
        self.traces.push((
            Subject::field(f.severance_min_wages.name()),
            c.finish(rule::SEVERANCE, &times),
        ));
    }

    /// Writes the rows with their withholdings, the text of the calculation and the traces.
    fn write(&mut self, doc: &mut Document) -> Result<()> {
        // The order that pays the month to its last day recalculates the taxes of the month too.
        // With a storno of the vacation pay granted in advance, the payroll of the month does both.
        if crate::hr::accrues_month_pay(doc)?
            && !DismissalHeader::reverses_advance_vacation(&doc.header)?
        {
            interim::retax_last(self.ctx, doc, &self.rows, self.employee)?;
        } else {
            interim::retax(self.ctx, doc, &self.rows)?;
        }
        put_withholdings(doc);
        doc.header
            .write(DismissalHeader::F.calculation, self.notes.join("; "));
        let ex = self.ctx.explain();
        for (subject, trace) in self.traces.drain(..) {
            ex.put(subject, trace);
        }
        Ok(())
    }

    /// The last write of the fill, so the stamp covers the filled document. It is written only if
    /// the fill computed every average that the open document warns by: the 12 months for the
    /// compensation (unused days) and the 2 months for the severance in average monthly earnings.
    fn stamp(self, doc: &mut Document, days: i64, by_months: bool) -> Result<()> {
        if (days > 0 && self.daily_gaps.is_none()) || (by_months && self.monthly_gaps.is_none()) {
            return Ok(());
        }
        average_stamp::put(
            doc,
            self.prints,
            CalcWarnings {
                base: self.daily_gaps.into_iter().flatten().collect(),
                sums: self.monthly_gaps.into_iter().flatten().collect(),
                ..Default::default()
            },
        )
    }
}

/// The vacation rights of the employee on the last working day, read without this order; `None` if
/// the employee does not work on that day.
pub(super) fn rights_at_dismissal(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: &Employee,
    date: NaiveDate,
) -> Result<Option<Rights>> {
    let this = Some(AnyDocRef(doc.id));
    let tl = Timeline::load_excluding(ctx, &doc.org, emp, this)?;
    if !tl.is_employed_on(date) {
        return Ok(None);
    }
    vacation_rights(ctx, &doc.org, emp, &tl, date, this).map(Some)
}

/// The number of working years whose unused days a dismissal compensates. The days are taken from
/// the balances of the working years in order (FIFO, as the posting of the dismissal does,
/// [`rights::post_dismissal`]); at least 1.
fn compensated_work_years(rights: &Rights, days: i64) -> usize {
    let positive = |y: &YearBalance| -> FractionalDays {
        y.kinds.iter().map(|k| k.balance.positive_part()).sum()
    };
    let mut left = whole(days);
    let mut years = 0;
    for y in rights.working_years() {
        if !left.is_positive() {
            break;
        }
        // The days of ст. 19 of the calendar years that start in the working year count with it, as
        // they did while the leave was granted for a working year.
        let balance: FractionalDays = positive(y)
            + rights
                .children_years()
                .filter(|c| y.from <= c.from && c.from <= y.to)
                .map(positive)
                .sum::<FractionalDays>();
        if balance.is_positive() {
            years += 1;
            left -= balance.min_of(left);
        }
    }
    years.max(1)
}
