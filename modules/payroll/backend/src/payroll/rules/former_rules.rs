//! The notices of the closing about the payrolls calculated by the rules of an earlier release
//! ([`crate::model::changed_rules`]):
//!
//! * the payrolls of the months closed or reported before the update keep their sums, so the notice
//!   names what was withheld in excess;
//! * the payroll of the open month saved before the update is posted again as it is
//!   ([`crate::payroll::documents::payroll_accrual::stored_taxes`]), so the notice names the
//!   difference and asks to calculate it again; the same for the separate payments of the month.
//!
//! The program computes the taxes of such a payroll by the former and by the changed rules on the
//! same data. Only the payrolls with an employee the rule concerns are computed.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, fixed_through};
use module_sdk_ledger::typed::TypedRow;

use crate::domain::text::fmt_amount;
use crate::hr::{Employee, PersonInfo};
use crate::model::changed_rules::{PSP_CHILDREN_SUM, WRIT_PROTECTED_INCOME};
use crate::payroll::calc::deductions::protected::Protected;
use crate::payroll::calc::deductions::{DeductionLine, active_orders, compute_interim_by};
use crate::payroll::calc::final_month::title_of;
use crate::payroll::calc::taxes::compute_taxes;
use crate::payroll::calc::{Env, PayrollDocs, RulesOf, T_DEDUCTIONS, T_TAXES, accrual_rows};
use crate::payroll::documents::deduction_order::DeductionMethod;
use crate::payroll::documents::interim::{self, InterimDoc};
use crate::payroll::documents::payroll_accrual::model::TaxLine;
use crate::payroll::rules::notices::PayrollClosingNotice as N;

/// The employees named in a notice; the rest is told by the total.
const NAMED: usize = 10;

/// The notices of the closing of month `p`.
pub(crate) fn notices(env: &Env<'_>, docs: &PayrollDocs, p: Period) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    let changes = Changes {
        env,
        docs,
        by_children: with_both_grounds(env)?,
    };

    let mut tax = Excess::default();
    if !changes.by_children.is_empty() {
        for month in fixed_months(env, docs, &PSP_CHILDREN_SUM, p)? {
            for c in changes.of_month(month, RulesOf::Changed)? {
                tax.add(&c.name, month, c.pdfo.excess());
            }
        }
    }
    if let Some((total, named)) = tax.told() {
        out.push(Notice::new(
            N::PspChildrenSumEarlier,
            format!(
                "У місяцях, закритих або поданих у звітності до оновлення програми, з працівників утримано зайвий ПДФО {total}: пільгу на дитину з інвалідністю не додано до пільги на інших дітей ({named}). Проводок цих місяців програма не змінює. Зайвий ПДФО за рік роботодавець зобов'язаний перерахувати під час нарахування зарплати за грудень того самого року, а звільненому — під час остаточного розрахунку (пп. 169.4.2 ПКУ); якщо цього не зроблено, він має право перерахувати податок за будь-який період (пп. 169.4.3). Програма такого перерахунку ще не проводить: зарплата грудня цих сум не поверне. Не вводьте їх операцією за рахунком 641: вона розійдеться з 4ДФ, і податковий розрахунок не вивантажиться. Збережіть перелік сум для перерахунку",
            ),
        ));
    }

    let mut levied = Excess::default();
    for month in fixed_months(env, docs, &WRIT_PROTECTED_INCOME, p)? {
        for c in changes.of_month(month, RulesOf::Changed)? {
            levied.add(&c.name, month, c.deductions.excess());
        }
    }
    if let Some((total, named)) = levied.told() {
        out.push(Notice::new(
            N::WritFromProtectedIncomeEarlier,
            format!(
                "У місяцях, закритих до оновлення програми, з вихідної допомоги, допомоги по вагітності та пологах чи іншої виплати, на яку стягнення не звертають (ст. 73 Закону № 1404-VIII), утримано {total} ({named}). Проводок цих місяців програма не змінює. Якщо суму ще не перераховано стягувачеві, введіть у цьому місяці «Операцію» Дт 661 Кт рахунка утримання (685, 375, 372) на неї зі знаком «мінус» і виплатіть її працівникові. Залишку боргу за листом операція не змінює: якщо в листі вказано загальну суму боргу, програма припинить утримання раніше на повернену суму, тож після останнього утримання введіть на неї нове «Утримання з працівника». Якщо перераховано, повідомте виконавця і працівника: повернення вирішує виконавець",
            ),
        ));
    }

    let separate = changes.of_separate_payments(p)?;
    if !separate.is_empty() {
        out.push(Notice::new(
            N::SeparatePaymentByFormerRules,
            format!(
                "Окремі виплати за {} проведено за попереднім правилом: утримано з вихідної допомоги, допомоги по вагітності та пологах чи іншої виплати, на яку стягнення не звертають (ст. 73 Закону № 1404-VIII): {}. Перерахуйте цей документ, запишіть і проведіть його, потім перерахуйте «Нарахування зарплати» місяця і виплатіть працівникові різницю. Якщо утримане вже перераховано стягувачеві, повідомте виконавця: повернення вирішує він",
                p.label_ua(),
                shortened(separate),
            ),
        ));
    }

    let mut named = Vec::new();
    for c in changes.of_open(p)? {
        let mut sums = Vec::new();
        for (what, change) in [("ПДФО", &c.pdfo), ("утримання", &c.deductions)] {
            if change.is_changed() {
                sums.push(format!(
                    "{what} {}, належить {}",
                    fmt_amount(change.was),
                    fmt_amount(change.due)
                ));
            }
        }
        named.push(format!("{} — {}", c.name, sums.join(", ")));
    }
    if !named.is_empty() {
        out.push(Notice::new(
            N::PayrollByFormerRules,
            format!(
                "Утримання в зарплаті за {} відрізняються від належних: {}. «Нарахування зарплати» проведено до оновлення програми або до зміни в картці. Перерахуйте «Нарахування зарплати» («Заповнити» у формі або повторний розрахунок зарплати), запишіть і проведіть його",
                p.label_ua(),
                shortened(named),
            ),
        ));
    }
    Ok(out)
}

