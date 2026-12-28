//! The amount of a salary row typed by hand.
//!
//! The recalculation computes the amount of a salary row from its cells, but an amount the
//! accountant typed stays: the row is marked ([`AccrualLine::amount_manual`]) and its note names
//! both amounts. The mark goes with a change of the row's own cells (days, hours, salary, rate) or
//! with the amount cleared, and the row is computed again. «Заповнити» keeps such a row as any
//! other changed by hand, and [`notices`] says so.

use std::collections::BTreeSet;

use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::trace::Calc;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};

use super::{RowBasis, month_due, salary_row_t};
use crate::domain::text::{OrBlank, fmt_amount};
use crate::hr::{Employee, Timeline};
use crate::payroll::calc::topup::topup_of;
use crate::payroll::calc::{ACCRUAL_DOC, AccrualRow, Env, PayrollDocs, T_ACCRUALS};
use crate::payroll::documents::payroll_accrual::model::AccrualLine;
use crate::payroll::model::catalogs::accrual_kind::{Kinds, Method};
use crate::payroll::registers::payroll_accruals::employee_accrual_facts;
use crate::payroll::rules::notices::PayrollDocNotice as N;

/// The note of a row with a typed amount starts with it and keeps the calculation after
/// [`CALCULATION`].
const TYPED: &str = "Суму введено вручну: ";
const CALCULATION: &str = "; розрахунок: ";

/// The cells the amount of a salary row is computed from.
fn sources() -> [&'static str; 8] {
    let f = AccrualLine::F;
    [
        f.employee.name(),
        f.kind.name(),
        f.days.name(),
        f.short_days.name(),
        f.norm_days.name(),
        f.work_rate.name(),
        f.base.name(),
        f.hours.name(),
    ]
}

/// Marks the salary rows whose amount the accountant typed and takes the mark off the rows whose
/// other cells are changed (`changed`: `accruals[3].amount`).
pub(crate) fn follow_changes(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    changed: &[String],
) -> Result<()> {
    if !changed.iter().any(|c| c.starts_with(T_ACCRUALS)) {
        return Ok(());
    }
    let f = AccrualLine::F;
    let kinds = Kinds::load(ctx)?;
    for (i, row) in doc.rows_mut(T_ACCRUALS).iter_mut().enumerate() {
        let is = |field: &str| {
            changed
                .iter()
                .any(|c| *c == format!("{T_ACCRUALS}[{i}].{field}"))
        };
        let salary = kinds
            .of_row(row)?
            .is_some_and(|k| k.method == Method::Salary);
        let amount = is(f.amount.name());
        let typed = salary && amount && row.read(f.amount)?.is_some_and(|a| !a.is_zero());
        if typed {
            row.write(f.amount_manual, true);
        } else if amount || sources().iter().any(|s| is(s)) {
            unmark(row)?;
        }
    }
    Ok(())
}

/// Writes the amount `computed` from the cells of the row, unless the accountant typed his own:
/// then only the note is written. Returns whether the row got the computed amount.
pub(crate) fn settle(row: &mut Row, computed: Amount) -> Result<bool> {
    let f = AccrualLine::F;
    if let Some(typed) = typed_amount(row)?.filter(|a| *a != computed) {
        let note = calculation_note(row)?;
        row.write(
            f.note,
            format!(
                "{TYPED}{}, за розрахунком {}{CALCULATION}{note}",
                fmt_amount(typed),
                fmt_amount(computed)
            ),
        );
        return Ok(false);
    }

    unmark(row)?;
    row.write(f.amount, computed);
    Ok(true)
}

/// What the salary amounts typed in the posted monthly payrolls of `month` have above the amounts
/// computed from the cells of the same rows, negative when they are below. The calculation of a
/// month is the salary with the top-up to the minimum wage, so the top-up counts too: the one the
/// payroll has and the one the computed amounts would give. The amounts of a first half are not
/// asked: the payroll of the month takes them back whole and accrues the salary itself.
pub(crate) fn above_calculated(
    env: &Env<'_>,
    docs: &PayrollDocs,
    employee: &Id,
    month: Period,
) -> Result<Amount> {
    let mut bases = RowBasis::new(env, month);
    let mut out = Amount::ZERO;
    for id in docs.by_period.get(&month).into_iter().flatten() {
        let doc = env.ctx.document(id)?;
        let (mut above, mut any) = (Amount::ZERO, false);
        let mut rows = Vec::new();
        for (i, row) in doc.rows(T_ACCRUALS).iter().enumerate() {
            let Some(mut r) = AccrualRow::from_row(row, month)?
                .filter(|r| r.employee == *employee && r.action == month)
            else {
                continue;
            };
            let kind = env.kinds.require(&r.kind)?;
            if kind.method == Method::Topup {
                above += r.amount;
                continue;
            }
            if is_typed(row)?
                && let Some(due) = salary_row_t(&mut Calc::off(), row, i, bases.of(row)?)
            {
                above += r.amount - due.amount();
                r.amount = due.amount();
                any = true;
            }
            rows.push((i, r));
        }
        if any {
            out += above - topup_of(env, &rows, *employee, month)?;
        }
    }
    Ok(out)
}

