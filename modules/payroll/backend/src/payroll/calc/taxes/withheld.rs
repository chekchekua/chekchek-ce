//! The PDFO and the military levy of one record in the month ([`record_taxes`]): the tax on the
//! whole income of the month less what the separate documents of the month withheld.

use module_sdk_ledger::kernel::trace::{Calc, Source, Trace, Val};
use module_sdk_ledger::prelude::*;

use super::psp::RecordPsp;
use super::records::{Record, TaxMonth};
use super::{BaseOf, BaseTerm, EmployeeTaxes, TaxTraces, base_t, tax_field};
use crate::payroll::calc::T_ACCRUALS;
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::taxes::{reasons, zero_t};
use crate::payroll::explain::taxes as rule;

/// The row of the table `taxes` of a record with the benefit `psp`. The ESV and the deductions are
/// added later.
pub(super) fn record_taxes(month: &TaxMonth<'_>, record: &Record, psp: RecordPsp) -> EmployeeTaxes {
    let (pdfo, pdfo_trace) = pdfo(month, record, &psp);
    let (military_levy, military_levy_trace) = military_levy(month, record);
    EmployeeTaxes {
        employee: record.emp.id,
        row: record.row,
        accrued: record.own.accrued,
        other_accrued: record.other.accrued,
        benefit: record.own.benefit + record.other.benefit,
        pdfo_base: record.pdfo_base(),
        own_pdfo_base: record.pdfo_base() - record.other.pdfo_base,
        military_levy_base: record.military_levy_base(),
        own_military_levy_base: record.military_levy_base() - record.other.military_levy_base,
        psp: psp.amount,
        other_psp: month.taken_psp(&record.emp.id),
        psp_kind: psp.kind,
        other_pdfo: record.other_pdfo,
        other_military_levy: record.other_military_levy,
        pdfo,
        military_levy,
        esv: Amount::ZERO,
        deductions: Amount::ZERO,
        storno_unwithheld: Amount::ZERO,
        to_pay: record.own.accrued - pdfo - military_levy,
        traces: TaxTraces {
            pdfo_base: income_base_trace(month, record, BaseOf::Pdfo, month.ex.calc()),
            psp: psp.trace,
            pdfo: pdfo_trace,
            military_levy: military_levy_trace,
            to_pay: None,
        },
    }
}

/// The trace of a tax base of the month (`payroll.income_bases`); `None` while recording is off.
fn income_base_trace(
    month: &TaxMonth<'_>,
    record: &Record,
    of: BaseOf,
    mut c: Calc,
) -> Option<Trace> {
    if !month.ex.is_on() {
        return None;
    }
    let terms: Vec<BaseTerm> = record
        .own
        .terms
        .iter()
        .chain(&record.other.terms)
        .cloned()
        .collect();
    let base = base_t(&mut c, &terms, &record.rates, of);
    let base = if record.exceeded_by_storno(base.amount()) {
        let zero = zero_t(&mut c);
        let v = c.max(&base, &zero);
        c.because(v, reasons::VACATION_STORNO_TO_ZERO)
    } else {
        base
    };
    c.finish(rule::INCOME_BASES, &base)
}

/// The PDFO (`payroll.pdfo`; for a Дія Сіті specialist, `payroll.pdfo_diia_city`).
fn pdfo(month: &TaxMonth<'_>, record: &Record, psp: &RecordPsp) -> (Amount, Option<Trace>) {
    let row = record.row;
    let mut c = month.ex.calc();
    let income = c.amount("income", record.pdfo_base(), || tax_field(row, "pdfoBase"));
    let psp_v = if psp.amount.is_zero() {
        if let Some(refusal) = psp.refusal.clone() {
            c.note(refusal);
        }
        zero_t(&mut c)
    } else {
        c.child("psp", psp.trace.clone(), psp.amount)
    };
    let rate = record.rates.pdfo_rate_t(&mut c, "rate");
    let (tax, applied_rule) = match record.rates.diia_percent_for(&record.emp) {
        Some(percent) => {
            let preferential = preferential_t(&mut c, record);
            let general = c.sub_nonzero(&income, &preferential);
            let diia_rate = record.rates.diia_percent_t(&mut c, "diiaRate", percent);
            let tax =
                rules::pdfo_diia_t(&mut c, &general, &preferential, &psp_v, &rate, &diia_rate);
            (tax, rule::PDFO_DIIA_CITY)
        }
        None => (rules::pdfo_t(&mut c, &income, &psp_v, &rate), rule::PDFO),
    };
    let other = c.amount("otherPdfo", record.other_pdfo, || {
        tax_field(row, "otherPdfo")
    });
    let left = c.sub_nonzero(&tax, &other);
    (left.amount(), c.finish(applied_rule, &left))
}

/// The part of the PDFO base that is preferential Дія Сіті income.
fn preferential_t(c: &mut Calc, record: &Record) -> Val {
    let emp = record.emp.id;
    let rows = record.own.diia_rows + record.other.diia_rows;
    let amount = if record.exceeded_by_storno(record.own.pdfo_base + record.other.pdfo_base) {
        Amount::ZERO
    } else {
        record.own.diia_base + record.other.diia_base
    };
    c.amount("preferential", amount, || {
        Source::rows(T_ACCRUALS, rows)
            .filter("employee", emp)
            .filter("diiaPreferential", true)
    })
}

/// The military levy (`payroll.military_levy`); its base is `payroll.income_bases`.
fn military_levy(month: &TaxMonth<'_>, record: &Record) -> (Amount, Option<Trace>) {
    let row = record.row;
    let mut c = month.ex.calc();
    let base_trace = income_base_trace(month, record, BaseOf::MilitaryLevy, c.nested());
    let base = c.child("base", base_trace, record.military_levy_base());
    let rate = record.rates.military_levy_rate_t(&mut c, "rate");
    let levy = rules::military_levy_t(&mut c, &base, &rate);
    let other = c.amount("otherMilitaryLevy", record.other_military_levy, || {
        tax_field(row, "otherMilitaryLevy")
    });
    let left = c.sub_nonzero(&levy, &other);
    (left.amount(), c.finish(rule::MILITARY_LEVY, &left))
}
