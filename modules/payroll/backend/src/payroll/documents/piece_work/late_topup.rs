//! The top-up to the minimum wage of a past month after a late piece-rate order.
//!
//! The payroll of a month compared the piece-rate pay with the minimum wage and accrued the
//! difference (ст. 3¹ Закону № 108/95-ВР). An order of that month posted later adds to the pay of
//! the month, so a part of the top-up is above what is due. The next payroll takes nothing back by
//! itself: ст. 127 КЗпП allows a deduction only in the cases of the law. It shows the calculation
//! ([`TopupExcess`]); the accountant enters a negative row of the top-up with the month of action,
//! and the notice counts it. The same holds for the month itself when a dismissal has paid it and an
//! order of the days before it is posted later.

use std::collections::BTreeSet;

use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyDocRef;

use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::payroll::calc::{AccrualRow, Env, PayrollDocs, final_month};
use crate::payroll::model::catalogs::accrual_kind::kind_codes;
use crate::payroll::model::rates::Rates;
use crate::payroll::registers::payroll_accruals::employee_accrual_facts;

/// The piece workers whose time of month `p` another posted document has (a dismissal), with no days
/// of the month left for `rows`: the orders among them are late.
fn settled_in(
    env: &Env<'_>,
    rows: &[AccrualRow],
    p: Period,
    doc: AnyDocRef,
) -> Result<BTreeSet<Id>> {
    let carried = |rows: &[AccrualRow]| -> BTreeSet<Id> {
        rows.iter()
            .filter(|r| r.action == p && final_month::carries_piece_time(env, r))
            .map(|r| r.employee)
            .collect()
    };
    let docs = PayrollDocs::load_from(env.ctx, &env.org, p, Some(doc))?;
    let elsewhere = carried(&final_month::accrued_rows(env, &docs, p)?);
    Ok(elsewhere.difference(&carried(rows)).copied().collect())
}

/// The part of the top-up of a past month the late orders of that month made excessive.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TopupExcess {
    pub name: String,
    pub month: Period,
    /// The top-up the payrolls accrued for the month, less what was already taken back.
    pub accrued: Amount,
    /// The pay by the orders posted after the payroll of the month.
    pub late: Amount,
    pub excess: Amount,
    /// The excess without the taxes withheld from it.
    pub net: Amount,
}

impl TopupExcess {
    /// The excess of every employee and past month that has a late order among `rows`, the rows of
    /// the payroll `doc` of `p`.
    pub(crate) fn of(
        env: &Env<'_>,
        rows: &[AccrualRow],
        p: Period,
        doc: AnyDocRef,
    ) -> Result<Vec<Self>> {
        let piece = env.kinds.by_code(kind_codes::PIECE_WORK)?.id;
        let topup = env.kinds.by_code(kind_codes::MIN_WAGE_TOPUP)?.id;
        let settled = settled_in(env, rows, p, doc)?;
        let late: BTreeSet<(Id, Period)> = rows
            .iter()
            .filter(|r| r.kind == piece)
            .filter(|r| r.action < p || (r.action == p && settled.contains(&r.employee)))
            .map(|r| (r.employee, r.action))
            .collect();

        let mut out = Vec::new();
        for (employee, month) in late {
            let emp = Employee::load(env.ctx, &employee)?;
            // The payroll of the month itself accrued the orders it knew; the later ones are late.
            let mut of_month: Vec<(Id, Amount)> = employee_accrual_facts(
                env.ctx,
                &env.org,
                emp.reference(),
                MomentBound::end_of_day(dates::OPEN_END),
                Some(doc),
            )?
            .iter()
            .filter(|f| f.action == month)
            .filter(|f| f.kind != piece || Period::of(f.moment.date) > month)
            .map(|f| (f.kind, f.amount))
            .collect();
            of_month.extend(
                rows.iter()
                    .filter(|r| r.employee == employee && r.action == month)
                    .map(|r| (r.kind, r.amount)),
            );

            let sum = |kind: Id, positive: bool| -> Amount {
                of_month
                    .iter()
                    .filter(|(k, a)| *k == kind && a.is_positive() == positive)
                    .map(|(_, a)| *a)
                    .sum()
            };
            let (accrued, taken_back) = (sum(topup, true), sum(topup, false));
            let orders = sum(piece, true) + sum(piece, false);
            let excess = accrued.min_of(orders) + taken_back;
            if !excess.is_positive() {
                continue;
            }
            let rates = Rates::of_month(env.ctx, &env.org, month)?;
            let rates = rates.of_person(env.ctx, &emp, month)?;
            let net = excess
                - excess.percent(rates.pdfo_percent_for(&emp), Rounding::Kopeck)
                - excess.percent(rates.military_levy_rate, Rounding::Kopeck);
            out.push(TopupExcess {
                name: emp.name.clone(),
                month,
                accrued: accrued + taken_back,
                late: orders,
                excess,
                net,
            });
        }
        Ok(out)
    }

    /// The text of the notice: the calculation and what the accountant does.
    pub(crate) fn text(&self) -> String {
        format!(
            "{}: наряд за {} проведено після розрахунку зарплати. За цей місяць нараховано доплату до мінімальної зарплати {}, а за нарядами, проведеними пізніше, ще {}; зайва доплата {}, на руки {} (ст. 3¹ Закону № 108/95-ВР). Програма сама її не утримує (ст. 127 КЗпП). Якщо працівник згоден на утримання, додайте від'ємний рядок доплати з місяцем дії {}",
            self.name,
            self.month.label_ua(),
            fmt_amount(self.accrued),
            fmt_amount(self.late),
            fmt_amount(self.excess),
            fmt_amount(self.net),
            self.month.label_ua(),
        )
    }
}