/// The employees with a salary amount typed in the posted monthly payrolls of `month`.
pub(crate) fn employees(env: &Env<'_>, docs: &PayrollDocs, month: Period) -> Result<BTreeSet<Id>> {
    let mut out = BTreeSet::new();
    for id in docs.by_period.get(&month).into_iter().flatten() {
        for row in env.ctx.document(id)?.rows(T_ACCRUALS) {
            if is_typed(row)?
                && let Some(e) = row.read(AccrualLine::F.employee)?
            {
                out.insert(e.id());
            }
        }
    }
    Ok(out)
}

/// The part of a decrease `diff` that is not taken back: what was typed `above`, the whole decrease
/// when it is no larger.
pub(crate) fn kept_of(diff: Amount, above: Amount) -> Amount {
    if diff.is_negative() && above.is_positive() {
        above.min(-diff)
    } else {
        Amount::ZERO
    }
}

/// The kinds whose amounts [`super::MonthDue::accrued`] counts.
fn accrues_salary(method: Method) -> bool {
    matches!(
        method,
        Method::Salary | Method::Topup | Method::Retro | Method::AdvanceOffset
    )
}

/// What a typed amount left with the employee: more is accrued for a past month than is due, and
/// the recalculation does not take it back.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KeptAbove {
    pub employee: Id,
    pub month: Period,
    name: String,
    due: Amount,
    amount: Amount,
}

impl KeptAbove {
    /// Of the employee for the past `month`; `current` are the rows of the payroll being checked,
    /// which is not among `docs`.
    pub(crate) fn of(
        env: &Env<'_>,
        docs: &PayrollDocs,
        employee: &Id,
        month: Period,
        exclude: Option<AnyDocRef>,
        current: &[AccrualRow],
    ) -> Result<Option<Self>> {
        let above = above_calculated(env, docs, employee, month)?;
        if !above.is_positive() {
            return Ok(None);
        }
        let emp = Employee::load(env.ctx, employee)?;
        let tl = Timeline::load(env.ctx, &env.org, &emp)?;
        let facts = employee_accrual_facts(
            env.ctx,
            &env.org,
            emp.reference(),
            MomentBound::end_of_day(dates::OPEN_END),
            exclude,
        )?;
        let m = month_due(env, &emp, &tl, month, &facts, docs)?;
        let now: Amount = current
            .iter()
            .filter(|r| r.employee == *employee && r.action == month)
            .filter(|r| {
                env.kinds
                    .get(&r.kind)
                    .is_some_and(|k| accrues_salary(k.method))
            })
            .map(|r| r.amount)
            .sum();
        let amount = kept_of(m.due() - m.accrued - now, above);
        Ok(amount.is_positive().then(|| KeptAbove {
            employee: *employee,
            month,
            name: emp.name.clone(),
            due: m.due(),
            amount,
        }))
    }

    pub(crate) fn text(&self) -> String {
        format!(
            "{}: за {} нараховано на {} більше за належні {} — суму окладу введено вручну понад розрахункову. Програма цього не знімає і з зарплати наступних місяців не утримує (ст. 127 КЗпП). Якщо сума помилкова, вирішіть з працівником, як її повернути",
            self.name,
            self.month.label_ua(),
            fmt_amount(self.amount),
            fmt_amount(self.due),
        )
    }
}

