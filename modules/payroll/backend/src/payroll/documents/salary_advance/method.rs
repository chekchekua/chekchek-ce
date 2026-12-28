//! How the pay for the first half of the month is set (ст. 115 ч. 3 КЗпП, ст. 24 ч. 3 Закону «Про
//! оплату праці»): the enterprise sets it — for the worked time, a percentage of the salary or a
//! fixed sum — «але не менше оплати за фактично відпрацьований час з розрахунку тарифної ставки
//! (посадового окладу) працівника».
//!
//! The salary rows for the worked time are that minimum, and the document always has them. The sum
//! of the enterprise is decreased in proportion to the worked days of an incomplete first half;
//! what it has above the minimum is one more row of the salary ([`SetSum::above_minimum`]), which
//! the monthly payroll cancels together with the rest. So the accrual is never below the minimum.

use module_sdk_ledger::kernel::trace::{Calc, Source, Unit, Val, Value};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use rust_decimal_macros::dec;

use crate::domain::text::fmt_amount;
use crate::hr::{Employee, Timeline, days as each_day};
use crate::model::policy::{FirstHalfMethod, PayrollPolicy};
use crate::payroll::calc::salary::{RowTraces, SalaryCalc, calc_of, policy_source, terms_source};
use crate::payroll::calc::{AccrualRow, Env};
use crate::payroll::documents::salary_advance::first_half_end;
use crate::payroll::domain::rules;
use crate::payroll::explain::salary as rule;
use crate::payroll::model::rates::StaffRates;

/// The method in force for the first half of a month.
pub(super) struct Method<'e> {
    env: &'e Env<'e>,
    p: Period,
    policy: PayrollPolicy,
    /// The rates a sum «на руки» is converted by.
    rates: StaffRates<'e>,
}

/// The sum the enterprise set for an employee.
struct SetSum {
    /// The sum for the worked part of the first half, before the withholdings.
    sum: Val,
    /// How it was set, for the note of the row.
    text: String,
}

impl<'e> Method<'e> {
    /// `None`: the pay is for the worked time.
    pub(super) fn read(env: &'e Env<'e>, p: Period) -> Result<Option<Self>> {
        let policy = PayrollPolicy::for_org(env.ctx, &env.org, first_half_end(p))?;
        if policy.first_half_method == FirstHalfMethod::WorkedTime {
            return Ok(None);
        }
        Ok(Some(Method {
            env,
            p,
            policy,
            rates: StaffRates::of_month(env.ctx, &env.org, p)?,
        }))
    }

    /// Adds the sum of the enterprise to the salary for the worked time: a row of what is above it,
    /// or a note that the minimum of the law is paid. `calc` is the salary of the worked days.
    pub(super) fn apply(
        &self,
        (emp, tl): (&Employee, &Timeline),
        calc: &mut SalaryCalc,
        on: bool,
    ) -> Result<Option<(AccrualRow, RowTraces)>> {
        let mut c = calc_of(on);
        let Some(set) = self.set_sum(&mut c, (emp, tl), calc)? else {
            return Ok(None);
        };
        let Some(last) = calc.rows.last_mut() else {
            return Ok(None);
        };
        let minimum = calc.total;
        if set.sum.amount() <= minimum {
            if set.sum.amount() < minimum {
                last.note.push_str(&format!(
                    "; за правилом підприємства ({}) — {}, менше за мінімум ст. 115 КЗпП: нараховано за відпрацьований час",
                    set.text,
                    fmt_amount(set.sum.amount()),
                ));
            }
            return Ok(None);
        }
        let paid = c.child("workedPay", calc.total_trace.clone(), Value::money(minimum));
        let above = c.sub(&set.sum, &paid);
        let mut row = AccrualRow::new(emp.reference(), Ref::new(last.kind), self.p, above.amount());
        row.note = format!(
            "{}: {} − {} за відпрацьований час (мінімум ст. 115 КЗпП)",
            set.text,
            fmt_amount(set.sum.amount()),
            fmt_amount(minimum),
        );
        let traces = c
            .finish(rule::FIRST_HALF_ABOVE, &above)
            .into_iter()
            .map(|t| ("amount", t))
            .collect();
        Ok(Some((row, traces)))
    }

