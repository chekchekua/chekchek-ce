//! What the documents entered after the payroll of their month ask the accountant to decide: the
//! texts of the notices of the payroll, of the dismissal and of the step «Перевірка зарплати».
//!
//! * the idle time of a timesheet — the salary of its days is already accrued, the program does not
//!   take it back by itself ([`crate::payroll::calc::late_idle`]);
//! * the dismissal of an employee with days of a vacation granted in advance — the vacation pay is
//!   reversed by the payroll of the month of the dismissal calculated again; the payment of its
//!   wages stays;
//! * the per diem above the norm of an advance report — the next payroll accrues the income; when
//!   the income in fact arose in the month of the report, the payroll of that month is calculated
//!   again;
//! * the salary typed above the calculated one — the recalculation leaves it with the employee
//!   ([`KeptAbove`]); told by the payroll of the next month and by every one that recalculates the
//!   month;
//! * the bonus of an order whose person has got a civil-law or a gig contract since — the payroll
//!   has no such person, the act of the work accrues the sum;
//! * the piece-rate pay for a past month by a rate set later
//!   ([`crate::payroll::documents::piece_work::past_work`]).

use std::collections::BTreeSet;

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyDocRef;

use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::payroll::calc::late::Late;
use crate::payroll::calc::late_idle::IdleOverpayment;
use crate::payroll::calc::salary::typed_amount::{self, KeptAbove};
use crate::payroll::calc::{
    AccrualRow, Env, PayrollDocs, T_ACCRUALS, accrual_rows, vacation_storno,
};
use crate::payroll::documents::piece_work::past_work;
use crate::payroll::model::catalogs::accrual_kind::kind_codes;
use crate::payroll::rules::notices::PayrollDocNotice as N;

/// The end of the texts: what to do with a report already filed.
const AMEND: &str =
    "Якщо Податковий розрахунок за цей місяць уже подано, подайте уточнюючий (ст. 50 ПКУ)";

/// The payroll of the month is posted without the storno of the vacation pay a dismissal of the
/// month gives.
struct UnreversedStorno {
    name: String,
    dismissal: Id,
    number: String,
    month: Period,
    /// The sum of the vacation pay to reverse, positive.
    amount: Amount,
    /// The days granted in advance.
    days: String,
}

/// The dismissals of `months` with the days granted in advance no posted payroll has reversed.
fn unreversed(env: &Env<'_>, late: &Late, months: &[Period]) -> Result<Vec<UnreversedStorno>> {
    let mut out = Vec::new();
    for &a in months {
        let dismissals = vacation_storno::month_dismissals(env, a)?;
        for d in &dismissals {
            let emp = Employee::load(env.ctx, &d.employee)?;
            let rows = vacation_storno::storno_rows(env, &emp, std::slice::from_ref(d))?;
            let mut amount = Amount::ZERO;
            for r in rows {
                if !late.has(env, &r)? {
                    amount -= r.amount;
                }
            }
            if amount.is_positive() {
                out.push(UnreversedStorno {
                    name: emp.name.clone(),
                    dismissal: d.id,
                    number: d.number.clone(),
                    month: a,
                    amount,
                    days: d.days.format_ua(),
                });
            }
        }
    }
    Ok(out)
}

impl UnreversedStorno {
    fn text(&self) -> String {
        format!(
            "{}: звільнення № {} проведено після розрахунку зарплати за {} — відпускні за {} дн., надані авансом, {} грн не сторновано. Розрахуйте зарплату за {} ще раз — її перерахує місяць звільнення (п. 2 ч. 2 ст. 127 КЗпП); виплату скасовувати не потрібно. {AMEND}",
            self.name,
            self.number,
            self.month.label_ua(),
            self.days,
            fmt_amount(self.amount),
            self.month.label_ua(),
        )
    }
}

