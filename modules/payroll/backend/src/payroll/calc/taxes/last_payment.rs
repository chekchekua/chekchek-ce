//! The recalculation of the income tax by the last payment to a dismissed employee ([`recalculate`]).
//!
//! ПКУ пп. 169.4.2 «в»: the employer recalculates the wage income and the social tax benefit «під
//! час проведення остаточного розрахунку з платником податку, який припиняє трудові відносини з
//! таким роботодавцем»; пп. 169.3.4: the month of the dismissal is the last month of the benefit.
//! КЗпП ч. 1 ст. 116: everything due is paid on the day of the dismissal, so the benefit does not
//! wait for the payroll of the month.

use module_sdk_ledger::document::party_pass;
use module_sdk_ledger::kernel::trace::Trace;
use module_sdk_ledger::prelude::*;

use super::records::{Record, TaxMonth};
use super::{psp, tax_field};
use crate::hr::{Employee, EmploymentType, PersonInfo};
use crate::payroll::calc::{Env, PayrollDocs, T_TAXES};
use crate::payroll::documents::payroll_accrual::model::TaxLine;
use crate::payroll::explain::taxes as rule;

/// What the last payment recalculates the taxes of the month with. Stored in its row of the taxes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MonthTaxes {
    /// The social tax benefit the payment applies: that of the month less `psp` of the earlier
    /// separate documents of the month.
    pub psp: Amount,
    /// The bases and the withholdings of the earlier separate documents of the month.
    pub other_pdfo_base: Amount,
    pub other_pdfo: Amount,
    pub other_military_levy_base: Amount,
    pub other_military_levy: Amount,
}

/// The recalculation of the month with the trace of the benefit.
pub(crate) struct LastPayment {
    pub month: MonthTaxes,
    pub psp: Option<Trace>,
}

/// The recalculation of month `p` for the rows of `doc`, the last payment to `emp`. `None` when it
/// stays with the payroll of the month: that payroll is posted already (it is calculated again after
/// a late dismissal), or the employer is a resident of Дія Сіті (two rates, wages above the limit of
/// the benefit).
pub(crate) fn recalculate(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: &Employee,
    p: Period,
) -> Result<Option<LastPayment>> {
    let env = Env::load(ctx, doc.org)?;
    let others: Vec<Id> = env.same_person(emp).iter().map(|e| e.id).collect();
    let ids: Vec<Id> = std::iter::once(emp.id).chain(others).collect();
    if payroll_posted(&env, doc, p, &ids)? {
        return Ok(None);
    }
    let month = TaxMonth::read(&env, doc, p)?;
    if month.rates.month().diia_pdfo_rate.is_some() {
        return Ok(None);
    }

    let records = party_pass::grouped_by_party(ctx, &doc.org, &ids, || {
        ids.iter()
            .enumerate()
            .map(|(row, id)| month.record(row, id, false))
            .collect::<Result<Vec<Record>>>()
    })?;
    let own = &records[0];
    let mut last = LastPayment {
        month: MonthTaxes {
            psp: Amount::ZERO,
            other_pdfo_base: own.other.pdfo_base,
            other_pdfo: own.other_pdfo,
            other_military_levy_base: own.other.military_levy_base,
            other_military_levy: own.other_military_levy,
        },
        psp: None,
    };
    // An internal part-time job takes what the main record leaves of the benefit, which is known
    // when the month of the main record is accrued.
    if own.emp.employment == EmploymentType::InternalCombo {
        return Ok(Some(last));
    }

    let person: Vec<&Record> = records.iter().collect();
    let info = PersonInfo::of(ctx, &own.emp)?;
    let whole = psp::of_person(&month, &person, &info).swap_remove(0);
    let taken = month.taken_psp(&emp.id);
    if taken.is_zero() {
        last.month.psp = whole.amount;
        last.psp = whole.trace;
    } else {
        let mut c = month.ex.calc();
        let benefit = c.child("psp", whole.trace, whole.amount);
        let taken = c.amount("pspOtherDocs", taken, || tax_field(0, "psp"));
        let left = c.sub_nonzero(&benefit, &taken);
        last.month.psp = left.amount();
        last.psp = c.finish(rule::PSP, &left);
    }
    Ok(Some(last))
}

/// Whether a posted payroll of month `p` has the taxes of one of `employees`.
fn payroll_posted(env: &Env<'_>, doc: &Document, p: Period, employees: &[Id]) -> Result<bool> {
    let docs = PayrollDocs::load_from(env.ctx, &doc.org, p, None)?;
    let employee = TaxLine::F.employee.name();
    for id in docs.by_period.get(&p).into_iter().flatten() {
        let payroll = env.ctx.document(id)?;
        for row in payroll.rows(T_TAXES) {
            let of = row.get_id(employee)?;
            if of.is_some_and(|e| employees.contains(&e)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
