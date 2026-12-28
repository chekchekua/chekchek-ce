//! The pay for the first half of the month that is more than the pay of the whole month: the rest is
//! the debt of the employee, which only an order of the employer may withhold (п. 1 ч. 2 ст. 127,
//! ч. 1 ст. 128 КЗпП). The payroll of the month and a dismissal that pays its month warn about it.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::prelude::*;

use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::payroll::calc::{AccrualRow, Env, vacation_storno};
use crate::payroll::model::catalogs::accrual_kind::kind_codes;
use crate::payroll::model::rates::Rates;

/// The texts of the warnings for `rows`, the accruals of a document that pays month `p`. The storno
/// of a vacation has its own warning.
pub(crate) fn above_the_month(
    env: &Env<'_>,
    p: Period,
    rows: &[AccrualRow],
) -> Result<Vec<String>> {
    let kind = env.kinds.by_code(kind_codes::ADVANCE_OFFSET)?.id;
    let mut paid: BTreeMap<Id, Amount> = BTreeMap::new();
    for r in rows.iter().filter(|r| r.kind == kind) {
        *paid.entry(r.employee).or_default() -= r.amount;
    }

    let mut out = Vec::new();
    for (employee, first_half) in paid {
        let own = || rows.iter().filter(|r| r.employee == employee);
        if own().any(vacation_storno::is_storno) {
            continue;
        }
        let rest: Amount = own().map(|r| r.amount).sum();
        if !rest.is_negative() {
            continue;
        }

        let emp = Employee::load(env.ctx, &employee)?;
        let over = -rest;
        let rates = Rates::of_month(env.ctx, &env.org, p)?;
        let rates = rates.of_person(env.ctx, &emp, p)?;
        let net = over
            - over.percent(rates.pdfo_percent_for(&emp), Rounding::Kopeck)
            - over.percent(rates.military_levy_rate, Rounding::Kopeck);
        out.push(format!(
            "{}: за першу половину місяця нараховано {}, а за весь місяць — {}. Різниця {} (після податків {}) — борг працівника на дебеті 661. Утримати її можна лише наказом роботодавця, виданим не пізніше місяця з дня закінчення строку, встановленого для повернення авансу, якщо працівник не оспорює підстав і розміру, і не більше 20 % кожної виплати (п. 1 ч. 2 ст. 127, ч. 1 ст. 128 КЗпП)",
            emp.name,
            fmt_amount(first_half),
            fmt_amount(first_half - over),
            fmt_amount(over),
            fmt_amount(net),
        ));
    }
    Ok(out)
}