/// Says of each typed amount that the row stays as entered, with both amounts; an amount below the
/// computed one is less than the pay due for the time worked (КЗпП ст. 94).
pub(crate) fn notices(env: &Env<'_>, doc: &Document, p: Period) -> Result<Vec<Notice>> {
    let f = AccrualLine::F;
    let mut bases = RowBasis::new(env, p);
    let mut out = Vec::new();
    for (i, row) in doc.rows(T_ACCRUALS).iter().enumerate() {
        let Some(typed) = typed_amount(row)? else {
            continue;
        };
        let basis = bases.of(row)?;
        let Some(due) = salary_row_t(&mut Calc::off(), row, i, basis) else {
            continue;
        };
        let due = due.amount();
        if typed == due {
            continue;
        }
        let name = match row.read(f.employee)? {
            Some(e) => env
                .ctx
                .catalog_item_opt(&e.id())?
                .map(|c| c.name)
                .or_blank(),
            None => String::new(),
        };
        let monthly = doc.doc_type == ACCRUAL_DOC;
        let (code, text) = both_amounts(&name, typed, due, monthly);
        out.push(Notice::on(
            code,
            FieldError::new(format!("{T_ACCRUALS}[{i}].{}", f.amount.name()), text),
        ));
    }
    Ok(out)
}

/// What is said of the `typed` amount of the employee `name` next to the computed `due`. The next
/// payroll adds what a `monthly` one is short of ([`crate::payroll::calc::retro`]).
fn both_amounts(name: &str, typed: Amount, due: Amount, monthly: bool) -> (N, String) {
    let amounts = format!(
        "{name}: суму окладу введено вручну — {}, за розрахунком — {}",
        fmt_amount(typed),
        fmt_amount(due)
    );
    if typed < due {
        let next = if monthly {
            " Різницю донарахує зарплата наступного місяця."
        } else {
            ""
        };
        let text = format!(
            "{amounts}, на {} менше за належну за відпрацьований час.{next} Перевірте суму; щоб повернути розрахункову, очистьте клітинку «Сума». «Заповнити» цього рядка не змінює",
            fmt_amount(due - typed)
        );
        (N::SalaryAmountBelowDue, text)
    } else {
        let text = format!(
            "{amounts}. «Заповнити» цього рядка не змінює; щоб повернути розрахункову суму, очистьте клітинку «Сума»"
        );
        (N::SalaryAmountTyped, text)
    }
}

/// Whether any amount of the document is typed: only then the data of the month are read.
pub(crate) fn has_typed(doc: &Document) -> Result<bool> {
    for row in doc.rows(T_ACCRUALS) {
        if is_typed(row)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_typed(row: &Row) -> Result<bool> {
    Ok(row.read(AccrualLine::F.amount_manual)? == Some(true))
}

/// The amount the accountant typed.
fn typed_amount(row: &Row) -> Result<Option<Amount>> {
    if is_typed(row)? {
        row.read(AccrualLine::F.amount)
    } else {
        Ok(None)
    }
}

fn unmark(row: &mut Row) -> Result<()> {
    let f = AccrualLine::F;
    if row.read(f.amount_manual)?.is_some() {
        row.write_opt(f.amount_manual, None);
        let note = calculation_note(row)?;
        row.write(f.note, note);
    }
    Ok(())
}

/// The note of the calculation without what [`settle`] put before it.
fn calculation_note(row: &Row) -> Result<String> {
    let Some(note) = row.read(AccrualLine::F.note)? else {
        return Ok(String::new());
    };
    Ok(match note.strip_prefix(TYPED) {
        Some(rest) => match rest.split_once(CALCULATION) {
            Some((_, calculation)) => calculation.to_string(),
            None => String::new(),
        },
        None => note,
    })
}

#[cfg(test)]
mod tests {
    use super::kept_of;
    use module_sdk_ledger::prelude::Amount;
    use rust_decimal_macros::dec;

    #[test]
    fn a_decrease_keeps_only_what_was_typed_above() {
        let kept = |diff, above| kept_of(Amount::new(diff), Amount::new(above));
        // 19 800 − 24 000 = −4 200, of it 2 000 typed above 22 000
        assert_eq!(kept(dec!(-4200), dec!(2000)), Amount::new(dec!(2000)));
        assert_eq!(kept(dec!(-2000), dec!(2000)), Amount::new(dec!(2000)));
        // raised to 23 000: 1 000 of the typed is still above
        assert_eq!(kept(dec!(-1000), dec!(2000)), Amount::new(dec!(1000)));
        assert_eq!(kept(dec!(1000), dec!(2000)), Amount::ZERO);
        // typed below the calculated amount
        assert_eq!(kept(dec!(-7000), dec!(-3000)), Amount::ZERO);
    }
}