/// The names of the employees whose person card has the benefits for the children and for a child
/// with a disability.
fn with_both_grounds(env: &Env<'_>) -> Result<BTreeMap<Id, String>> {
    let mut out = BTreeMap::new();
    for emp in env.persons.values().flatten().filter(|e| e.is_main()) {
        if PersonInfo::of(env.ctx, emp)?.has_both_children_grounds() {
            out.insert(emp.id, emp.name.clone());
        }
    }
    Ok(out)
}

/// The months before `p` with a payroll that keep the former `rule`; none in the closing of such a
/// month.
fn fixed_months(
    env: &Env<'_>,
    docs: &PayrollDocs,
    rule: &ChangedRule,
    p: Period,
) -> Result<Vec<Period>> {
    let Some(last) = fixed_through(env.ctx, &env.org, rule)? else {
        return Ok(Vec::new());
    };
    if p.last_day() <= last {
        return Ok(Vec::new());
    }
    Ok(docs
        .by_period
        .keys()
        .copied()
        .filter(|m| m.last_day() <= last)
        .collect())
}

/// A sum of an employee in a payroll: by the former rules and by the changed ones.
#[derive(Default)]
struct Change {
    was: Amount,
    due: Amount,
}

impl Change {
    fn is_changed(&self) -> bool {
        self.was != self.due
    }

    fn excess(&self) -> Amount {
        (self.was - self.due).max_of(Amount::ZERO)
    }
}

/// What the changed rules change for an employee in the payroll of a month.
struct Changed {
    name: String,
    /// The payroll itself withholds another sum, not only the separate payments.
    in_payroll: bool,
    pdfo: Change,
    /// The deductions of the month: those of the payroll and of the separate payments.
    deductions: Change,
}

/// What a separate payment withheld under an order above the changed rule.
struct SeparateExcess {
    document: Id,
    employee: Id,
    order: Id,
    sum: Amount,
}

struct Changes<'a> {
    env: &'a Env<'a>,
    docs: &'a PayrollDocs,
    /// The names of the employees whose person card has the benefits for the children and for a
    /// child with a disability.
    by_children: BTreeMap<Id, String>,
}

