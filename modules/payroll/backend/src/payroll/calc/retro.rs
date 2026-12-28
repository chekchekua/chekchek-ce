//! Step 2 of the month: the retroactive recalculation of the previous 12 months that already have a
//! posted payroll. The difference between what is due under the current personnel data and what was
//! accrued is accrued now, with the period of action in the past.
//! [`super::indexation::retro_indexation_rows_t`] recalculates the indexation of those months.

use module_sdk_ledger::kernel::trace::{Calc, DocRef, Source, Val, Value};
use module_sdk_ledger::prelude::*;

use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::hr::Timeline;
use crate::payroll::calc::salary::{MonthDue, RowTraces, calc_of, month_due_t, typed_amount};
use crate::payroll::calc::{AccrualRow, Env, PayrollDocs};
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, Method, kind_codes};
use crate::payroll::registers::payroll_accruals::{ACCRUALS, AccrualFact};

/// What the document being filled adds to the wage of a past month that is compared with the minimum
/// wage.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Added {
    /// All its rows: those of the accountant, the regular allowances, the extra pays.
    pub total: Amount,
    /// The rows the accountant entered (the difference for a lower-paid work).
    pub by_hand: Amount,
}

/// The rows of the recalculation of past months with, when `on`, the trace of each amount
/// (`payroll.retro_recalc`: `salary + topup − accrued`). `pending` is what the rows of this
/// document for a past month add to the wage compared with the minimum wage (the difference for a
/// lower-paid work lowers the top-up of its month).
///
/// The difference of a month is split by its cause, each part a separate row. Each absence document
/// posted after the payroll of the month (a vacation, a sick leave … entered late) gives a row
/// whose source is that document (`payroll.retro_recalc_absence`): what the month accrued for its
/// days, on the salary it was accrued on. The rest (a back-dated salary order, a corrected error)
/// is the row without a source, for the days worked. When the absences are the only cause, the
/// salary is the same and their row is the due with the absence less the due without it. Annex Д1 shows a decrease by its cause ([`crate::payroll::regforms::tax_calc`]): a
/// negative row only for the time of a vacation, a sickness or a maternity leave (Порядок № 4, Д1),
/// otherwise КТН 3.
///
/// What the accountant typed above the calculated salary of a month
/// ([`typed_amount::above_calculated`]) is not taken back from the wage of a later month (ст. 127
/// КЗпП): the rows are the due of now less the due the month was calculated with, both for the
/// absences and for the rest. The typed sum is not the pay of a day, so no share of it goes with the
/// days of an absence.
pub(crate) fn retro_rows(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    (facts, docs): (&[AccrualFact], &PayrollDocs),
    pending: &dyn Fn(Period) -> Added,
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let recalc_kind = env.kinds.by_code(kind_codes::RECALC)?;
    let depth = env.policy(p)?.retro_months()?;
    let mut out = Vec::new();
    for a in p.add_months(-depth).through(p.prev()) {
        if !docs.by_period.contains_key(&a) {
            continue;
        }
        let m = month_due_t(env, emp, tl, a, (facts, docs), pending(a).total, on)?;
        if !m.has_salary && (m.accrued.is_zero() || is_piece_month(env, facts, a)) {
            continue;
        }
        if m.due() == m.accrued {
            continue;
        }
        let (base, steps) = causes(env, emp, tl, a, (facts, docs), pending(a).total, on, &m)?;
        let above = typed_amount::kept_of(
            base.due() - m.accrued,
            typed_amount::above_calculated(env, docs, &emp.id, a)?,
        );
        let month = RetroMonth {
            env,
            emp,
            kind: recalc_kind,
            a,
            m: &m,
            above,
            on,
        };

        // The absences are the only cause: a row by each, the due with it less the due before it.
        if !steps.is_empty() && base.due() == m.accrued - above {
            let mut before = &base;
            for (doc, with) in &steps {
                out.extend(month.absence_row(doc, with, before)?);
                before = with;
            }
            continue;
        }
        // Two causes: the accrued for the days of each absence, and the rest of the difference for
        // the days worked.
        let mut absences = Vec::new();
        let mut worked = base.worked;
        for (doc, with) in &steps {
            absences.extend(month.accrued_days_row(
                doc,
                worked.saturating_sub(with.worked),
                base.worked,
            )?);
            worked = with.worked;
        }
        let of_absences: Amount = absences.iter().map(|(r, _)| r.amount).sum();
        out.extend(month.personnel_row(-of_absences, &pending(a))?);
        out.extend(absences);
    }
    Ok(out)
}

