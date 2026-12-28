//! Steps 3 and 5 of the month: the offset of the first-half salary, the per diem above the norm
//! from advance reports (funds overspent on a business trip, ПКУ пп. 164.2.11) and the idle time
//! pay. The sick pay of step 4 is in [`super::sick`], the maternity benefit in
//! `crate::payroll::documents::maternity_leave::payroll_rows`.

use chrono::NaiveDate;
use module_sdk_ledger::kernel::trace::{Calc, DocRef, Source, Unit, Val};
use module_sdk_ledger::kernel::{Exact, Percent};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};

use crate::domain::count::Tally;
use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::hr::{Timeline, WageDims};
use crate::payroll::calc::salary::{
    MonthSalary, RowTraces, calc_of, doc_source, month_salary, policy_source,
};
use crate::payroll::calc::{AccrualRow, Env, T_ACCRUALS};
use crate::payroll::documents::interim::InterimDoc;
use crate::payroll::documents::payroll_accrual::model::{AccrualLine, PayrollAccrualTotals};
use crate::payroll::documents::piece_work;
use crate::payroll::documents::salary_advance::first_half_end;
use crate::payroll::domain::rules::pay_reasons as why;
use crate::payroll::explain::salary as rule;
use crate::payroll::model::catalogs::accrual_kind::{Method, kind_codes};

/// Offsets of the first-half salary (the `payroll.salary_advance` documents of the month): the
/// monthly payroll accrues the salary of the whole month, so a negative row of the kind «Зараховано
/// нарахування за першу половину місяця» cancels the salary rows of the first-half accrual.
///
/// When a transfer of the month changes where the wages are charged, the offset has a row per place
/// with the days of the first half worked there, so it takes the sum from the division that the
/// first half charged ([`crate::payroll::documents::posting::WageAccounts`]). In a month of one
/// place the row has no days.
///
/// When `on`, each row has the trace of its amount (`payroll.advance_offset`: `−firstHalf`).
pub(crate) fn advance_offsets(
    env: &Env<'_>,
    (emp, tl): (&Employee, &Timeline),
    p: Period,
    advances: &[InterimDoc],
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let offset = env.kinds.by_code(kind_codes::ADVANCE_OFFSET)?;
    let moved = tl.wage_days(emp, p.first_day(), p.last_day()).len() > 1;
    let mut out = Vec::new();
    for adv in advances {
        for half in first_halves(env, (emp, tl), p, (adv, moved)) {
            if half.amount.is_zero() {
                continue;
            }
            let mut c = calc_of(on);
            let first_half = c.amount("firstHalf", half.amount, || {
                Source::document(DocRef::new(
                    adv.id,
                    adv.doc_type.clone(),
                    adv.number.clone(),
                    adv.date,
                ))
            });
            let offset_v = c.neg(&first_half);

            let mut row =
                AccrualRow::new(emp.reference(), offset.reference(), p, offset_v.amount());
            (row.from, row.to) = half.days_of_place.unzip();
            row.days = half.days.max(0);
            row.source = Some(adv.id);
            let what = if half.piece {
                "Оплату праці"
            } else {
                "Оклад"
            };
            row.note = format!(
                "{what} за першу половину місяця нараховано документом {} від {} ({}); за місяць {} нараховано повністю",
                adv.number,
                module_sdk_ledger::kernel::format_date_ua(adv.date),
                fmt_amount(half.amount),
                what.to_lowercase(),
            );

            let traces = c
                .finish(rule::ADVANCE_OFFSET, &offset_v)
                .map(|t| vec![("amount", t)])
                // saturate: with its explanation off, the calculation gives the row no traces
                .unwrap_or_default();
            out.push((row, traces));
        }
    }
    Ok(out)
}

/// What the first half accrued for the time at one place.
#[derive(Default)]
struct FirstHalf {
    amount: Amount,
    days: i64,
    piece: bool,
    /// The first and the last day at the place, in a month with a transfer.
    days_of_place: Option<(NaiveDate, NaiveDate)>,
}

/// The first half of `emp` in the document `adv` by place; one part when nothing `moved`.
fn first_halves(
    env: &Env<'_>,
    (emp, tl): (&Employee, &Timeline),
    p: Period,
    (adv, moved): (&InterimDoc, bool),
) -> Vec<FirstHalf> {
    let mut parts: Vec<(Option<WageDims>, FirstHalf)> = Vec::new();
    for r in adv
        .rows
        .iter()
        .filter(|r| r.employee == emp.id && r.action == p)
    {
        let Some(k) = env
            .kinds
            .get(&r.kind)
            .filter(|k| piece_work::carries_time(k.method))
        else {
            continue;
        };
        // A row without days (the piece-rate pay) is of the whole first half.
        let from = r.from.or(r.to).unwrap_or_else(|| p.first_day());
        let to = r.to.or(r.from).unwrap_or_else(|| first_half_end(p));
        let place = moved.then(|| tl.dims_on(emp, to).into_value().wage());
        let at = match parts.iter().position(|(known, _)| *known == place) {
            Some(at) => at,
            None => {
                parts.push((place, FirstHalf::default()));
                parts.len() - 1
            }
        };

        let half = &mut parts[at].1;
        half.amount += r.amount;
        half.days += r.days;
        half.piece |= k.method == Method::PieceWork;
        half.days_of_place = moved.then(|| match half.days_of_place {
            Some((first, last)) => (first.min(from), last.max(to)),
            None => (from, to),
        });
    }
    parts.into_iter().map(|(_, half)| half).collect()
}

