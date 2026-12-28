//! The premiums of a voluntary medical insurance the customer paid for the performer
//! ([`crate::payroll::documents::staff_insurance`]): the act of the month withholds their taxes.
//!
//! For a gig specialist of a Дія Сіті resident the premiums within a share of his fee are not taxed
//! (ПКУ пп. 164.2.16 «г»). The performer of a civil-law contract is not in the list, so his premium
//! is taxed whole. The taxed part is a non-cash income: the PDFO at the general rate with the
//! coefficient of п. 164.5 (the rate of 5 % is for the fee alone, пп. 170.14¹.2), the military levy
//! without the coefficient. No ЄСВ; for a civil-law contract the act warns that the law does not
//! settle it when the insurance is a part of the pay.
//!
//! The act takes the premiums paid in the month of its date that no other posted act has taken.

use std::collections::BTreeSet;

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::explain::{Explain, Subject};
use module_sdk_ledger::kernel::trace::{Calc, Source, Trace, Val};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::advance::act_amount;
use super::{GPH_ACT, GphActHeader};
use crate::hr::{Employee, EmploymentType};
use crate::payroll::calc::{AccrualRow, T_ACCRUALS, accrual_rows};
use crate::payroll::documents::staff_insurance::premium::{self, IncomePart, LimitBase, Premium};
use crate::payroll::domain::rules::{natural_base, natural_base_t};
use crate::payroll::explain::premiums::INSURANCE_PREMIUM;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::model::rates::Rates;
use crate::payroll::rules::notices::PayrollDocNotice;

/// The premiums an act taxes.
#[derive(Default)]
pub(super) struct Premiums {
    pub rows: Vec<AccrualRow>,
    paid: Vec<Premium>,
    /// The traces of the tax-free parts of the rows (while the recording is on).
    limits: Vec<Option<Trace>>,
    /// The sum of the premiums.
    total: Amount,
    /// The part of it that is not taxed.
    exempt: Amount,
}

impl Premiums {
    /// The premiums of the month of the act, with the limit from its `fee`.
    pub fn of(
        ctx: &dyn BoundedReads,
        act: &Document,
        person: (&Employee, &Kinds),
        fee: Amount,
        ex: Explain<'_>,
    ) -> Result<Self> {
        let acts = acts_of_month(ctx, act, person.0)?;
        Self::among(ctx, act, &acts, person, fee, ex)
    }

    /// [`Premiums::of`] with the `acts` of the performer in the month.
    pub fn among(
        ctx: &dyn BoundedReads,
        act: &Document,
        acts: &[Document],
        (performer, kinds): (&Employee, &Kinds),
        fee: Amount,
        ex: Explain<'_>,
    ) -> Result<Self> {
        let month = Period::of(act.date);
        let mut paid = premium::paid(ctx, &act.org, (month.first_day(), month.last_day()))?;
        paid.retain(|p| p.employee.id() == performer.id);
        if paid.is_empty() {
            return Ok(Premiums::default());
        }
        let others = OtherActs::than(act, acts)?;
        paid.retain(|p| !others.taken.contains(&p.document.id));

        let kind = kinds.by_code(premium::kind_code(performer.employment))?;
        let mut base = LimitBase {
            income: others.income_with(fee),
            used: others.premiums,
        };
        let mut out = Premiums::default();
        for one in &paid {
            let mut row = one.accrual(kind);
            if performer.employment == EmploymentType::Gig {
                let mut c = ex.calc();
                let part = exempt(&mut c, ctx, month, (&base, one.amount))?;
                row.exempt = part.amount();
                out.limits.push(c.finish(INSURANCE_PREMIUM, &part));
            }
            base.used += one.amount;
            out.total += one.amount;
            out.exempt += row.exempt;
            out.rows.push(row);
        }
        out.paid = paid;
        Ok(out)
    }

    /// The sums the act taxes.
    pub fn sums(&self) -> PremiumSums {
        PremiumSums {
            total: self.total,
            exempt: self.exempt,
        }
    }

