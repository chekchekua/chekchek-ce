//! The rates of a month as they apply to a person ([`StaffRates`]): the ПДФО of the wages of a
//! nonresident is not above the rate of a treaty that his card states
//! ([`crate::payroll::extensions::person::WageTreaty`], ст. 103 ПКУ). It is the only place that
//! decides it, so the payroll of the month, the first half, the separate payments, 4ДФ and the
//! checks take one rate. The military levy does not change.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use module_sdk_ledger::kernel::trace::{Calc, Source, Unit, Val};
use module_sdk_ledger::kernel::{Percent, Year};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_treaty::TreatyRate;

use super::Rates;
use crate::hr::Employee;
use crate::payroll::domain::rules::Hundred;
use crate::payroll::domain::rules::taxes::reasons::WAGE_TREATY_RATE;
use crate::payroll::extensions::person::{Nonresident, TAX_STATUSES};

/// The rates of a month for the employees of an organization.
pub struct StaffRates<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    p: Period,
    month: Rates,
    /// The treaties by the employee record: a card is read once, however often a document asks.
    treaties: RefCell<HashMap<Id, Option<TreatyRate>>>,
}

impl<'a> StaffRates<'a> {
    /// The rates of month `p` ([`Rates::of_month`]).
    pub fn of_month(
        ctx: &'a dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        p: Period,
    ) -> Result<Self> {
        Ok(StaffRates {
            ctx,
            p,
            month: Rates::of_month(ctx, org, p)?,
            treaties: RefCell::default(),
        })
    }

    /// The rates that are the same for everybody.
    pub fn month(&self) -> &Rates {
        &self.month
    }

    /// The rates of an employee.
    pub fn of(&self, emp: &Employee) -> Result<Cow<'_, Rates>> {
        let known = self.treaties.borrow().get(&emp.id).copied();
        let treaty = match known {
            Some(treaty) => treaty,
            None => {
                let treaty = treaty_of(self.ctx, emp, self.p)?;
                self.treaties.borrow_mut().insert(emp.id, treaty);
                treaty
            }
        };
        Ok(self.month.lowered_by(emp, treaty))
    }

    /// [`StaffRates::of`] by the id of the record.
    pub fn of_id(&self, employee: &Id) -> Result<Cow<'_, Rates>> {
        self.of(&Employee::load(self.ctx, employee)?)
    }
}

/// The rate of the treaty for the wages of `emp` in force on the last day of month `p`.
fn treaty_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    emp: &Employee,
    p: Period,
) -> Result<Option<TreatyRate>> {
    if emp.employment.is_contractor() {
        return Ok(None);
    }
    let nonresident = Nonresident::of(ctx, emp, p.last_day())?;
    Ok(nonresident
        .as_ref()
        .and_then(Nonresident::wage_treaty)
        .and_then(|treaty| treaty.rate_in(Year::of(p.last_day()))))
}

/// The rates of the Code that the treaty of a person lowered.
#[derive(Debug, Clone, PartialEq)]
pub struct LoweredRates {
    treaty: TreatyRate,
    src: Source,
    pdfo: Percent,
    diia_pdfo: Option<Percent>,
}

impl Rates {
    /// The rates of month `p` for the wages of `emp`: with a treaty in force on the last day of the
    /// month, each ПДФО rate is not above it. An act under a civil-law or gig contract states its
    /// treaty itself.
    pub fn of_person(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        emp: &Employee,
        p: Period,
    ) -> Result<Cow<'_, Rates>> {
        Ok(self.lowered_by(emp, treaty_of(ctx, emp, p)?))
    }

    /// The rates not above the `treaty` of `emp`.
    fn lowered_by(&self, emp: &Employee, treaty: Option<TreatyRate>) -> Cow<'_, Rates> {
        let Some(treaty) = treaty else {
            return Cow::Borrowed(self);
        };

        let src = Source::catalog(
            module_sdk_ledger::people::PERSON,
            emp.person.id(),
            TAX_STATUSES,
        );
        Cow::Owned(Rates {
            pdfo_rate: treaty.applied(self.pdfo_rate),
            diia_pdfo_rate: self.diia_pdfo_rate.map(|rate| treaty.applied(rate)),
            lowered: Some(LoweredRates {
                treaty,
                src,
                pdfo: self.pdfo_rate,
                diia_pdfo: self.diia_pdfo_rate,
            }),
            ..self.clone()
        })
    }

    /// The ПДФО rate of the Code.
    pub(super) fn pdfo_of_code(&self) -> Percent {
        match &self.lowered {
            Some(lowered) => lowered.pdfo,
            None => self.pdfo_rate,
        }
    }

    /// The Дія Сіті rate of the Code; `applied` is the one of [`Rates::diia_percent_for`].
    pub(super) fn diia_of_code(&self, applied: Percent) -> Percent {
        match self.lowered.as_ref().and_then(|l| l.diia_pdfo) {
            Some(of_code) => of_code,
            None => applied,
        }
    }

    /// The rate `of_code` of a trace, or the rate of the treaty if it is smaller.
    pub(super) fn with_treaty_t(&self, c: &mut Calc, of_code: Val) -> Val {
        let Some(lowered) = &self.lowered else {
            return of_code;
        };
        let percent = c.percent("treatyRate", lowered.treaty.percent().value(), || {
            lowered.src.clone()
        });
        let of_treaty = Hundred::new(c, "hundred", Unit::Coef).divide(c, &percent);
        let of_treaty = c.as_unit(of_treaty, Unit::Rate);
        let applied = c.min(&of_code, &of_treaty);
        c.because(applied, WAGE_TREATY_RATE)
    }
}