/// The notices of the documents entered after the payroll of their month, for the payroll `doc` of
/// month `p` ([module](self)).
pub(crate) fn payroll_notices(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    env: &Env<'_>,
    doc: &Document,
    p: Period,
    rows: &[AccrualRow],
) -> Result<Vec<Notice>> {
    let mut out = per_diem_notices(ctx, env, p, rows)?;
    let docs = PayrollDocs::load_from(
        ctx,
        &env.org,
        p.add_months(-env.policy(p)?.retro_months()?),
        Some(AnyDocRef(doc.id)),
    )?;
    let late = Late::load(env, p, &docs)?;

    let place = |employee: &Id| {
        rows.iter()
            .position(|r| r.employee == *employee)
            .map_or_else(
                || T_ACCRUALS.to_string(),
                |i| format!("{T_ACCRUALS}[{i}].amount"),
            )
    };

    for o in idle(env, &late, &docs, Some(AnyDocRef(doc.id)))? {
        out.push(Notice::on(
            N::LateIdleOverpayment,
            FieldError::new(place(&o.employee), o.text()),
        ));
    }
    for (employee, text) in left_without_order(env, &late)? {
        out.push(Notice::on(
            N::IdleLeftWithoutOrder,
            FieldError::new(place(&employee), text),
        ));
    }
    for k in kept_above(
        env,
        late.months(),
        &docs,
        p,
        (rows, Some(AnyDocRef(doc.id))),
    )? {
        out.push(Notice::on(
            N::TypedSalaryAboveKept,
            FieldError::new(place(&k.employee), k.text()),
        ));
    }
    for (_, text) in contractor_bonuses(env, p)? {
        out.push(Notice::on(
            N::BonusOfContractorNotAccrued,
            FieldError::new(T_ACCRUALS, text),
        ));
    }
    for s in unreversed(env, &late, late.months())? {
        out.push(Notice::on(
            N::LateDismissalStorno,
            FieldError::new(T_ACCRUALS, s.text()),
        ));
    }
    out.extend(past_work::notices(
        env,
        (&late, &docs),
        (doc, p),
        None,
        T_ACCRUALS,
    )?);
    Ok(out)
}

/// The idle time that waits for the decision of the accountant, of all the employees.
fn idle(
    env: &Env<'_>,
    late: &Late,
    docs: &PayrollDocs,
    exclude: Option<AnyDocRef>,
) -> Result<Vec<IdleOverpayment>> {
    let mut out = Vec::new();
    for emp in env.employees() {
        out.extend(IdleOverpayment::of(env, late, docs, emp, exclude)?);
    }
    Ok(out)
}

/// What the typed salary left with the employees for the past `months` of the payroll of `p`, whose
/// `rows` are given: of the month before it and of the months it recalculates, so that a sum the
/// accountant meant to give is not told every month of the depth. The rows of a payroll being
/// checked, `exclude`, are not among the accruals of `docs`.
fn kept_above(
    env: &Env<'_>,
    months: &[Period],
    docs: &PayrollDocs,
    p: Period,
    (rows, exclude): (&[AccrualRow], Option<AnyDocRef>),
) -> Result<Vec<KeptAbove>> {
    let recalc = env.kinds.by_code(kind_codes::RECALC)?.id;
    let current = if exclude.is_some() { rows } else { &[] };
    let mut out = Vec::new();
    for &a in months.iter().filter(|a| **a < p) {
        for employee in typed_amount::employees(env, docs, a)? {
            let recalculated = rows
                .iter()
                .any(|r| r.employee == employee && r.action == a && r.kind == recalc);
            if a == p.prev() || recalculated {
                out.extend(KeptAbove::of(env, docs, &employee, a, exclude, current)?);
            }
        }
    }
    Ok(out)
}

