//! The conditions of the ESV rates 5,3 % and 5,5 % (ч. 14 ст. 8 Закону № 2464-VI) of an enterprise
//! founded by an organization of persons with disabilities: the shares of the month and the notices
//! about them.
//!
//! The law names neither the period nor the measure of the shares, so the accountant decides whether
//! the conditions are met (`PayrollPolicy::esv_disabled_share_met`), and the program only shows the
//! shares of the month: the average number of staff (рядки 091, 091.1 of the return) and the wages
//! accrued in the month (рядок 1.1).

use module_sdk_ledger::kernel::{Exact, Percent, ROUNDING};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::domain::text::fmt_amount;
use crate::hr::{Employee, PersonInfo, headcount};
use crate::payroll::calc::Env;
use crate::payroll::model::norms;
use crate::payroll::model::rates::{ReliefKind, esv_relief};
use crate::payroll::rules::far_future;
use crate::payroll::rules::notices::PayrollNotice;

/// The wages in розділ I of the return.
const WAGES_ROW: &str = "1.1";

/// The persons with disabilities among the staff and in the wages of a month.
struct Shares {
    staff: i64,
    staff_disabled: i64,
    fund: Amount,
    fund_disabled: Amount,
}

impl Shares {
    fn of(env: &Env<'_>, ctx: &ReadCtx<'_>, p: Period) -> Result<Self> {
        let staff = headcount(ctx, &env.org, p)?;
        let mut out = Shares {
            staff: staff.average_rounded(),
            staff_disabled: staff.disabled(),
            fund: Amount::ZERO,
            fund_disabled: Amount::ZERO,
        };
        let facts = env.month_facts(p, far_future(), None)?;
        let records: Vec<&Employee> = env.persons.values().flatten().collect();
        for emp in records {
            let wages: Amount = facts
                .iter()
                .filter(|f| f.employee == emp.id)
                .filter(|f| {
                    env.kinds
                        .get(&f.kind)
                        .is_some_and(|k| k.esv && k.esv_row == WAGES_ROW)
                })
                .map(|f| f.amount)
                .sum();
            if wages.is_zero() {
                continue;
            }
            out.fund += wages;
            if PersonInfo::of(ctx, emp)?.disabled_on(emp, p.last_day()) {
                out.fund_disabled += wages;
            }
        }
        Ok(out)
    }

    fn headcount(&self) -> Option<Percent> {
        share(
            Exact::new(self.staff_disabled.into()),
            Exact::new(self.staff.into()),
        )
    }

    fn wages(&self) -> Option<Percent> {
        share(self.fund_disabled.into(), self.fund.into())
    }

    /// Whether both shares reach the least ones of the law; `None` for a month before the norm.
    fn enough(&self, ctx: &ReadCtx<'_>, p: Period) -> Result<Option<bool>> {
        let day = p.first_day();
        let (Some(staff), Some(fund)) = (
            norms::ESV_DISABLED_MIN_HEADCOUNT_SHARE.on(ctx, day)?,
            norms::ESV_DISABLED_MIN_FUND_SHARE.on(ctx, day)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(
            self.headcount().is_some_and(|s| s >= staff) && self.wages().is_some_and(|s| s >= fund),
        ))
    }

    fn text(&self) -> String {
        format!(
            "осіб з інвалідністю {} ({} з {}), їхній фонд оплати праці {} ({} із {})",
            shown(self.headcount()),
            self.staff_disabled,
            self.staff,
            shown(self.wages()),
            fmt_amount(self.fund_disabled),
            fmt_amount(self.fund),
        )
    }
}

/// `part` of `whole` as a percentage; none without a whole.
fn share(part: Exact, whole: Exact) -> Option<Percent> {
    if whole <= Exact::ZERO {
        return None;
    }
    let share = part.checked_div(whole)?;
    Some(Percent::from_fraction(share.decimal()))
}

fn shown(share: Option<Percent>) -> String {
    match share {
        Some(s) => {
            let rounded = s.value().round_dp_with_strategy(2, ROUNDING);
            format!("{rounded:.2} %").replace('.', ",")
        }
        None => "—".to_string(),
    }
}

/// The notice about the rate of month `p`, if the organization is the enterprise of an organization
/// of persons with disabilities: the common rates are applied because nobody said that the
/// conditions are met, or a reduced one is applied and the shares of the month are less.
pub(crate) fn notice(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Option<Notice>> {
    let Some(kind) = ReliefKind::of_org(&ctx.catalog_item(org)?)? else {
        return Ok(None);
    };
    if ctx.tax_regime(org, p.last_day())?.diia_city.is_some() {
        return Ok(None);
    }
    let env = Env::load(ctx, *org)?;
    let shares = Shares::of(&env, ctx, p)?;
    if shares.fund.is_zero() {
        return Ok(None);
    }
    let (rate, whose) = match kind {
        ReliefKind::Society => ("5,3 %", "на всю базу"),
        ReliefKind::Ngo => ("5,5 %", "на зарплату працівників з інвалідністю"),
    };
    let month = p.label_ua();
    if esv_relief(ctx, org, p)?.is_none() {
        return Ok(Some(Notice::new(
            PayrollNotice::EsvDisabledShareNotMarked,
            format!(
                "ЄСВ за {month} нараховано за загальними ставками 22 % і 8,41 %. Підприємство громадської організації осіб з інвалідністю платить {rate} {whose}, якщо таких осіб не менш як 50 % працюючих, а їхній фонд оплати праці — не менш як 25 % витрат на оплату праці. За {month}: {}. Якщо умови виконано, позначте це в обліковій політиці й перерахуйте зарплату",
                shares.text()
            ),
        )));
    }
    Ok(match shares.enough(ctx, p)? {
        Some(false) => Some(Notice::new(
            PayrollNotice::EsvDisabledShareBelow,
            format!(
                "ЄСВ за {month} нараховано за ставкою {rate}, бо в обліковій політиці позначено, що умови виконано, а частки місяця менші за потрібні 50 % і 25 %: {}. Перевірте умови; якщо їх не виконано, зніміть позначку з цього місяця й перерахуйте зарплату",
                shares.text()
            ),
        )),
        Some(true) | None => None,
    })
}