impl Changes<'_> {
    /// The changes of the open month `p`: by the rules that act in it.
    fn of_open(&self, p: Period) -> Result<Vec<Changed>> {
        let mut out = self.of_month(p, RulesOf::Books)?;
        out.retain(|c| c.in_payroll);
        Ok(out)
    }

    /// The employees whose stored withholdings in the payroll of `month` are those of the former
    /// rules and differ from those of `rules`.
    fn of_month(&self, month: Period, rules: RulesOf) -> Result<Vec<Changed>> {
        let env = self.env;
        let mut out = Vec::new();
        for id in self.docs.by_period.get(&month).into_iter().flatten() {
            let doc = env.ctx.document(id)?;
            let who = self.concerned(&doc, month)?;
            if who.is_empty() {
                continue;
            }
            let stored = stored(&doc)?;
            let of = |rules| env.with_rules(rules, || compute_taxes(env, &doc, month));
            let (former, changed) = (of(RulesOf::Former)?, of(rules)?);
            for (was, due) in former.employees.iter().zip(&changed.employees) {
                let Some(name) = who.get(&was.employee) else {
                    continue;
                };
                if stored.get(&was.employee) != Some(&(was.pdfo, was.deductions)) {
                    continue;
                }
                let changed = Changed {
                    name: name.clone(),
                    in_payroll: (was.pdfo, was.deductions) != (due.pdfo, due.deductions),
                    pdfo: Change {
                        was: was.pdfo,
                        due: due.pdfo,
                    },
                    deductions: Change {
                        was: withheld_in_month(&former.deductions, was.employee),
                        due: due_in_month(&changed.deductions, was.employee),
                    },
                };
                if changed.pdfo.is_changed() || changed.deductions.is_changed() {
                    out.push(changed);
                }
            }
        }
        Ok(out)
    }

    /// What the separate payments of the open month `p` (a dismissal, a vacation) posted before the
    /// update withheld in excess from the income of ст. 73, by document and employee.
    fn of_separate_payments(&self, p: Period) -> Result<Vec<String>> {
        let env = self.env;
        if !env.acts(&WRIT_PROTECTED_INCOME, p)? {
            return Ok(Vec::new());
        }
        let mut excess = Vec::new();
        for d in interim::load_month(env.ctx, &env.org, p)? {
            if !d.deductions.is_empty() {
                excess.extend(self.excess_of(&d)?);
            }
        }
        if excess.is_empty() {
            return Ok(Vec::new());
        }

        let mut covered = self.covered_by_payroll(p, &excess)?;
        let mut out = Vec::new();
        for x in excess {
            let mut left = x.sum;
            if let Some(by_payroll) = covered.get_mut(&x.order) {
                let part = left.min_of(*by_payroll);
                *by_payroll -= part;
                left -= part;
            }
            if left.is_positive() {
                out.push(format!(
                    "{}, {} — зайве {}",
                    title_of(env, &x.document)?,
                    Employee::load(env.ctx, &x.employee)?.name,
                    fmt_amount(left)
                ));
            }
        }
        Ok(out)
    }

    /// The excess of a separate payment by order, when its stored deductions are those of the former
    /// rule.
    fn excess_of(&self, d: &InterimDoc) -> Result<Vec<SeparateExcess>> {
        let env = self.env;
        let doc = env.ctx.document(&d.id)?;
        let rates = interim::rates_of(env.ctx, &doc)?;
        let by = |protects| {
            compute_interim_by(
                env.ctx,
                &doc,
                &env.kinds,
                &rates,
                (&d.rows, &d.taxes),
                protects,
            )
        };
        let (former, changed) = (by(false)?, by(true)?);
        let mut out = Vec::new();
        for line in &d.deductions {
            let withheld = |lines: &[DeductionLine]| -> Amount {
                lines
                    .iter()
                    .filter(|l| l.order == line.order)
                    .map(|l| l.withheld)
                    .sum()
            };
            let due = withheld(&changed);
            if line.withheld == withheld(&former) && line.withheld > due {
                out.push(SeparateExcess {
                    document: d.id,
                    employee: line.employee,
                    order: line.order,
                    sum: line.withheld - due,
                });
            }
        }
        Ok(out)
    }

    /// The part of the `excess` by order that the payroll of the month makes up for: an order in a
    /// share or a percent of the income is due for the month, and the payroll withholds only the
    /// rest of it.
    fn covered_by_payroll(
        &self,
        p: Period,
        excess: &[SeparateExcess],
    ) -> Result<BTreeMap<Id, Amount>> {
        let env = self.env;
        let employees: Vec<Id> = excess.iter().map(|x| x.employee).collect();
        let of_income: BTreeSet<Id> = active_orders(env.ctx, &env.org, &employees, p)?
            .iter()
            .filter(|o| matches!(o.method, DeductionMethod::Share | DeductionMethod::Percent))
            .map(|o| o.id)
            .collect();
        let mut out = BTreeMap::new();
        for id in self.docs.by_period.get(&p).into_iter().flatten() {
            let payroll = compute_taxes(env, &env.ctx.document(id)?, p)?;
            for line in payroll.deductions {
                if !of_income.contains(&line.order) {
                    continue;
                }
                let over = (line.interim_withheld - line.due - line.carried).max_of(Amount::ZERO);
                let of_order: Amount = excess
                    .iter()
                    .filter(|x| x.order == line.order)
                    .map(|x| x.sum)
                    .sum();
                out.insert(line.order, (of_order - over).max_of(Amount::ZERO));
            }
        }
        Ok(out)
    }

    /// The employees of the payroll `doc` a changed rule may concern, with their names: those with
    /// both grounds of the benefit, and those with a deduction and a protected income.
    fn concerned(&self, doc: &Document, month: Period) -> Result<BTreeMap<Id, String>> {
        let env = self.env;
        let mut out = BTreeMap::new();
        for row in doc.rows(T_TAXES) {
            if let Some(emp) = row.read(TaxLine::F.employee)?
                && let Some(name) = self.by_children.get(&emp.id())
            {
                out.insert(emp.id(), name.clone());
            }
        }
        let mut with_deductions = BTreeSet::new();
        for row in doc.rows(T_DEDUCTIONS) {
            with_deductions.extend(DeductionLine::from_row(row)?.map(|l| l.employee));
        }
        if with_deductions.is_empty() {
            return Ok(out);
        }
        let mut rows = accrual_rows(doc, month)?;
        for d in interim::load_month(env.ctx, &env.org, month)? {
            rows.extend(d.rows);
        }
        for employee in with_deductions {
            let protected = Protected::of(env.ctx, &env.kinds, &rows, employee)?;
            if protected.all.is_positive() {
                out.insert(employee, Employee::load(env.ctx, &employee)?.name);
            }
        }
        Ok(out)
    }
}