/// Whether the posted payrolls accrued piece-rate pay for month `a` and no salary: the top-up of a
/// piece worker stands on the time and the orders of its own payroll, and a recalculation by the
/// salary would take it back whole.
pub(crate) fn is_piece_month(env: &Env<'_>, facts: &[AccrualFact], a: Period) -> bool {
    let has = |method: Method| {
        facts
            .iter()
            .any(|f| f.action == a && env.kinds.get(&f.kind).is_some_and(|k| k.method == method))
    };
    has(Method::PieceWork) && !has(Method::Salary)
}

/// The recalculation of a past month `a` of an employee.
struct RetroMonth<'a> {
    env: &'a Env<'a>,
    emp: &'a Employee,
    kind: &'a AccrualKind,
    a: Period,
    m: &'a MonthDue,
    /// What the employee still has of the salary typed above the calculated one.
    above: Amount,
    on: bool,
}

impl RetroMonth<'_> {
    fn new_row(&self, amount: Amount) -> AccrualRow {
        let mut row = AccrualRow::new(self.emp.reference(), self.kind.reference(), self.a, amount);
        row.from = Some(self.a.first_day());
        row.to = Some(self.a.last_day());
        row.days = i64::from(self.m.worked);
        row.norm_days = Some(self.m.norm);
        row.base = Some(self.m.last_salary);
        row
    }

    /// The records of the posted documents for the month.
    fn recorded(&self) -> Source {
        let docs = self.m.accrued_by.iter().filter_map(|id| {
            self.env
                .ctx
                .document(id)
                // saturate: the source of a trace (an explanation, not a value): what cannot be read names no source
                .ok()
                .map(|d| DocRef::new(d.id, d.doc_type, d.number, d.date).version(d.version))
        });
        Source::register(ACCRUALS)
            .filter("employee", self.emp.id)
            .filter("actionPeriod", self.a)
            .documents(docs)
    }

    /// What the posted documents accrued for the month.
    fn accrued_t(&self, c: &mut Calc) -> Val {
        c.amount("accrued", self.m.accrued, || self.recorded())
    }

    /// The part of the personnel data, for the days worked: the due less the accrued without
    /// `of_absences`, what was accrued for the days of the late absences (their own rows). A
    /// decrease leaves the employee what was typed above the calculated salary.
    fn personnel_row(
        &self,
        of_absences: Amount,
        added: &Added,
    ) -> Result<Option<(AccrualRow, RowTraces)>> {
        let mut c = calc_of(self.on);
        let due_v = due_t(&mut c, self.m, ["salary", "topup"]);
        let accrued = self.accrued_t(&mut c);
        let kept = if of_absences.is_zero() {
            accrued
        } else {
            let days = c.amount("lateAbsences", of_absences, || self.recorded());
            c.sub(&accrued, &days)
        };
        let diff_v = c.sub(&due_v, &kept);
        let above = typed_amount::kept_of(diff_v.amount(), self.above);
        let diff_v = if above.is_zero() {
            diff_v
        } else {
            let above = c.amount("typedAbove", above, || self.recorded());
            c.add(&diff_v, &above)
        };
        let diff = diff_v.amount();
        if diff.is_zero() {
            return Ok(None);
        }
        let mut row = self.new_row(diff);
        row.note = self.personnel_note(of_absences, above, added);
        let traces = c
            .finish(crate::payroll::explain::salary::RETRO_RECALC, &diff_v)
            .into_iter()
            .map(|t| ("amount", t))
            .collect();
        Ok(Some((row, traces)))
    }

    fn personnel_note(&self, of_absences: Amount, above: Amount, added: &Added) -> String {
        let (a, m) = (self.a, self.m);
        let due = m.due();
        let mut note = if m.topup.is_zero() {
            format!(
                "Перерахунок за {}: належить {}, нараховано {}",
                a.label_ua(),
                fmt_amount(due),
                fmt_amount(m.accrued)
            )
        } else {
            format!(
                "Перерахунок за {}: належить {} (оклад {} + доплата до мінімальної зарплати {}), нараховано {}",
                a.label_ua(),
                fmt_amount(due),
                fmt_amount(m.salary),
                fmt_amount(m.topup),
                fmt_amount(m.accrued)
            )
        };

        if !of_absences.is_zero() {
            note = format!(
                "{note}, з них {} — за дні відсутностей, внесених після розрахунку зарплати за цей місяць (їх перерахунок — окремими рядками)",
                fmt_amount(of_absences)
            );
        }
        if above.is_positive() {
            note = format!(
                "{note}; {} введено вручну понад розрахункову суму окладу — їх не знято",
                fmt_amount(above)
            );
        }
        if added.total.is_positive() {
            // Why the top-up of the month falls.
            note = format!(
                "{note}; до заробітної плати для порівняння з мінімальною зарплатою додано {} цього документа (ст. 3-1 Закону «Про оплату праці»)",
                fmt_amount(added.total)
            );
            // Even with what was added the month stays below the minimum wage, so the top-up
            // absorbs it. A difference for a lower-paid work entered net of the top-up would
            // leave the worker below the previous average earnings that ст. 114 КЗпП
            // guarantees, so the note says so.
            if added.by_hand.is_positive() && m.topup.is_positive() {
                note = format!(
                    "{note}. Увага: і з цією сумою заробітна плата за {} нижча за мінімальну — доплата до мінімальної зарплати лишається {}. Різницю за нижчеоплачувану роботу (ст. 114 КЗпП) вводять повністю — попередній середній заробіток мінус фактичний, без доплати до мінімальної зарплати: її програма перераховує сама",
                    a.label_ua(),
                    fmt_amount(m.topup)
                );
            }
        }
        note
    }

    /// The row of a late absence `doc` of a month with another cause: what the month accrued for its
    /// `lost` days of the `recorded` ones, on the salary it was accrued on, without what was typed
    /// above that salary.
    fn accrued_days_row(
        &self,
        doc: &Id,
        lost: u32,
        recorded: u32,
    ) -> Result<Option<(AccrualRow, RowTraces)>> {
        let mut c = calc_of(self.on);
        let mut accrued = self.accrued_t(&mut c);
        if self.above.is_positive() {
            let above = c.amount("typedAbove", self.above, || self.recorded());
            accrued = c.sub(&accrued, &above);
        }
        let lost_v = c.days("absentDays", i64::from(lost), || self.recorded());
        let recorded_v = c.days("recordedDays", i64::from(recorded), || self.recorded());
        let share = c.mul(&accrued, &lost_v);
        let Some(share) = c.div(&share, &recorded_v) else {
            return Ok(None);
        };
        let share = c.money(&share);
        let diff_v = c.neg(&share);
        if diff_v.is_zero() {
            return Ok(None);
        }
        let mut row = self.new_row(diff_v.amount());
        row.source = Some(*doc);
        row.note = self.accrued_days_note(doc, lost, recorded)?;
        let traces = c
            .finish(
                crate::payroll::explain::salary::RETRO_RECALC_ABSENCE,
                &diff_v,
            )
            .into_iter()
            .map(|t| ("amount", t))
            .collect();
        Ok(Some((row, traces)))
    }

    fn accrued_days_note(&self, doc: &Id, lost: u32, recorded: u32) -> Result<String> {
        let above = if self.above.is_positive() {
            format!(
                " (без {}, введених вручну понад розрахункову суму окладу)",
                fmt_amount(self.above)
            )
        } else {
            String::new()
        };
        Ok(format!(
            "Перерахунок за {} через «{}», проведений після розрахунку зарплати за цей місяць: нараховано {}{above} за {recorded} роб. дн., з них {lost} дн. відсутності",
            self.a.label_ua(),
            self.title(doc)?,
            fmt_amount(self.m.accrued - self.above),
        ))
    }

    fn title(&self, doc: &Id) -> Result<String> {
        Ok(self
            .env
            .ctx
            .document_title(doc)?
            // saturate: a text: an absent title or note shows empty
            .unwrap_or_else(|| "документ відсутності".to_string()))
    }

    /// The row of a late absence `doc`, the only cause: the due with it less the due before it.
    fn absence_row(
        &self,
        doc: &Id,
        with: &MonthDue,
        before: &MonthDue,
    ) -> Result<Option<(AccrualRow, RowTraces)>> {
        let mut c = calc_of(self.on);
        let due_v = due_t(&mut c, with, ["salary", "topup"]);
        let before_v = due_t(&mut c, before, ["salaryBefore", "topupBefore"]);
        let diff_v = c.sub(&due_v, &before_v);
        let diff = diff_v.amount();
        if diff.is_zero() {
            return Ok(None);
        }
        let mut row = self.new_row(diff);
        row.source = Some(*doc);
        let title = self.title(doc)?;
        row.note = format!(
            "Перерахунок за {} через «{title}», проведений після розрахунку зарплати за цей місяць: належить {} замість {}",
            self.a.label_ua(),
            fmt_amount(due_v.amount()),
            fmt_amount(before_v.amount())
        );
        let traces = c
            .finish(
                crate::payroll::explain::salary::RETRO_RECALC_ABSENCE,
                &diff_v,
            )
            .into_iter()
            .map(|t| ("amount", t))
            .collect();
        Ok(Some((row, traces)))
    }
}