/// Additional benefit rows from the posted advance reports of the month, when the application
/// registers such a type (`Cap::AdvanceReport`: the `excessPerDiem`, per diem above the tax-free
/// norm, is an additional benefit taxed by payroll).
///
/// When `on`, each row has the trace of its amount (`payroll.per_diem_excess`: the excess on the
/// advance report, its field `excessPerDiem`).
pub(crate) fn benefit_rows_t(
    env: &Env<'_>,
    p: Period,
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let reports = env.ctx.app().documents_with(Cap::AdvanceReport);
    if reports.is_empty() {
        return Ok(Vec::new());
    }
    let kind = env.kinds.by_code(kind_codes::PER_DIEM_EXCESS)?;
    // Reads the reports of each type dated in the month by the index of the journal.
    let mut docs = Vec::new();
    for t in &reports {
        docs.extend(
            env.ctx
                .documents_of_period(&env.org, t, p.first_day(), p.last_day())?,
        );
    }
    docs.sort_by_key(|d| (d.date, d.seq, d.id));
    let mut out = Vec::new();
    for d in docs {
        let excess = d.header.get_amount("excessPerDiem")?;
        let Some(employee) = d.header.get_id("employee")? else {
            continue;
        };
        if !excess.is_positive() {
            continue;
        }
        let mut c = calc_of(on);
        let v = c.amount("accrued", excess, || {
            Source::document_field(
                DocRef::new(d.id, d.doc_type.clone(), d.number.clone(), d.date),
                "excessPerDiem",
            )
        });
        let mut row = AccrualRow::new(Ref::new(employee), kind.reference(), p, v.amount());
        row.to = Some(d.date);
        row.source = Some(d.id);
        row.note = format!(
            "Добові понад норму за авансовим звітом {} від {}: надміру витрачені кошти на відрядження (пп. 164.2.11 ПКУ); ПДФО — з коефіцієнтом п. 164.5 ПКУ, військовий збір — без коефіцієнта",
            d.number,
            module_sdk_ledger::kernel::format_date_ua(d.date)
        );
        let traces = c
            .finish(crate::payroll::explain::taxes::PER_DIEM_EXCESS, &v)
            .map(|t| vec![("amount", t)])
            // saturate: with its explanation off, the calculation gives the row no traces
            .unwrap_or_default();
        out.push((row, traces));
    }
    Ok(out)
}

/// The minimum share of pay for idle time (ч. 1 ст. 113 КЗпП; the norm
/// `payroll.idle_pay_min_share`, a fraction) in force on `date`, with its source for a trace.
fn idle_min_share(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    date: NaiveDate,
) -> Result<(crate::payroll::model::norms::Fraction, Source)> {
    use crate::payroll::model::norms::IDLE_PAY_MIN_SHARE;
    let Some((rows, v)) = IDLE_PAY_MIN_SHARE.version(ctx, date)? else {
        // No version on the date: the error of the key («Норму «…» на … не задано»).
        return IDLE_PAY_MIN_SHARE.on(ctx, date).and_then(|_| {
            Err(Error::internal(
                "норма простою: версія без значення".to_string(),
            ))
        });
    };
    let (Some(f), [_]) = (rows.first().copied(), rows.as_slice()) else {
        return Err(Error::business(format!(
            "Норма «{}» на {} має бути одним рядком — дробом",
            IDLE_PAY_MIN_SHARE.code(),
            module_sdk_ledger::kernel::format_date_ua(date)
        )));
    };
    if f.denominator == 0 {
        return Err(Error::business(format!(
            "Норма «{}»: знаменник дробу не може бути нулем",
            IDLE_PAY_MIN_SHARE.code()
        )));
    }
    Ok((
        f,
        Source::norm(IDLE_PAY_MIN_SHARE.code(), v.valid_from, v.legal_ref),
    ))
}