    /// Writes the premiums into the header of the act; without them it adds no key.
    pub fn write(&self, act: &mut Document, pdfo: Amount) {
        if self.total.is_zero() {
            return;
        }
        let f = GphActHeader::F;
        act.header.write(f.insurance_premium, self.total);
        act.header.write(f.insurance_exempt, self.exempt);
        act.header.write(f.insurance_pdfo, pdfo);
    }

    /// Explains the rows from `first` of the accruals and the sums of the header.
    pub fn explain(&self, ex: Explain<'_>, first: usize) {
        if !ex.is_on() || self.paid.is_empty() {
            return;
        }
        for (n, one) in self.paid.iter().enumerate() {
            ex.put(
                || Subject::cell(T_ACCRUALS, first + n, "amount"),
                one.trace(ex.calc()),
            );
        }

        let f = GphActHeader::F;
        let sums = |field: &str, code: &'static str, of: fn(&AccrualRow) -> Amount| {
            let mut c = ex.calc();
            let parts: Vec<Val> = self
                .rows
                .iter()
                .enumerate()
                .map(|(n, row)| {
                    c.amount(code, of(row), || {
                        Source::field(format!("{T_ACCRUALS}/{}/{field}", first + n))
                    })
                })
                .collect();
            let sum = c.sum(&parts);
            c.finish(INSURANCE_PREMIUM, &sum)
        };
        ex.put(
            || Subject::field(f.insurance_premium.name()),
            sums("amount", "premium", |r| r.amount),
        );
        // One premium: the limit itself is the explanation of the header.
        let of_exempt = match self.limits.as_slice() {
            [only] => only.clone(),
            _ => sums("exempt", "exemptPart", |r| r.exempt),
        };
        ex.put(|| Subject::field(f.insurance_exempt.name()), of_exempt);
    }
}

/// The tax-free part of a premium of a gig specialist.
fn exempt(
    c: &mut Calc,
    ctx: &dyn BoundedReads,
    month: Period,
    (base, premium): (&LimitBase, Amount),
) -> Result<Val> {
    let paid = c.amount("premium", premium, Source::Input);
    // The fees of several acts are no field of one of them.
    let is_only_act = base.income.len() == 1;
    let fee = || {
        if is_only_act {
            Source::field(GphActHeader::F.amount.name())
        } else {
            Source::calendar(month.first_day(), month.last_day())
        }
    };
    premium::exempt_t(c, ctx, month, base, (&paid, fee))
}

/// The posted acts of the performer in the month of `act`, with `act` as it is now.
pub(super) fn acts_of_month(
    ctx: &dyn BoundedReads,
    act: &Document,
    performer: &Employee,
) -> Result<Vec<Document>> {
    let month = Period::of(act.date);
    let mut out = vec![act.clone()];
    for other in ctx.documents_of_period(&act.org, GPH_ACT, month.first_day(), month.last_day())? {
        let same = other.header.read(GphActHeader::F.employee)? == Some(performer.reference());
        if other.id != act.id && same {
            out.push(other);
        }
    }
    Ok(out)
}

/// What the other posted acts of the performer in the month did.
#[derive(Default)]
struct OtherActs {
    /// Their fees without the pay for the breaks.
    fee: Amount,
    /// The documents of the premiums they have taken, and the sum of these premiums.
    taken: BTreeSet<Id>,
    premiums: Amount,
}

impl OtherActs {
    fn than(act: &Document, acts: &[Document]) -> Result<Self> {
        let f = GphActHeader::F;
        let mut out = OtherActs::default();
        for other in acts.iter().filter(|a| a.id != act.id) {
            out.fee += act_amount(other, f.amount)?;
            out.premiums += act_amount(other, f.insurance_premium)?;
            // A row of the fee names the act itself, a row of a premium its document.
            let sources = accrual_rows(other, Period::of(act.date))?
                .into_iter()
                .filter_map(|r| r.source);
            out.taken.extend(sources.filter(|s| *s != other.id));
        }
        Ok(out)
    }

