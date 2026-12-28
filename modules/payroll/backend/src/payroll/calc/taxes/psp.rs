//! The social tax benefit (ПСП) of a person's records in the month ([`of_person`]).
//!
//! There is one benefit per person, and the limit counts the wage income of all the person's records
//! (the same tax agent). The benefit goes to the record of the main place of work, else of an
//! external part-time job: one benefit from one employer (п. 169.1 ПКУ) at one place the payer
//! chooses by application (пп. 169.2.1, 169.2.2). An internal part-time job takes what the main
//! record leaves (п. 169.1: the wage income from one employer).

use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Trace, Val, Value};
use module_sdk_ledger::prelude::*;

use super::records::{Record, TaxMonth};
use super::tax_field;
use crate::hr::{EMPLOYEE, Employee, EmploymentType, PersonInfo, PspDecision, PspGrant};
use crate::payroll::calc::T_ACCRUALS;
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::taxes::{
    psp_highest_limit_t, psp_refusal, psp_refusal_ordered, reasons, zero_t,
};
use crate::payroll::explain::taxes as rule;
use crate::payroll::registers::payroll_accruals::ACCRUALS;

/// The benefit of one record.
pub(super) struct RecordPsp {
    pub amount: Amount,
    pub trace: Option<Trace>,
    /// Why the record has no benefit (only while recording is on).
    pub refusal: Option<Reason>,
    /// Kind of the benefit applied, empty without a benefit.
    pub kind: String,
}

/// The benefits of a person's `records`, in their order.
pub(super) fn of_person(
    month: &TaxMonth<'_>,
    records: &[&Record],
    info: &PersonInfo,
) -> Vec<RecordPsp> {
    let holder = holder(records);
    let mut person = PersonPsp {
        month,
        records,
        info,
        whole: None,
        taken: Vec::new(),
    };
    // The holder comes first: the other records take what it leaves.
    let mut out: Vec<(usize, RecordPsp)> = Vec::with_capacity(records.len());
    if let Some(at) = holder {
        out.push((at, person.of_holder(records[at])));
    }
    for (at, record) in records.iter().enumerate() {
        if Some(at) != holder {
            out.push((at, person.of_other(record)));
        }
    }
    out.sort_by_key(|(at, _)| *at);
    out.into_iter().map(|(_, psp)| psp).collect()
}

/// The record that has the person's benefit.
fn holder(records: &[&Record]) -> Option<usize> {
    let of_kind = |kind: EmploymentType| records.iter().position(|r| r.emp.employment == kind);
    of_kind(EmploymentType::Main).or_else(|| of_kind(EmploymentType::ExternalCombo))
}

/// The person's benefit before the bases of the records limit it.
#[derive(Clone)]
struct Whole {
    benefit: Val,
    kind: String,
    /// The reason on the benefit node goes with it to the records that take the remainder (a trace
    /// names every reason of its nodes).
    why: Option<Reason>,
}

/// The benefit of a record before its trace is finished.
struct Applied {
    benefit: Val,
    kind: String,
    refusal: Option<Reason>,
}

impl Applied {
    fn refused(c: &mut Calc, refusal: Option<Reason>) -> Self {
        Applied {
            benefit: zero_t(c),
            kind: String::new(),
            refusal,
        }
    }
}

struct PersonPsp<'a> {
    month: &'a TaxMonth<'a>,
    records: &'a [&'a Record],
    info: &'a PersonInfo,
    whole: Option<Whole>,
    /// The `taxes` rows that took a part of the benefit.
    taken: Vec<(usize, Amount)>,
}

