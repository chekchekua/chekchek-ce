//! The posted deduction orders of a month ([`active_orders`]) and what the register
//! `payroll.deductions` has for an order before a document: due and withheld by month, and the
//! balance of an order of alimony.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::trace::{DocRef, Source};
use module_sdk_ledger::kinds;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, FieldSet, Ref, RegisterRecord};

use crate::payroll::documents::deduction_order::{
    CHILDREN, DEDUCTION_DOC, DeductionKind, DeductionMethod, DeductionOrderHeader, EXECUTOR_DEBTS,
};
use crate::payroll::domain::rules;
use crate::payroll::registers::payroll_deductions::{DEDUCTIONS_REGISTER, DeductionMove};

/// A posted deduction order.
#[derive(Debug, Clone, PartialEq)]
pub struct DeductionOrder {
    pub id: Id,
    pub number: String,
    pub date: chrono::NaiveDate,
    pub version: i64,
    pub employee: Id,
    pub kind: DeductionKind,
    pub method: DeductionMethod,
    pub recipient: Option<Id>,
    pub contract: Option<Id>,
    pub from: chrono::NaiveDate,
    pub to: Option<chrono::NaiveDate>,
    /// The «Частка» field: a common fraction kept exactly (ст. 183 СК).
    pub share: Option<module_sdk_ledger::kernel::Fraction>,
    pub percent: Option<Percent>,
    pub amount: Amount,
    pub debt_total: Amount,
    pub min_guaranteed: bool,
    pub children: Vec<chrono::NaiveDate>,
    /// The day the employee was notified of a damage order (ст. 136 КЗпП).
    pub notified_on: Option<chrono::NaiveDate>,
    /// The arrears of alimony the executor calculated: the date and the sum, by date (Закон
    /// № 1404-VIII, ст. 71 ч. 3, 4).
    pub executor_debts: Vec<ExecutorDebt>,
}

/// A calculation of the arrears by the executor: a row of [`EXECUTOR_DEBTS`].
#[derive(Debug, Clone, PartialEq)]
pub struct ExecutorDebt {
    /// The row of the table (the source of the operand of a trace).
    pub row: usize,
    pub as_of: chrono::NaiveDate,
    pub debt: Amount,
}

impl DeductionOrder {
    fn read(d: &Document) -> Result<Option<Self>> {
        // As a draft: an order without its employee or start is not applied (the posting requires
        // them).
        let h = DeductionOrderHeader::read_draft(&d.header).strict()?;
        let (Some(employee), Some(from), Some(kind), Some(method)) =
            (h.employee, h.start_date, h.kind, h.method)
        else {
            return Ok(None);
        };
        let children = d
            .table_draft(CHILDREN)
            .strict()?
            .into_iter()
            .filter_map(|r| r.birth_date)
            .collect();
        let mut executor_debts: Vec<ExecutorDebt> = d
            .table_draft(EXECUTOR_DEBTS)
            .strict()?
            .into_iter()
            .enumerate()
            .filter_map(|(row, r)| {
                Some(ExecutorDebt {
                    row,
                    as_of: r.as_of?,
                    // saturate: a blank sum of a calculation is «заборгованості немає» — the default of the field
                    debt: r.debt_amount.unwrap_or_default(),
                })
            })
            .collect();
        executor_debts.sort_by_key(|e| e.as_of);
        Ok(Some(DeductionOrder {
            id: d.id,
            number: d.number.clone(),
            date: d.date,
            version: d.version,
            employee: employee.id(),
            kind,
            method,
            recipient: h.recipient.map(|r| r.id()),
            contract: h.contract.map(|c| c.id()),
            from,
            to: h.end_date,
            share: h.share,
            percent: h.percent.map(|p| Percent::new(p.decimal())),
            // saturate: an order without a fixed amount or percent of this method deducts 0 here; its method decides the sum
            amount: h.amount.unwrap_or_default(),
            // saturate: an order without a fixed amount or percent of this method deducts 0 here; its method decides the sum
            debt_total: h.debt_total.unwrap_or_default(),
            min_guaranteed: h.min_guaranteed.is_some_and(|b| b),
            children,
            notified_on: h.notified_on,
            executor_debts,
        }))
    }

    /// The percent of an order in percent of the income. Posting requires it, so an order without
    /// one is damaged: the error names the order, and nothing is withheld at a guess.
    pub(super) fn percent_of_income(&self) -> Result<Percent> {
        self.percent.ok_or_else(|| {
            Error::business(format!(
                "Утримання № {} від {}: спосіб — відсоток, а відсоток у документі не вказано",
                self.number,
                module_sdk_ledger::kernel::format_date_ua(self.date)
            ))
        })
    }

