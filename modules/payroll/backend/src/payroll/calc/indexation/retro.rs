//! The recalculation of the indexation of past months ([`retro_indexation_rows_t`]).

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Trace, Val};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::{
    due_at_rate_t, indexed_facts, suspended, trip_contract_share, trip_worked_t, work_rate_of,
};
use crate::hr::{Employee, EmploymentType, Timeline};
use crate::payroll::calc::retro::is_piece_month;
use crate::payroll::calc::salary::salary_calc;
use crate::payroll::calc::{AccrualRow, Env, PayrollDocs};
use crate::payroll::documents::average_payment;
use crate::payroll::domain::rules::indexation::index_reasons as r;
use crate::payroll::domain::rules::taxes::non_negative_t;
use crate::payroll::explain::indexation as rule;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, kind_codes};
use crate::payroll::registers::payroll_accruals::{ACCRUALS, AccrualFact, employee_months_facts};

/// A row of the indexation recalculation with the traces of its fields.
pub(crate) type FilledRow = (AccrualRow, Vec<(&'static str, Trace)>);

/// Recalculates the indexation of past months. A back-dated order can change the base month of a
/// month already paid: a salary raise makes its month the base month (п. 5 Порядку № 1078), so the
/// indexation accrued for that month and the next ones is no longer due. For every month within the
/// retro depth that has a posted payroll, the indexation due under the current personnel data (that
/// month's salary under the current terms plus its other indexed accruals) is compared with the
/// indexation accrued for it. The difference is accrued now with the period of action in the past.
///
/// When `on`, the rows also get traces (the explanation of the filled values, origin `FILL`). Each
/// row's field `amount`, under rule `payroll.indexation`, is `due − accrued`: the indexation due
/// for the past month is the nested trace `due` (its base month, the CPI, the subsistence minimum),
/// and the accrued amount comes from the register `payroll.accruals`.
#[expect(
    clippy::too_many_arguments,
    reason = "the separate inputs of one step, grouping them is a separate refactor"
)]
pub(crate) fn retro_indexation_rows_t(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    facts: &crate::payroll::calc::History,
    docs: &PayrollDocs,
    bound: MomentBound,
    exclude: Option<module_sdk_ledger::typed::AnyDocRef>,
    on: bool,
) -> Result<Vec<FilledRow>> {
    let kind = env.kinds.by_code(kind_codes::INDEXATION)?;
    let salary_kind = env.kinds.by_code(kind_codes::SALARY)?;
    let trip_kind = env.kinds.by_code(kind_codes::BUSINESS_TRIP_CONTRACT)?.id;
    let depth = env.policy(p)?.retro_months()?;
    // п. 7 Порядку № 1078: an internal combined job is indexed within the subsistence minimum left
    // after the wages of the main place of work. The rule is the same as for the month itself
    // ([`crate::payroll::calc::indexation::rebuild`]), recalculated with the current personnel
    // data.
    let main = main_job(env, emp, p, depth, bound, exclude)?;
    let retro = Retro {
        env,
        emp,
        tl,
        facts,
        docs,
        main,
        on,
        kind,
        salary_kind,
        trip_kind,
    };
    let mut out = Vec::new();
    for a in p.add_months(-depth).through(p.prev()) {
        // A month in which indexation is suspended has nothing to recalculate.
        if !docs.by_period.contains_key(&a) || suspended(env.ctx, a)? {
            continue;
        }
        if let Some(row) = retro.month_row(a)? {
            out.push(row);
        }
    }
    Ok(out)
}

/// The main place of work of an internal combined job.
fn main_job(
    env: &Env<'_>,
    emp: &Employee,
    p: Period,
    depth: i32,
    bound: MomentBound,
    exclude: Option<module_sdk_ledger::typed::AnyDocRef>,
) -> Result<Option<MainJob>> {
    Ok(match (emp.employment, emp.main_record) {
        (EmploymentType::InternalCombo, Some(id)) => {
            let m = Employee::load(env.ctx, &id)?;
            let mtl = Timeline::load(env.ctx, &env.org, &m)?;
            // Only the months of the recalculation, which `indexed_facts` reads.
            let months: Vec<Period> = p.add_months(-depth).through(p.prev()).collect();
            let all_kinds = env.kinds.ids_where(|_| true);
            let mfacts = employee_months_facts(
                env.ctx,
                &env.org,
                Ref::new(id),
                &months,
                &all_kinds,
                bound,
                exclude,
            )?;
            Some((m, mtl, mfacts))
        }
        _ => None,
    })
}

/// The main place of work: the record, its terms and the accruals of the recalculated months.
type MainJob = (Employee, Timeline, Vec<AccrualFact>);

/// The recalculation of the indexation of an employee's past months.
struct Retro<'a> {
    env: &'a Env<'a>,
    emp: &'a Employee,
    tl: &'a Timeline,
    facts: &'a crate::payroll::calc::History,
    docs: &'a PayrollDocs,
    /// The main place of work of an internal combined job.
    main: Option<MainJob>,
    on: bool,
    kind: &'a AccrualKind,
    salary_kind: &'a AccrualKind,
    trip_kind: Id,
}

/// The data of a past month under the current terms.
struct PastMonth {
    salary: Amount,
    other_income: Amount,
    /// The income of the main place of work in the month.
    main_income: Amount,
    /// The share of the time worked, the business trips paid by the contract included.
    share: Exact,
    trip_days: i64,
    rate: Exact,
}

