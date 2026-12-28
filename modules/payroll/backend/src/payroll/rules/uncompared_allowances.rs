//! The notice of the closing about the top-ups to the minimum wage accrued next to a permanent
//! allowance of an own kind that is not compared with the minimum wage. ч. 2 ст. 3¹ Закону
//! № 108/95-ВР lists the payments that are not compared, so such a kind is either one of them or its
//! card is wrong and the top-up is excessive. Only the accountant knows which, so the program
//! changes neither the card nor the sums.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::payroll::calc::{Env, PayrollDocs, accrual_rows};
use crate::payroll::model::catalogs::accrual_kind::{Method, kind_codes};
use crate::payroll::rules::notices::PayrollClosingNotice as N;

/// The notice about the top-ups of month `p`, `None` if none of them may be excessive.
pub(crate) fn notice(env: &Env<'_>, docs: &PayrollDocs, p: Period) -> Result<Option<Notice>> {
    let accrued = Accrued::of_month(env, docs, p)?;

    let mut total = Amount::ZERO;
    let mut named = Vec::new();
    for (employee, excess) in accrued.excess() {
        total += excess;
        named.push(format!(
            "{} — {}",
            Employee::load(env.ctx, &employee)?.name,
            fmt_amount(excess)
        ));
    }
    if named.is_empty() {
        return Ok(None);
    }

    let kinds: Vec<String> = accrued.kinds.iter().map(|k| format!("«{k}»")).collect();
    Ok(Some(Notice::new(
        N::TopupBesideUncomparedAllowance,
        format!(
            "Доплату до мінімальної зарплати за {} нараховано без урахування надбавок {}: можливо, зайві {} ({}). Не враховують лише доплати за несприятливі умови праці, нічний і надурочний час, роз'їзний характер робіт і премії до святкових і ювілейних дат. Якщо надбавка не з цього переліку, у «Призначенні / припиненні доплати» припиніть її з 1-го числа місяця, зарплату якого ще не нараховано, і з тієї самої дати встановіть ту саму суму новим власним видом: створіть його в довіднику видів нарахувань зі способом «Постійна доплата чи надбавка за наказом», позначку порівняння програма поставить сама. Звільненому зробіть це з 1-го числа місяця звільнення і перерахуйте «Звільнення». Позначку в картці старого виду не змінюйте: від неї перерахуються й минулі місяці",
            p.label_ua(),
            kinds.join(", "),
            fmt_amount(total),
            super::former_rules::shortened(named),
        ),
    )))
}

/// The top-ups of a month and the allowances not compared with the minimum wage, by employee.
#[derive(Default)]
struct Accrued {
    topups: BTreeMap<Id, Amount>,
    allowances: BTreeMap<Id, Amount>,
    /// The names of the kinds of `allowances`.
    kinds: BTreeSet<String>,
}

impl Accrued {
    /// Reads the payrolls and the dismissals: a dismissal accrues the top-up of its month itself.
    fn of_month(env: &Env<'_>, docs: &PayrollDocs, p: Period) -> Result<Self> {
        let mut out = Self::default();
        let documents = [&docs.by_period, &docs.dismissals];
        for id in documents.iter().flat_map(|d| d.get(&p)).flatten() {
            for row in accrual_rows(&env.ctx.document(id)?, p)? {
                let kind = env.kinds.require(&row.kind)?;
                if row.action != p {
                    continue;
                }

                if kind.method == Method::Topup {
                    *out.topups.entry(row.employee).or_default() += row.amount;
                } else if kind.method == Method::Allowance
                    && !kind.min_wage_compare
                    && kind.code != kind_codes::WORK_CONDITIONS
                {
                    *out.allowances.entry(row.employee).or_default() += row.amount;
                    out.kinds.insert(kind.name.clone());
                }
            }
        }
        Ok(out)
    }

    /// The part of each top-up that the allowances would have covered.
    fn excess(&self) -> impl Iterator<Item = (Id, Amount)> + '_ {
        self.allowances.iter().filter_map(|(employee, allowance)| {
            let excess = allowance.min_of(*self.topups.get(employee)?);
            excess.is_positive().then_some((*employee, excess))
        })
    }
}