    /// An order field as the source of a trace operand.
    pub(super) fn source(&self, field: &str) -> Source {
        Source::document_field(
            DocRef::new(self.id, DEDUCTION_DOC, self.number.clone(), self.date)
                .version(self.version),
            field,
        )
    }

    /// The order itself as the source of an operand, for the numerator and the denominator of the
    /// «Частка» field: the field keeps the fraction as the text «1/3», not either number.
    pub(super) fn source_doc(&self) -> Source {
        Source::document(
            DocRef::new(self.id, DEDUCTION_DOC, self.number.clone(), self.date)
                .version(self.version),
        )
    }

    fn active_in(&self, p: Period) -> bool {
        self.from <= p.last_day() && self.to.is_none_or(|t| p.first_day() <= t)
    }
}

/// Posted deduction orders of the employees `employees` of an organization active in a month:
/// their orders by the index of the parties, in the order of the books.
pub fn active_orders(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    employees: &[Id],
    p: Period,
) -> Result<Vec<DeductionOrder>> {
    let docs =
        crate::queries::page::posted_of_parties(ctx, org, &[DEDUCTION_DOC], employees, None, None)?;
    let mut out = Vec::new();
    for d in &docs {
        if let Some(o) = DeductionOrder::read(d)?
            && o.active_in(p)
            && employees.contains(&o.employee)
        {
            out.push(o);
        }
    }
    Ok(out)
}

/// The movements of the deductions register of one order of `employee` visible at `bound`: a read
/// by the key of the register (the employee is its lead dimension; the form of a payment reads
/// them).
pub(crate) fn order_movements(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    employee: Ref<kinds::Employee>,
    order: Ref<DeductionOrder>,
    bound: MomentBound,
) -> Result<Vec<StoredMovement>> {
    let key = RegKey::of(employee).eq(DeductionMove::F.order.name(), order);
    ctx.key_movements(DEDUCTIONS_REGISTER, org, &key, None, Some(bound))
}

/// What was due and withheld for an order before a document, without the movements of the documents
/// `skip` (for the monthly payroll: the separate payments of its month, whose part it counts on its
/// own).
pub(super) fn history(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    employee: Ref<kinds::Employee>,
    order: Ref<DeductionOrder>,
    bound: MomentBound,
    exclude: Option<AnyDocRef>,
    skip: &[Id],
) -> Result<(Amount, Amount)> {
    let months = history_by_month(ctx, org, employee, order, bound, exclude, skip)?;
    Ok(months
        .values()
        .fold((Amount::ZERO, Amount::ZERO), |(due, withheld), m| {
            (due + m.0, withheld + m.1)
        }))
}

/// [`history`] by the months of the deductions: what was due and withheld in each.
pub(super) fn history_by_month(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    employee: Ref<kinds::Employee>,
    order: Ref<DeductionOrder>,
    bound: MomentBound,
    exclude: Option<AnyDocRef>,
    skip: &[Id],
) -> Result<BTreeMap<Period, (Amount, Amount)>> {
    let list = order_movements(ctx, org, employee, order, bound)?;
    let mut out: BTreeMap<Period, (Amount, Amount)> = BTreeMap::new();
    for m in list.into_iter().filter(|m| {
        exclude.is_none_or(|x| m.recorder_id != x.id()) && !skip.contains(&m.recorder_id)
    }) {
        let s = |a: Amount| if m.sign < 0 { -a } else { a };
        let r = DeductionMove::from_reg_row(&m.row)?;
        let month = out.entry(r.action_period).or_default();
        month.0 += s(r.due);
        month.1 += s(r.withheld);
    }
    Ok(out)
}

/// The balance of an order of alimony before month `p` ([`rules::AlimonyBalance`]) by its months
/// `history` and the calculations of the executor: a calculation «станом на» a day replaces the
/// balance of the months ended by that day (Закон № 1404-VIII, ст. 71 ч. 3, 4), the later months
/// go on from its sum. The second value — the calculation the balance goes on from.
pub(super) fn alimony_balance<'o>(
    o: &'o DeductionOrder,
    history: &BTreeMap<Period, (Amount, Amount)>,
    p: Period,
) -> (rules::AlimonyBalance, Option<&'o ExecutorDebt>) {
    // The last calculation that covers only months ended before `p`: one as of the first day of `p`
    // too, the executor dates it by the day it is made.
    let calculated = o
        .executor_debts
        .iter()
        .rev()
        .find(|e| e.as_of <= p.first_day());
    let start = match calculated {
        Some(e) => rules::AlimonyBalance::calculated(e.debt),
        None => rules::AlimonyBalance::default(),
    };
    let balance = history
        .iter()
        .filter(|(m, _)| calculated.is_none_or(|e| e.as_of < m.last_day()))
        .fold(start, |b, (_, (due, withheld))| b.after(*due, *withheld));
    (balance, calculated)
}