/// The accruals of `who` for the month `a` in the register.
fn registered(who: Id, a: Period) -> impl Fn() -> Source {
    move || {
        Source::register(ACCRUALS)
            .filter("employee", who)
            .filter("actionPeriod", a)
    }
}

impl Retro<'_> {
    /// The difference between the indexation due for the past month `a` and the accrued one.
    fn month_row(&self, a: Period) -> Result<Option<FilledRow>> {
        let (env, emp, tl) = (self.env, self.emp, self.tl);
        let (accrued, other_income) = indexed_facts(env, self.facts.moves(), self.docs, a);
        let calc = salary_calc(env, self.salary_kind.id, emp, tl, a)?;
        // The days of a business trip of month `a` paid by the contract are worked, as in the month
        // itself.
        let trips: Vec<AccrualRow> = average_payment::payroll_rows(env, emp, tl, a, self.facts)?
            .into_iter()
            .filter(|r| r.kind == self.trip_kind)
            .collect();
        let (trip_share, trip_days) = trip_contract_share(env, emp, tl, a, &trips)?;
        let salary = if self.salary_kind.indexation_base {
            calc.total
        } else {
            Amount::ZERO
        };

        // A piece worker without a salary has his time in no row of the salary: it is the time his
        // own payroll put on the piece-rate row.
        let piece = calc.rows.is_empty() && is_piece_month(env, self.facts.moves(), a);
        let (share, rate) = match calc.unpaid_time() {
            Some(time) if piece => time,
            _ => (calc.share, Exact::new(work_rate_of(&calc.rows))),
        };
        let past = PastMonth {
            salary,
            other_income,
            main_income: self.main_income(a)?,
            share: share + Exact::new(trip_share),
            trip_days,
            rate,
        };
        let mut c = if self.on { Calc::on() } else { Calc::off() };

        // The indexation due for month `a` under the current data is a separate calculation.
        let mut n = c.nested();
        let due = self.due_t(&mut n, a, &past)?;
        let (due_v, base) = match due {
            Some((v, base)) => {
                let trace = n.finish(rule::INDEXATION, &v);
                let amount = v.amount();
                (c.child("due", trace, amount), base)
            }
            None => (c.amount("due", Amount::ZERO, Source::Constant), a),
        };

        let accrued_v = c.amount("accrued", accrued, || {
            registered(emp.id, a)().filter("kind", kind_codes::INDEXATION)
        });
        let diff_v = c.sub(&due_v, &accrued_v);
        let diff = diff_v.amount();
        if diff.is_zero() {
            return Ok(None);
        }
        let due_amount = due_v.amount();
        c.note(|| {
            Reason::new(r::INDEX_RECALC_PAST_MONTH)
                .param("month", a)
                .param("baseMonth", base)
                .param("due", due_amount)
                .param("accrued", accrued)
        });

        let mut row = AccrualRow::new(emp.reference(), self.kind.reference(), a, diff);
        row.from = Some(a.first_day());
        row.to = Some(a.last_day());
        row.note = rule::recalc_note(a, due_amount, base, accrued);
        let mut traces = Vec::new();
        traces.extend(c.finish(rule::INDEXATION, &diff_v).map(|t| ("amount", t)));
        Ok(Some((row, traces)))
    }

    /// The income of the main place of work of an internal combined job in the month `a`.
    fn main_income(&self, a: Period) -> Result<Amount> {
        let env = self.env;
        match &self.main {
            Some((m, mtl, mfacts)) => {
                let (_, other) = indexed_facts(env, mfacts, self.docs, a);
                Ok(other
                    + if self.salary_kind.indexation_base {
                        salary_calc(env, self.salary_kind.id, m, mtl, a)?.total
                    } else {
                        Amount::ZERO
                    })
            }
            None => Ok(Amount::ZERO),
        }
    }

    /// The indexation due for the month `a` and its base month.
    fn due_t(&self, n: &mut Calc, a: Period, past: &PastMonth) -> Result<Option<(Val, Period)>> {
        let (env, emp) = (self.env, self.emp);
        let salary_v = n.amount("salary", past.salary, Source::Input);
        let other_v = n.amount("otherIncome", past.other_income, registered(emp.id, a));
        let income = if past.other_income.is_zero() {
            salary_v
        } else if past.salary.is_zero() {
            other_v
        } else {
            n.add(&other_v, &salary_v)
        };
        Ok(if income.is_positive() {
            // The idle time of the month is not worked, as in the month itself.
            let share = n.coef("timeShare", past.share.decimal(), Source::Input);
            let share = trip_worked_t(n, share, past.trip_days);
            let rate = n.coef("workRate", past.rate.decimal(), Source::Input);
            // Without a main record the rows of the main income are the employee's own.
            let main_id = match &self.main {
                Some((m, _, _)) => m.id,
                None => emp.id,
            };
            let main_v = n.amount("mainIncome", past.main_income, registered(main_id, a));
            due_at_rate_t(
                n,
                env.ctx,
                &env.org,
                emp,
                a,
                &income,
                &share,
                &rate,
                env.policy(a)?.indexation_partial_month,
                &main_v,
            )?
            .map(|d| (non_negative_t(n, &d.amount), d.base_month))
        } else {
            None
        })
    }
}