/// The due of a cause: the salary and the top-up to the minimum wage, under the names of the trace.
fn due_t(c: &mut Calc, of: &MonthDue, [salary, topup]: [&'static str; 2]) -> Val {
    let salary = c.child(salary, of.salary_trace.clone(), Value::money(of.salary));
    if of.topup.is_zero() {
        salary
    } else {
        let topup = c.child(topup, of.topup_trace.clone(), Value::money(of.topup));
        c.add(&salary, &topup)
    }
}

/// The causes of the difference of month `a`, by document: the due of the month without the
/// absences the posted payroll of the month did not know about (the late ones), and the due after
/// adding each of them in turn (in the order of the timeline). An absence is late if the recorded
/// time did not subtract it, whatever the date of the document: an order of 25.09 on a leave of
/// 29–30.09 posted after the payroll of September is late. The absences of the month are tried one
/// by one (those after the payroll in the timeline first, then the latest), and one is late when
/// without it the worked days rise and stay within the recorded ones; the late ones together must
/// give back the recorded days. There is no split (only the due of the month itself and no steps)
/// when the recorded worked time did not change, or when no set of absences gives it back (a
/// timesheet, a hire date). Such a change is not a recalculation «у зв'язку з відпусткою,
/// тимчасовою непрацездатністю, … вагітністю та пологами», which the Порядок allows to be negative.
#[expect(
    clippy::too_many_arguments,
    reason = "the inputs of `month_due_t` and its result for the month"
)]
fn causes(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    a: Period,
    (facts, docs): (&[AccrualFact], &PayrollDocs),
    pending: Amount,
    on: bool,
    m: &MonthDue,
) -> Result<(MonthDue, Vec<(Id, MonthDue)>)> {
    let whole = || Ok((m.clone(), Vec::new()));
    let Some((known, accrued_at)) = recorded_time(env, emp, a, facts, docs)? else {
        return whole();
    };
    if known == m.worked {
        return whole();
    }
    let mut tried: Vec<(bool, Moment, Id)> = Vec::new();
    for x in env
        .absences(&emp.id)?
        .of(&emp.id)
        .filter(|x| x.from <= a.last_day() && a.first_day() <= x.to)
    {
        if tried.iter().any(|(_, _, d)| *d == x.doc) {
            continue;
        }
        let at = env.ctx.document(&x.doc)?.moment();
        tried.push((at > accrued_at, at, x.doc));
    }

    // After the payroll of the month first, then the latest.
    tried.sort_by_key(|x| std::cmp::Reverse((x.0, x.1)));
    let mut late: Vec<(Moment, Id)> = Vec::new();
    let mut worked = m.worked;
    for (_, at, id) in tried {
        let mut without: Vec<Id> = late.iter().map(|(_, d)| *d).collect();
        without.push(id);
        let w = env
            .without_absences(&without, || {
                month_due_t(env, emp, tl, a, (facts, docs), pending, false)
            })?
            .worked;
        if worked < w && w <= known {
            late.push((at, id));
            worked = w;
        }
        if worked == known {
            break;
        }
    }
    if worked != known {
        return whole();
    }
    late.sort();
    let ids: Vec<Id> = late.iter().map(|(_, d)| *d).collect();
    let due_without = |k: usize| {
        env.without_absences(&ids[k..], || {
            month_due_t(env, emp, tl, a, (facts, docs), pending, on)
        })
    };
    let base = due_without(0)?;
    if base.worked != known {
        return whole();
    }
    let mut steps = Vec::new();
    for (k, id) in ids.iter().enumerate() {
        let with = if k + 1 == ids.len() {
            m.clone()
        } else {
            due_without(k + 1)?
        };
        steps.push((*id, with));
    }
    Ok((base, steps))
}