    /// The fee of the month the limit is counted from: `fee` of the act itself and the other acts.
    fn income_with(&self, fee: Amount) -> Vec<IncomePart> {
        let part = |code: &str, amount| IncomePart {
            code: code.to_string(),
            amount,
        };
        let mut parts = vec![part(premium::FEE_OF_ACT, fee)];
        if !self.fee.is_zero() {
            parts.push(part(premium::FEE_OF_OTHER_ACTS, self.fee));
        }
        parts
    }
}

/// The premiums of an act, as its header keeps them.
#[derive(Clone, Copy)]
pub(super) struct PremiumSums {
    total: Amount,
    /// The part that is not taxed.
    exempt: Amount,
}

impl PremiumSums {
    /// The taxed part.
    pub fn taxed(self) -> Amount {
        self.total - self.exempt
    }

    pub fn taxed_t(self, c: &mut Calc) -> Val {
        let f = GphActHeader::F;
        let total = c.amount("premium", self.total, || {
            Source::field(f.insurance_premium.name())
        });
        let exempt = c.amount("premiumExempt", self.exempt, || {
            Source::field(f.insurance_exempt.name())
        });
        c.sub_nonzero(&total, &exempt)
    }
}

/// The PDFO base of the taxed part of the premiums (п. 164.5 ПКУ).
pub(super) fn base_t(c: &mut Calc, premium: PremiumSums, rates: &Rates) -> (Val, Val) {
    let taxed = premium.taxed_t(c);
    let rate = rates.pdfo_rate_t(c, "pdfoRate");
    (natural_base_t(c, &taxed, &rate), rate)
}

/// The taxed premiums of a saved act for the register of the taxes.
pub(super) struct TaxedPremium {
    pub feature: IncomeFeature,
    pub taxed: Amount,
    /// With the coefficient of п. 164.5 ПКУ.
    pub pdfo_base: Amount,
    pub pdfo: Amount,
}

impl TaxedPremium {
    /// `None` when the act taxes no premium.
    pub fn of(
        ctx: &dyn BoundedReads,
        act: &Document,
        performer: &Employee,
    ) -> Result<Option<Self>> {
        let taxed = taxed_of(act)?;
        if !taxed.is_positive() {
            return Ok(None);
        }

        let rates = Rates::of_month(ctx, &act.org, Period::of(act.date))?;
        Ok(Some(TaxedPremium {
            feature: match performer.employment {
                EmploymentType::Gig => IncomeFeature::GIG_INSURANCE,
                EmploymentType::Gph => IncomeFeature::CONTRACTOR_INSURANCE,
                EmploymentType::Main
                | EmploymentType::InternalCombo
                | EmploymentType::ExternalCombo => IncomeFeature::INSURANCE,
            },
            taxed,
            pdfo_base: natural_base(taxed, rates.pdfo_rate.fraction()),
            pdfo: act_amount(act, GphActHeader::F.insurance_pdfo)?,
        }))
    }
}

/// The part of the premiums of a saved act above the limit.
pub(super) fn taxed_of(act: &Document) -> Result<Amount> {
    let f = GphActHeader::F;
    Ok(act_amount(act, f.insurance_premium)? - act_amount(act, f.insurance_exempt)?)
}

/// The premium is taxed: how much and why.
pub(super) fn notice(ctx: &dyn BoundedReads, act: &Document) -> Result<Option<Notice>> {
    let taxed = taxed_of(act)?;
    if !taxed.is_positive() {
        return Ok(None);
    }
    let Some(performer) = act.header.read(GphActHeader::F.employee)? else {
        return Ok(None);
    };
    let performer = Employee::load(ctx, &performer.id())?;

    let (code, text) = if performer.employment == EmploymentType::Gig {
        (
            PayrollDocNotice::InsuranceAboveLimit,
            premium::above_limit_text(taxed),
        )
    } else {
        (
            PayrollDocNotice::InsuranceOfContractor,
            premium::of_contractor_text(taxed),
        )
    };
    Ok(Some(Notice::on(
        code,
        GphActHeader::F.insurance_premium.error(text),
    )))
}