/// The notices of [`kept_above`] for the step «Перевірка зарплати» of month `p`, whose payrolls are
/// among `docs`.
fn kept_above_notices(
    env: &Env<'_>,
    late: &Late,
    docs: &PayrollDocs,
    p: Period,
) -> Result<Vec<Notice>> {
    let mut rows = Vec::new();
    for id in docs.by_period.get(&p).into_iter().flatten() {
        rows.extend(accrual_rows(&env.ctx.document(id)?, p)?);
    }
    let kept = kept_above(env, late.months(), docs, p, (&rows, None))?;
    Ok(kept
        .into_iter()
        .map(|k| {
            Notice::new(N::TypedSalaryAboveKept, k.text()).link(Link::Catalog {
                catalog_type: "employee".into(),
                id: k.employee,
            })
        })
        .collect())
}

/// The employees whose overpayment for the idle time is left without the document that keeps the full
/// pay, with the text of the notice.
fn left_without_order(env: &Env<'_>, late: &Late) -> Result<Vec<(Id, String)>> {
    let mut out = Vec::new();
    for &a in late.months() {
        let sheets = env.sheets(a)?;
        for emp in env.employees() {
            if sheets.timesheets.idle_left_without_order(&emp.id, a) {
                out.push((
                    emp.id,
                    format!(
                        "{}: оклад за дні простою за {} залишено працівникові як оплату простою, а наказу, яким збережено повну оплату, у табелі не вказано. Оформіть наказ і запишіть його номер і дату в табелі, графа «Наказ про оплату простою в повному розмірі»",
                        emp.name,
                        a.label_ua(),
                    ),
                ));
            }
        }
    }
    Ok(out)
}

/// The bonuses of the orders for month `p` to the persons without a labour contract: the payroll
/// has no such person, so nobody else would tell that the sum is not accrued. Returns the order and
/// the text of the notice.
fn contractor_bonuses(env: &Env<'_>, p: Period) -> Result<Vec<(Id, String)>> {
    let mut out = Vec::new();
    for emp in env.employees() {
        if !emp.employment.is_contractor() {
            continue;
        }
        for (r, _) in crate::hr::incentive_payroll_rows_t(env, emp, p, false)? {
            let Some(id) = r.source else {
                continue;
            };
            let order = env.ctx.document(&id)?;

            let text = format!(
                "{}: премію {} грн за наказом «Заохочення» № {} від {} не нараховано — за видом зайнятості в картці ця особа працює не за трудовим договором, і зарплату їй не нараховують. Внесіть суму окремим рядком у документ «Акт виконаних робіт» і приберіть рядок премії з наказу; якщо договір трудовий, виправте «Вид зайнятості»",
                emp.name,
                fmt_amount(r.amount),
                order.number,
                module_sdk_ledger::kernel::format_date_ua(order.date),
            );
            out.push((id, text));
        }
    }
    Ok(out)
}

/// The notices of [`contractor_bonuses`] for the step «Перевірка зарплати».
pub(crate) fn contractor_bonus_notices(env: &Env<'_>, p: Period) -> Result<Vec<Notice>> {
    let bonuses = contractor_bonuses(env, p)?;
    Ok(bonuses
        .into_iter()
        .map(|(id, text)| {
            Notice::new(N::BonusOfContractorNotAccrued, text).link(Link::Document { id })
        })
        .collect())
}

/// The same for the step «Перевірка зарплати» of month `p`: the month itself — its payroll is
/// posted and a timesheet or a dismissal came after it — and the months of the recalculation
/// before it. Returns the employees whose idle time is told: their pay differs from the personnel
/// data for the reason named here.
pub(crate) fn closing_notices(env: &Env<'_>, p: Period) -> Result<(Vec<Notice>, BTreeSet<Id>)> {
    let next = p.next();
    let docs = PayrollDocs::load_from(
        env.ctx,
        &env.org,
        next.add_months(-env.policy(p)?.retro_months()?),
        None,
    )?;
    let late = Late::load(env, next, &docs)?;
    let mut out = Vec::new();
    let mut told = BTreeSet::new();
    for o in idle(env, &late, &docs, None)? {
        if o.month == p {
            told.insert(o.employee);
        }
        let mut n = Notice::new(N::LateIdleOverpayment, o.text());
        if let Some(id) = o.sheet {
            n = n.link(Link::Document { id });
        }
        out.push(n);
    }
    out.extend(kept_above_notices(env, &late, &docs, p)?);
    for (_, text) in left_without_order(env, &late)? {
        out.push(Notice::new(N::IdleLeftWithoutOrder, text));
    }
    for s in unreversed(env, &late, late.months())? {
        out.push(
            Notice::new(N::LateDismissalStorno, s.text()).link(Link::Document { id: s.dismissal }),
        );
    }
    Ok((out, told))
}