impl PersonPsp<'_> {
    fn of_holder(&mut self, record: &Record) -> RecordPsp {
        let mut c = self.month.ex.calc();
        let decision = self.info.psp_decision(
            &record.emp,
            self.month.p,
            &self.month.rates.month().psp_coefs,
            self.month.sum_children,
        );
        let applied = match decision {
            PspDecision::Granted(grant) => self.granted(&mut c, record, &grant),
            PspDecision::Refused(code) => self.refused(&mut c, record, code),
        };
        self.finish(c, record, applied)
    }

    fn of_other(&mut self, record: &Record) -> RecordPsp {
        let mut c = self.month.ex.calc();
        let internal = record.emp.employment == EmploymentType::InternalCombo;
        let applied = match self.whole.clone().filter(|_| internal) {
            Some(whole) => self.remainder(&mut c, record, whole),
            None => self.of_other_record(&mut c),
        };
        self.finish(c, record, applied)
    }

    fn finish(&mut self, c: Calc, record: &Record, applied: Applied) -> RecordPsp {
        let amount = applied.benefit.amount();
        if amount.is_positive() {
            self.taken.push((record.row, amount));
        }
        RecordPsp {
            amount,
            trace: c.finish(rule::PSP, &applied.benefit),
            refusal: applied.refusal,
            kind: applied.kind,
        }
    }

    /// The benefit the person has a ground for, within the income limit.
    fn granted(&mut self, c: &mut Calc, record: &Record, grant: &PspGrant) -> Applied {
        let rates = self.month.rates.month();
        let recording = self.month.ex.is_on();
        let income = self.income_t(c);
        let base = rates.psp_amount_t(c, "benefit");
        let limit = rates.psp_limit_t(c, "limit");
        let children = children_t(
            c,
            &record.emp,
            grant.children.max(0),
            grant.children_from_card,
        );
        let disabled = (grant.disabled_children > 0).then(|| {
            let person = record.emp.person;
            c.count("disabledChildren", grant.disabled_children, || {
                Source::catalog("person", person.id(), "children")
            })
        });
        let (benefit, limit) = rules::psp_right_t(
            c,
            grant.size,
            &children,
            disabled.as_ref(),
            &base,
            &limit,
            &rates.psp_coefs,
        );
        if grant.size != rules::PspSize::Basic {
            let kind = grant.kind.clone();
            c.note(|| {
                Reason::new(reasons::PSP_SIZE)
                    .param("kind", Value::text(kind))
                    .param("children", &children)
            });
        }

        let benefit = rules::psp_t(c, &income, true, &benefit, &limit);
        if !benefit.is_positive() {
            return Applied {
                benefit,
                kind: String::new(),
                refusal: if recording {
                    psp_refusal(&income, &limit)
                } else {
                    None
                },
            };
        }
        self.whole = Some(Whole {
            benefit: benefit.clone(),
            kind: grant.kind.clone(),
            why: recording.then(|| {
                Reason::new(reasons::PSP_APPLIED)
                    .param("income", &income)
                    .param("limit", &limit)
            }),
        });
        Applied {
            benefit: within_base_t(c, benefit, record),
            kind: grant.kind.clone(),
            refusal: None,
        }
    }

    /// No benefit by the decision `code`. Without an application, the month's income is checked
    /// against the highest limit the person could have. Above it, the benefit is impossible even
    /// with an application, and that is then the reason (пп. 169.4.1 before пп. 169.2.2 ПКУ,
    /// [`psp_refusal_ordered`]).
    fn refused(&self, c: &mut Calc, record: &Record, code: &'static str) -> Applied {
        let why = if code == reasons::PSP_NO_APPLICATION {
            let income = self.income_t(c);
            let limit = self.month.rates.month().psp_limit_t(c, "limit");
            let (children, from_card) = self
                .info
                .psp_children_known(&record.emp, self.month.p.last_day());
            let children = children_t(c, &record.emp, children, from_card);
            let limit = psp_highest_limit_t(c, &children, &limit);
            psp_refusal_ordered(code, &income, &limit)
        } else {
            Reason::new(code)
        };
        let refusal = self.month.ex.is_on().then(|| why.clone());
        c.note(why);
        Applied::refused(c, refusal)
    }

    /// What the other records of the employer leave of the person's benefit.
    fn remainder(&self, c: &mut Calc, record: &Record, whole: Whole) -> Applied {
        if let Some(why) = whole.why {
            c.note(why);
        }
        let taken: Vec<Val> = self
            .taken
            .iter()
            .map(|(row, amount)| {
                let row = *row;
                c.amount("pspOtherRecords", *amount, || tax_field(row, "psp"))
            })
            .collect();
        let taken = match taken.as_slice() {
            [] => zero_t(c),
            [one] => one.clone(),
            many => c.sum(many),
        };
        let left = c.sub_nonzero(&whole.benefit, &taken);
        if !left.is_positive() {
            return self.of_other_record(c);
        }
        let left = c.because(left, reasons::PSP_EMPLOYER_REMAINDER);
        Applied {
            benefit: within_base_t(c, left, record),
            kind: whole.kind,
            refusal: None,
        }
    }

    /// No benefit: another record of the person has it.
    fn of_other_record(&self, c: &mut Calc) -> Applied {
        c.note(reasons::PSP_OTHER_RECORD);
        let refusal = self
            .month
            .ex
            .is_on()
            .then(|| Reason::new(reasons::PSP_OTHER_RECORD));
        Applied::refused(c, refusal)
    }

    /// The person's wage income for the month for the PSP limit, as a trace value (the person's
    /// records, in this document and the others).
    fn income_t(&self, c: &mut Calc) -> Val {
        let p = self.month.p;
        let mut terms = Vec::new();
        for record in self.records {
            let emp = record.emp.id;
            let income = record.psp_income;
            terms.push(c.amount("income", income.own, || {
                Source::rows(T_ACCRUALS, income.own_rows)
                    .filter("employee", emp)
                    .filter("actionPeriod", p)
            }));
            if !income.others.is_zero() {
                terms.push(c.amount("otherIncome", income.others, || {
                    Source::register(ACCRUALS)
                        .filter("employee", emp)
                        .filter("actionPeriod", p)
                }));
            }
        }
        match terms.as_slice() {
            [one] => one.clone(),
            many => c.sum(many),
        }
    }
}

/// The number of children for the benefit, from the card of the individual or of the employee.
fn children_t(c: &mut Calc, emp: &Employee, children: i64, from_card: bool) -> Val {
    let (person, employee) = (emp.person, emp.id);
    c.count("children", children, || {
        if from_card {
            Source::catalog("person", person.id(), "children")
        } else {
            Source::catalog(EMPLOYEE, employee, "pspChildren")
        }
    })
}

/// The benefit, not above the PDFO base of the record.
fn within_base_t(c: &mut Calc, benefit: Val, record: &Record) -> Val {
    let base = c.amount("pdfoBase", record.pdfo_base(), || {
        tax_field(record.row, "pdfoBase")
    });
    if base.decimal() < benefit.decimal() {
        let limited = c.min(&benefit, &base);
        c.because(limited, || {
            Reason::new(reasons::PSP_LIMITED_BY_INCOME).param("pdfoBase", &base)
        })
    } else {
        benefit
    }
}