/// The income tax and the deductions stored in the payroll, by employee.
fn stored(doc: &Document) -> Result<BTreeMap<Id, (Amount, Amount)>> {
    let f = TaxLine::F;
    let mut out = BTreeMap::new();
    for row in doc.rows(T_TAXES) {
        if let Some(employee) = row.read(f.employee)? {
            out.insert(
                employee.id(),
                (
                    row.read_or_default(f.pdfo)?,
                    row.read_or_default(f.deductions)?,
                ),
            );
        }
    }
    Ok(out)
}

/// What the payroll and the separate payments of the month withheld from an employee.
fn withheld_in_month(lines: &[DeductionLine], employee: Id) -> Amount {
    lines
        .iter()
        .filter(|l| l.employee == employee)
        .map(|l| l.withheld + l.interim_withheld)
        .sum()
}

/// What had to be withheld from an employee in the month: where the separate payments took more
/// than the amount due, the amount due.
fn due_in_month(lines: &[DeductionLine], employee: Id) -> Amount {
    lines
        .iter()
        .filter(|l| l.employee == employee)
        .map(|l| l.withheld + l.interim_withheld.min_of(l.due + l.carried))
        .sum()
}

/// The sums withheld in excess by employee.
#[derive(Default)]
struct Excess {
    total: Amount,
    by_name: BTreeMap<String, (Amount, Vec<Period>)>,
}

impl Excess {
    fn add(&mut self, name: &str, month: Period, sum: Amount) {
        if sum.is_zero() {
            return;
        }
        self.total += sum;
        let of = self.by_name.entry(name.to_string()).or_default();
        of.0 += sum;
        of.1.push(month);
    }

    /// The total and the list of the employees; `None` without an excess.
    fn told(&self) -> Option<(String, String)> {
        if self.by_name.is_empty() {
            return None;
        }
        let named = self
            .by_name
            .iter()
            .map(|(name, (sum, months))| {
                let months: Vec<String> = months.iter().map(|m| m.label_ua()).collect();
                format!("{name} — {} за {}", fmt_amount(*sum), months.join(", "))
            })
            .collect();
        Some((fmt_amount(self.total), shortened(named)))
    }
}

/// The first names of the list and the number of the others.
pub(crate) fn shortened(mut named: Vec<String>) -> String {
    if named.len() > NAMED {
        let rest = named.len() - NAMED;
        named.truncate(NAMED);
        named.push(format!("ще {rest}"));
    }
    named.join("; ")
}
