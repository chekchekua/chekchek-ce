//! 4ДФ графа 3 of the money a dismissed employee returned ([`returned_columns`]): the debt after the
//! storno of the vacation pay granted in advance ([`crate::payroll::calc::vacation_storno`]).
//!
//! The return is shown in 4ДФ of the month of the return: графа 3а is 0,00, графа 3 has the sum with
//! a minus, the columns of the taxes are empty (ЗІР 103.25 № 44707, a position of the ДПС, not a
//! norm). The taxes of the month of the vacation are not recalculated.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use crate::hr::Employee;
use crate::payroll::calc::vacation_storno::is_storno;
use crate::payroll::calc::{ACCRUAL_DOC, T_TAXES, accrual_rows, doc_period};
use crate::payroll::documents::payroll_accrual::model::TaxLine;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::regforms::tax_calc::{DfRow, amount_of};

/// The debt of an employee after the storno, and the first day it can be returned.
struct Debt {
    since: chrono::NaiveDate,
    amount: Amount,
}

/// Subtracts from графа 3 of the month `p` what the employees returned in it of their debts after
/// the storno, up to the debt. A return of another overpayment is not a return of the income: графа
/// 3 did not include it.
pub(in crate::payroll::regforms) fn returned_columns(
    ctx: &ReadCtx<'_>,
    org: &Id,
    p: Period,
    kinds: &Kinds,
    df: &mut BTreeMap<(Id, IncomeFeature), DfRow>,
) -> Result<()> {
    let now = returns(ctx, org, p.first_day(), p.last_day())?;
    if now.is_empty() {
        return Ok(());
    }
    let debts = debts(ctx, org, p, kinds)?;
    for (employee, returned) in now {
        let Some(debt) = debts.get(&employee) else {
            continue;
        };
        let before = match p.first_day().pred_opt() {
            Some(end) if end >= debt.since => returns(ctx, org, debt.since, end)?
                .remove(&employee)
                .into_iter()
                .sum(),
            _ => Amount::ZERO,
        };
        let left = (debt.amount - before).max_of(Amount::ZERO);
        let of_debt = returned.min_of(left);
        if !of_debt.is_positive() {
            continue;
        }
        let key = (employee, IncomeFeature::WAGES);
        let row = match df.entry(key) {
            Entry::Occupied(row) => row.into_mut(),
            Entry::Vacant(place) => {
                let rnokpp = Employee::load(ctx, &employee)?.rnokpp;
                place.insert(DfRow::new(employee, &rnokpp, IncomeFeature::WAGES))
            }
        };
        row.paid -= of_debt;
    }
    Ok(())
}

/// The money the employees returned from `from` to `to`: Дт 30, 31, 33 Кт 661 by employee.
fn returns(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: chrono::NaiveDate,
    to: chrono::NaiveDate,
) -> Result<BTreeMap<Id, Amount>> {
    let chart = ctx.chart()?;
    let mut out: BTreeMap<Id, Amount> = BTreeMap::new();
    for e in ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        from: Some(from),
        to: Some(to),
        cr: Some(module_sdk_ledger::acc::WAGES.code().into()),
        ..Default::default()
    })? {
        let g = &e.entry;
        let money = module_sdk_ledger::acc::MONEY
            .members()
            .iter()
            .any(|m| chart.is_under(&g.dr, m.code()));
        if !money {
            continue;
        }
        let employee = chart
            .get(&g.cr)
            .and_then(|a| a.subconto_index("employee"))
            .and_then(|i| g.cr_sub[i].clone())
            .map(|s| {
                module_sdk_ledger::stored_subconto(ctx.app(), "employee", Some(&g.cr), Some(&s))
            })
            .transpose()?
            .flatten();
        if let Some(employee) = employee {
            *out.entry(employee).or_insert(Amount::ZERO) += g.amount;
        }
    }
    Ok(out)
}

/// The debts that the monthly payrolls up to the month `p` left on 661 after a storno: what the
/// employee was paid above the accrued less the taxes and the deductions.
fn debts(ctx: &ReadCtx<'_>, org: &Id, p: Period, kinds: &Kinds) -> Result<BTreeMap<Id, Debt>> {
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![ACCRUAL_DOC.into()]),
        to: Some(p.last_day()),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let f = TaxLine::F;
    let mut out: BTreeMap<Id, Debt> = BTreeMap::new();
    for doc in docs {
        let Some(month) = doc_period(&doc)? else {
            continue;
        };
        let rows = accrual_rows(&doc, month)?;

        for line in doc.rows(T_TAXES) {
            let Some(employee) = line.read(f.employee)?.map(|e| e.id()) else {
                continue;
            };
            let mine: Vec<_> = rows.iter().filter(|r| r.employee == employee).collect();
            if !mine.iter().any(|r| is_storno(r)) {
                continue;
            }
            let mut net = Amount::ZERO;
            for r in mine {
                if !kinds.require(&r.kind)?.tax_only {
                    net += r.amount;
                }
            }
            net -= amount_of(line, f.pdfo)?
                + amount_of(line, f.military_levy)?
                + amount_of(line, f.deductions)?;
            let left = amount_of(line, f.to_pay)? - net;
            if left.is_positive() {
                let debt = out.entry(employee).or_insert(Debt {
                    since: doc.date,
                    amount: Amount::ZERO,
                });
                debt.amount += left;
            }
        }
    }
    Ok(out)
}