/// Idle time pay for the month (code «П» of the posted timesheet). ст. 113 КЗпП ч. 1: «Час простою
/// … не з вини працівника … оплачується з розрахунку не нижче від двох третин тарифної ставки
/// встановленого працівникові розряду (окладу)». For a salary: salary × rate × idle working days /
/// norm days of the month × the share of the policy (`idlePayPercent`, not below 2/3). For an
/// hourly tariff: the tariff × the scheduled hours of those days × the share. Idle time caused by
/// the employee is not paid (ч. 4 ст. 113) and is not marked «П».
///
/// When `on`, each row has the trace of its amount (`payroll.idle_pay`).
pub(crate) fn idle_rows(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    norm: u32,
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let sheets = env.sheets(p)?;
    let dates = sheets.timesheets.idle(&emp.id, p);
    if dates.is_empty() {
        return Ok(Vec::new());
    }
    let kind = env.kinds.by_code(kind_codes::IDLE)?;
    let idle = IdleShare::of(env, p)?;
    // Idle working days grouped by the terms in force (segments of the timeline).
    let sch = env.schedules(&emp.id)?;
    let mut out = Vec::new();
    for (from, to, terms, order) in tl.clip_sourced(p.first_day(), p.last_day()) {
        let days: Vec<NaiveDate> = dates
            .iter()
            .copied()
            .filter(|d| from <= *d && *d <= to)
            .filter(|d| sch.day(&env.cal, emp, tl, *d).is_working())
            .collect();
        if days.is_empty() || !terms.salary.is_positive() {
            continue;
        }
        let n = days.iter().day_count();
        let mut c = calc_of(on);
        let terms_src = |field: &str| match order {
            Some(id) => doc_source(env.ctx, &id),
            None => Source::catalog(crate::hr::EMPLOYEE, emp.id, field),
        };
        let sheet = || {
            sheets
                .hours
                .get(&(emp.id, p))
                .and_then(|s| s.doc)
                // saturate: the source of a trace (an explanation, not a value): what cannot be read names no source
                .map_or(Source::calendar(from, to), |id| doc_source(env.ctx, &id))
        };
        let share_v = idle.share_t(&mut c, env, p);
        debug_assert_eq!(share_v.decimal(), idle.share.decimal());
        let share_label = idle.label.as_str();
        // The pay system in the terms of the idle days.
        let hourly = days
            .first()
            .is_some_and(|d| tl.dims_on(emp, *d).into_value().pay_basis.is_hourly());
        let month = month_salary(env, emp, tl, from, terms.salary)?;
        let (amount_v, note) = if hourly {
            let hours = days.iter().fold(Exact::ZERO, |sum, d| {
                sum + Exact::new(sch.day(&env.cal, emp, tl, *d).hours.value() * terms.rate.value())
            });
            idle_hours_t(
                &mut c,
                (terms.salary, hours.decimal()),
                || terms_src("salary"),
                sheet,
                (&share_v, share_label),
            )
        } else {
            if norm == 0 {
                continue;
            }
            idle_days_t(
                &mut c,
                month,
                terms.rate,
                (n, norm, p),
                terms_src,
                sheet,
                (&share_v, share_label),
            )
        };
        let amount = amount_v.amount();
        if !amount.is_positive() {
            continue;
        }
        let mut row = AccrualRow::new(emp.reference(), kind.reference(), p, amount);
        row.from = days.first().copied();
        row.to = days.last().copied();
        row.days = i64::from(n);
        row.norm_days = Some(norm);
        row.work_rate = Some(terms.rate);
        row.base = Some(if hourly { terms.salary } else { month.amount });
        // The timesheet that marked the days: the row is paid once, also when the timesheet of a
        // month is posted after its payroll (`crate::payroll::calc::late`).
        row.source = env.sheet_hours(&emp.id, p)?.and_then(|s| s.doc);
        row.note = note;
        let traces = c
            .finish(rule::IDLE_PAY, &amount_v)
            .map(|t| vec![("amount", t)])
            // saturate: with its explanation off, the calculation gives the row no traces
            .unwrap_or_default();
        out.push((row, traces));
    }
    Ok(out)
}

/// The share of the salary paid for the idle time.
struct IdleShare {
    /// The least share of the law and its source.
    law: crate::payroll::model::norms::Fraction,
    law_src: Source,
    /// The option of the policy.
    percent: Percent,
    share: Exact,
    label: String,
}

impl IdleShare {
    fn of(env: &Env<'_>, p: Period) -> Result<Self> {
        // ч. 1 ст. 113 КЗпП: «не нижче від двох третин». Takes the fraction of the norm on the last
        // day.
        let (law, law_src) = idle_min_share(env.ctx, p.last_day())?;
        let law_share = Decimal::from(law.numerator) / Decimal::from(law.denominator);
        // A blank option is 0 %. Blank, 0 or a value below 2/3 gives the share set by law (ч. 1 ст. 113
        // КЗпП); the explanation shows 0 % for a blank one.
        let percent = match env.policy(p)?.idle_pay_percent {
            Some(set) => set,
            None => Percent::ZERO,
        };
        let share = (percent.value() / Decimal::from(100)).max(law_share);
        let label = if share == law_share {
            format!("{}/{}", law.numerator, law.denominator)
        } else {
            format!(
                "{} %",
                percent.value().normalize().to_string().replace('.', ",")
            )
        };
        Ok(IdleShare {
            law,
            law_src,
            percent,
            share: Exact::new(share),
            label,
        })
    }

