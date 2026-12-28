//! `module_sdk_ledger::ports::WithheldIncomeTax`: the ПДФО of a document of the payroll by the
//! budget account it is paid to. The parts by income feature are those the document posted to
//! `payroll.taxes` ([`posted_parts`]); a Дія Сіті resident pays the 5 % of its specialists to a
//! code of its own, and the 18 % of its other income (sick pay, benefits) to the code of the
//! income other than wages (ЗІР № 43685, № 43736).

use std::collections::BTreeMap;

use module_sdk_ledger::core_catalogs::IncomeTaxBudget;
use module_sdk_ledger::kernel::{Percent, Rounding};
use module_sdk_ledger::ports::WithheldIncomeTax;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Kind, TypedRow};

use crate::hr::{Employee, EmploymentType};
use crate::payroll::documents::burial_aid::{BurialAid, BurialAidHeader};
use crate::payroll::documents::salary_payment::{PAYMENT_DOC, PaymentLine, T_PAYMENTS};
use crate::payroll::domain::rules::psp_on_general;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::queries::diia::{is_specialist, preferential_rate};
use crate::payroll::registers::payroll_accruals::recorder_accruals;
use crate::payroll::registers::payroll_taxes::{posted_parts, recorder_benefits};

/// The provider of the port.
pub struct WithheldByPayroll;

/// The ПДФО by budget.
type Budgets = BTreeMap<IncomeTaxBudget, Amount>;

impl WithheldIncomeTax for WithheldByPayroll {
    fn by_budget(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        recorder: AnyDocRef,
    ) -> Result<Vec<(IncomeTaxBudget, Amount)>> {
        let Some(doc) = ctx.document_opt(&recorder.id())? else {
            return Ok(Vec::new());
        };
        let budgets = match doc.doc_type.as_str() {
            PAYMENT_DOC => of_fee_advances(ctx, &doc)?,
            BurialAid::CODE => of_burial_aid(&doc)?,
            _ => of_accruals(ctx, org, &doc)?,
        };
        Ok(budgets
            .into_iter()
            .filter(|(_, sum)| !sum.is_zero())
            .collect())
    }
}

/// The parts of a document that accrues income (the register `payroll.taxes`).
fn of_accruals(ctx: &dyn PostingReads, org: &Id, doc: &Document) -> Result<Budgets> {
    let mut out = Budgets::new();
    let parts = posted_parts(ctx, org, AnyDocRef(doc.id))?;
    if parts.is_empty() {
        return Ok(out);
    }

    let Some(rate) = preferential_rate(ctx, org, Period::of(doc.date))? else {
        for part in parts.values() {
            for (feature, tax) in part.iter() {
                *out.entry(feature.budget()).or_default() += tax.pdfo;
            }
        }
        return Ok(out);
    };

    let incomes = Income::by_employee(ctx, org, doc)?;
    for (employee, part) in &parts {
        let withheld = part.pdfo();
        let specialist = is_specialist(&Employee::load(ctx, employee)?);
        let own = match incomes.get(employee) {
            _ if !specialist => Amount::ZERO,
            Some(income) => income.preferential_tax(rate, withheld),
            // A correction of the tax alone.
            None => withheld,
        };
        *out.entry(IncomeTaxBudget::DiiaCity).or_default() += own;
        *out.entry(IncomeTaxBudget::Other).or_default() += withheld - own;
    }
    Ok(out)
}

/// The taxable income of an employee in a document of a Дія Сіті month.
#[derive(Default)]
struct Income {
    /// Taxed at the preferential rate.
    preferential: Amount,
    /// Taxed at the general rate.
    general: Amount,
    /// The social tax benefit the document applied.
    benefit: Amount,
}

impl Income {
    /// The incomes of the employees of `doc`.
    fn by_employee(ctx: &dyn PostingReads, org: &Id, doc: &Document) -> Result<BTreeMap<Id, Self>> {
        let kinds = Kinds::load(ctx)?;
        let mut out: BTreeMap<Id, Self> = BTreeMap::new();
        for f in recorder_accruals(ctx, org, AnyDocRef(doc.id))? {
            let kind = kinds.require(&f.kind)?;
            if !kind.pdfo {
                continue;
            }
            let income = out.entry(f.employee).or_default();
            if kind.diia_preferential {
                income.preferential += f.amount;
            } else {
                income.general += f.amount;
            }
        }

        for (employee, benefit) in recorder_benefits(ctx, org, AnyDocRef(doc.id))? {
            out.entry(employee).or_default().benefit += benefit;
        }
        Ok(out)
    }

    /// The part of `withheld` at the preferential `rate`: all of it when there is no other taxable
    /// income.
    fn preferential_tax(&self, rate: Percent, withheld: Amount) -> Amount {
        if self.general.is_zero() {
            return withheld;
        }
        let of_preferential =
            self.benefit - psp_on_general(self.general, self.preferential, self.benefit);
        let base = self.preferential - of_preferential.min_of(self.preferential);
        base.percent(rate, Rounding::Kopeck).min_of(withheld)
    }
}

/// The ПДФО that a payment withheld from an advance of a fee paid before its act (ПКУ пп.
/// 168.1.2): the fee of a gig contract is taxed as the income of a specialist.
fn of_fee_advances(ctx: &dyn PostingReads, doc: &Document) -> Result<Budgets> {
    let mut out = Budgets::new();
    let mut resident = None;
    for row in doc.rows(T_PAYMENTS) {
        let withheld = row.read_or_default(PaymentLine::F.pdfo)?;
        let Some(employee) = row.read(PaymentLine::F.employee)? else {
            continue;
        };
        if withheld.is_zero() {
            continue;
        }

        let gig = Employee::load(ctx, &employee.id())?.employment == EmploymentType::Gig;
        let preferential = match resident {
            Some(known) => known,
            None => preferential_rate(ctx, &doc.org, Period::of(doc.date))?.is_some(),
        };
        resident = Some(preferential);
        let budget = if gig && preferential {
            IncomeTaxBudget::DiiaCity
        } else {
            IncomeTaxBudget::Other
        };
        *out.entry(budget).or_default() += withheld;
    }
    Ok(out)
}

/// The ПДФО of the burial aid above the limit (ознака доходу 146).
fn of_burial_aid(doc: &Document) -> Result<Budgets> {
    let withheld = doc.header.read_req(BurialAidHeader::F.pdfo)?;
    Ok(Budgets::from([(IncomeTaxBudget::Other, withheld)]))
}