    /// The sum by the method; `None` when it is not set for the employee: a percentage of a salary
    /// for an hourly tariff, a card without its sum.
    fn set_sum(
        &self,
        c: &mut Calc,
        (emp, tl): (&Employee, &Timeline),
        calc: &SalaryCalc,
    ) -> Result<Option<SetSum>> {
        let worked = calc.worked;
        let planned = self.planned_days(emp, tl)?;
        if worked == 0 || planned == 0 {
            return Ok(None);
        }
        let Some((whole, text)) = self.whole(c, (emp, tl), calc) else {
            return Ok(None);
        };

        let sum = if worked < planned {
            let d = c.days("days", i64::from(worked), Source::Input);
            let n = c.days("plannedDays", i64::from(planned), || {
                Source::calendar(self.p.first_day(), first_half_end(self.p))
            });
            let part = c.mul(&whole, &d);
            match c.div(&part, &n) {
                Some(v) => v,
                None => return Ok(None),
            }
        } else {
            whole
        };

        let sum = if self.policy.first_half_method == FirstHalfMethod::FixedNetSum {
            match self.gross(c, emp, &sum)? {
                Some(gross) => gross,
                None => return Ok(None),
            }
        } else {
            sum
        };
        let text = if worked < planned {
            format!("{text} × {worked} / {planned} дн.")
        } else {
            text
        };
        Ok(Some(SetSum {
            sum: c.money(&sum),
            text,
        }))
    }

    /// The sum for a whole first half.
    fn whole(
        &self,
        c: &mut Calc,
        (emp, tl): (&Employee, &Timeline),
        calc: &SalaryCalc,
    ) -> Option<(Val, String)> {
        let end = first_half_end(self.p);
        match self.policy.first_half_method {
            FirstHalfMethod::WorkedTime => None,
            FirstHalfMethod::SalaryPercent => {
                let percent = self.policy.first_half_percent?;
                let terms = tl.clip(self.p.first_day(), end).pop()?.2;
                if tl.dims_on(emp, end).into_value().pay_basis.is_hourly() {
                    return None;
                }
                let order = calc.parts.last().and_then(|part| part.order);
                let salary = c.amount("salary", terms.salary, || {
                    terms_source(self.env, emp, order, "salary")
                });
                let rate = c.coef("workRate", terms.rate.value(), || {
                    terms_source(self.env, emp, order, "workRate")
                });
                let share = c.percent("percent", percent.value(), || {
                    policy_source(
                        self.env.ctx,
                        &self.env.org,
                        end,
                        PayrollPolicy::F.first_half_percent.name(),
                    )
                });
                let full = c.mul(&salary, &rate);
                let part = c.mul(&full, &share);
                let sum = rules::Hundred::new(c, "hundred", Unit::Coef).divide(c, &part);
                Some((sum, format!("{} % окладу", percent.value().normalize())))
            }
            method @ (FirstHalfMethod::FixedSum | FirstHalfMethod::FixedNetSum) => {
                let sum = emp.first_half_sum.filter(|s| s.is_positive())?;
                // No order sets it: the sum is of the card.
                let v = c.amount("fixedSum", sum, || {
                    terms_source(self.env, emp, None, "firstHalfSum")
                });
                let text = if method == FirstHalfMethod::FixedNetSum {
                    format!("сума з картки {} на руки", fmt_amount(sum))
                } else {
                    format!("сума з картки {}", fmt_amount(sum))
                };
                Some((v, text))
            }
        }
    }

    /// The sum before the withholdings that leaves `net` after PDFO and the military levy:
    /// `net / (1 − PDFO − levy)`. The tax benefit is not applied to the first half (the monthly
    /// payroll applies it), so the rates alone decide. `None` for rates that leave nothing on hand.
    fn gross(&self, c: &mut Calc, emp: &Employee, net: &Val) -> Result<Option<Val>> {
        let rates = self.rates.of(emp)?;
        let one = c.constant("whole", dec!(1), Unit::Rate);
        let pdfo = match rates.diia_percent_for(emp) {
            Some(rate) => rates.diia_percent_t(c, "pdfoRate", rate),
            None => rates.pdfo_rate_t(c, "pdfoRate"),
        };
        let levy = rates.military_levy_rate_t(c, "levyRate");
        let rest = c.sub(&one, &pdfo);
        let rest = c.sub(&rest, &levy);
        Ok(c.div(net, &rest))
    }

    /// The working days of the 1st–15th by the schedule of the employee, whether he was at work or
    /// not and whatever day he was hired on.
    fn planned_days(&self, emp: &Employee, tl: &Timeline) -> Result<u32> {
        let sch = self.env.schedules(&emp.id)?;
        let mut n = 0;
        for d in each_day(self.p.first_day(), first_half_end(self.p)) {
            if sch.day(&self.env.cal, emp, tl, d).is_working() {
                n += 1;
            }
        }
        Ok(n)
    }
}