    /// The share in the trace: the policy, not below 2/3 (ч. 1 ст. 113 КЗпП).
    fn share_t(&self, c: &mut Calc, env: &Env<'_>, p: Period) -> Val {
        let law = self.law;
        let pct = c.percent("idlePercent", self.percent.value(), || {
            policy_source(
                env.ctx,
                &env.org,
                p.last_day(),
                crate::model::policy::PayrollPolicy::F
                    .idle_pay_percent
                    .name(),
            )
        });
        let hundred = c.constant("hundred", Decimal::from(100), Unit::Coef);
        // saturate: a step of the trace divides by a positive norm (days, 100); with a zero divisor it keeps the value before the division
        let by_policy = c.div(&pct, &hundred).unwrap_or(pct);
        let by_policy = c.as_unit(by_policy, Unit::Rate);
        let numerator = c.operand(
            "lawNumerator",
            Decimal::from(law.numerator),
            Unit::Coef,
            self.law_src.clone(),
        );
        let denominator = c.operand(
            "lawDenominator",
            Decimal::from(law.denominator),
            Unit::Coef,
            self.law_src.clone(),
        );
        // saturate: a step of the trace divides by a positive norm (days, 100); with a zero divisor it keeps the value before the division
        let law = c.div(&numerator, &denominator).unwrap_or(numerator);
        let law = c.as_unit(law, Unit::Rate);
        if law.decimal() > by_policy.decimal() {
            let m = c.max(&by_policy, &law);
            c.because(m, why::IDLE_TWO_THIRDS)
        } else {
            by_policy
        }
    }
}

/// The idle time of a salary: the salary × the rate × the idle days / the norm × the share.
fn idle_days_t(
    c: &mut Calc,
    month: MonthSalary,
    rate: crate::hr::WorkRate,
    (n, norm, p): (u32, u32, Period),
    terms_src: impl Fn(&str) -> Source,
    sheet: impl FnOnce() -> Source,
    (share_v, share_label): (&Val, &str),
) -> (Val, String) {
    let salary = month.operand(c, || terms_src("salary"));
    let rate_v = c.coef("workRate", rate.value(), || terms_src("workRate"));
    let idle = c.days("idleDays", i64::from(n), sheet);
    let nd = c.days("normDays", i64::from(norm), || {
        Source::calendar(p.first_day(), p.last_day())
    });
    let a = c.mul(&salary, &rate_v);
    let a = c.mul(&a, &idle);
    // saturate: a step of the trace divides by a positive norm (days, 100); with a zero divisor it keeps the value before the division
    let a = c.div(&a, &nd).unwrap_or(a);
    let a = c.mul(&a, share_v);
    (
        c.money(&a),
        format!(
            "Простій не з вини працівника (ст. 113 КЗпП): оклад {} × ставка {} × {n} / {norm} роб. дн. × {share_label}",
            month.text(),
            rate.value().normalize()
        ),
    )
}

/// The idle time of an hourly tariff: the tariff × the scheduled hours of the days × the share.
fn idle_hours_t(
    c: &mut Calc,
    (salary, hours): (Amount, Decimal),
    salary_src: impl FnOnce() -> Source,
    sheet: impl FnOnce() -> Source,
    (share_v, share_label): (&Val, &str),
) -> (Val, String) {
    let tariff = c.amount("tariff", salary, salary_src);
    let h = c.operand("idleHours", hours, Unit::Hours, sheet);
    let a = c.mul(&tariff, &h);
    let a = c.mul(&a, share_v);
    (
        c.money(&a),
        format!(
            "Простій не з вини працівника (ст. 113 КЗпП): тариф {} × {} год × {share_label}",
            fmt_amount(salary),
            hours.normalize()
        ),
    )
}

/// Writes what the rows of the first half of the month took off the total «Нараховано».
pub(super) fn write_first_half(env: &Env<'_>, doc: &mut Document) -> Result<()> {
    let mut taken = Amount::ZERO;
    for row in doc.rows(T_ACCRUALS) {
        let offset = env
            .kinds
            .of_row(row)?
            .is_some_and(|k| k.method == Method::AdvanceOffset);
        if offset && let Some(amount) = row.read(AccrualLine::F.amount)? {
            taken -= amount;
        }
    }
    if !taken.is_zero() {
        doc.totals.write(PayrollAccrualTotals::F.first_half, taken);
    }
    Ok(())
}