/// The per diem above the norm of the advance reports of earlier months the payroll of `p` accrues:
/// why the income is of this month and when it is not.
fn per_diem_notices(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    env: &Env<'_>,
    p: Period,
    rows: &[AccrualRow],
) -> Result<Vec<Notice>> {
    let kind = env.kinds.by_code(kind_codes::PER_DIEM_EXCESS)?.id;
    let mut out = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        if r.kind != kind || r.action >= p {
            continue;
        }
        let Some(report) = r.source.map(|id| ctx.document(&id)).transpose()? else {
            continue;
        };
        let name = Employee::load(ctx, &r.employee)?.name;
        let month = r.action.label_ua();
        // п. 125-1.1 ПКУ, the last paragraph: an agent that corrects the tax itself answers for
        // nothing only within the tax year (to verify against the first source)
        let year = if r.action.year() == p.year() {
            String::new()
        } else {
            format!(
                " Рік авансового звіту ({}) уже закінчився: звільнення податкового агента від відповідальності за самостійне виправлення діє лише протягом податкового року (п. 125-1.1 ПКУ) — перевірте, чи не належить дохід тому року.",
                r.action.year()
            )
        };
        out.push(Notice::on(
            N::LatePerDiemIncome,
            FieldError::new(
                format!("{T_ACCRUALS}[{i}].amount"),
                format!(
                    "{name}: авансовий звіт № {} від {} проведено після розрахунку зарплати за {month}, тож добові понад норму {} грн нараховано в {} — ПДФО, військовий збір і рядок 4ДФ з ознакою 118 цього місяця. Якщо дохід фактично нараховано ще за {month}, а документ лише внесено із запізненням, розрахуйте зарплату за {month} ще раз. {AMEND}.{year}",
                    report.number,
                    module_sdk_ledger::kernel::format_date_ua(report.date),
                    fmt_amount(r.amount),
                    p.label_ua(),
                ),
            ),
        ));
    }
    Ok(out)
}

/// The warning of a dismissal posted after the payroll of its month: the vacation pay of the days
/// granted in advance waits for that payroll calculated again.
pub(crate) fn dismissal_notice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    date: Date,
    days: &str,
    field: &str,
) -> Result<Option<Notice>> {
    let p = Period::of(date);
    let docs = PayrollDocs::load_from(ctx, &doc.org, p, None)?;
    let Some(posted) = docs.by_period.get(&p) else {
        return Ok(None);
    };
    for id in posted {
        let payroll = ctx.document(id)?;
        for row in payroll.rows(T_ACCRUALS) {
            if AccrualRow::from_row(row, p)?.is_some_and(|r| r.source == Some(doc.id)) {
                return Ok(None);
            }
        }
    }
    Ok(Some(Notice::on(
        N::LateDismissalStorno,
        FieldError::new(
            field,
            format!(
                "Зарплату за {month} уже нараховано без сторно відпускних за {days} дн., наданих авансом. Розрахуйте зарплату за {month} ще раз — вона сторнує їх як зарплата місяця звільнення (п. 2 ч. 2 ст. 127 КЗпП); виплату скасовувати не потрібно, наступні місяці цього сторно не нараховують. {AMEND}",
                month = p.label_ua(),
            ),
        ),
    )))
}