/// The worked days of month `a` that the posted payroll recorded for the employee, and the moment
/// of the latest document that accrued it. The days come from the recalculation in the latest such
/// document after the payroll of the month (its rows carry the worked days of the month at that
/// time), else from the days of the salary rows of the month. `None` if no salary of the month was
/// accrued.
fn recorded_time(
    env: &Env<'_>,
    emp: &Employee,
    a: Period,
    facts: &[AccrualFact],
    docs: &PayrollDocs,
) -> Result<Option<(u32, Moment)>> {
    let mut salary_days: i64 = 0;
    let mut salary_at: Option<Moment> = None;
    let mut retro: Option<(Moment, i64)> = None;
    let mut moments: std::collections::BTreeMap<Id, Moment> = std::collections::BTreeMap::new();
    for f in facts
        .iter()
        .filter(|f| f.employee == emp.id && f.action == a && docs.ids.contains(&f.recorder))
    {
        let k = env.kinds.require(&f.kind)?;
        let at = match moments.get(&f.recorder) {
            Some(at) => *at,
            None => {
                let at = env.ctx.document(&f.recorder)?.moment();
                moments.insert(f.recorder, at);
                at
            }
        };
        match k.method {
            Method::Salary => {
                salary_days += f.days;
                // Keeps the latest of the salary documents (`None` is less than any moment).
                salary_at = salary_at.max(Some(at));
            }
            Method::Retro if retro.is_none_or(|(r, _)| at > r) => {
                retro = Some((at, f.days));
            }
            Method::Retro
            | Method::Vacation
            | Method::SickEmployer
            | Method::SickPfu
            | Method::Compensation
            | Method::Topup
            | Method::Benefit
            | Method::AdvanceOffset
            | Method::Indexation
            | Method::Maternity
            | Method::Gph
            | Method::Overtime
            | Method::Night
            | Method::Evening
            | Method::Weekend
            | Method::Allowance
            | Method::PieceWork
            | Method::AverageOther
            | Method::Severance
            | Method::Idle
            | Method::Manual
            | Method::DelayCompensation
            | Method::ForcedAbsence
            | Method::LowerPaidDifference => {}
        }
    }

    let (days, at) = match (retro, salary_at) {
        (Some((at, days)), _) => (days, at),
        (None, Some(at)) => (salary_days, at),
        (None, None) => return Ok(None),
    };
    let worked = u32::try_from(days.max(0)).map_err(|e| {
        Error::internal(format!(
            "відпрацьовані дні місяця {} ({days}): {e}",
            a.label_ua()
        ))
    })?;
    Ok(Some((worked, at)))
}
