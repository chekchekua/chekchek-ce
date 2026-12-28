//! The ESV of one person by months of action ([`Contributions::of_person`]): which months, the base
//! of each record, and the person's other records that keep what other documents charged for them.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::prelude::*;

use super::records::{Person, Record, TaxMonth};
use super::{IncomeSums, esv_minimum_refusal};
use crate::hr::{PersonInfo, Timeline};
use crate::payroll::calc::esv::{
    EsvFixed, EsvLine, EsvPart, diia_esv_person_month, esv_person_month, esv_prev,
};
use crate::payroll::domain::rules::taxes::reasons;
use crate::payroll::explain::taxes as rule;
use crate::payroll::model::catalogs::accrual_kind::Method;
use crate::payroll::model::norms::ESV_MIN_EACH_MONTH_FORCED_ABSENCE;
use crate::payroll::model::rates::Rates;
use crate::payroll::queries::diia;

/// The ESV of the persons of a document.
pub(super) struct Contributions<'a> {
    month: &'a TaxMonth<'a>,
    /// The rates of the months of action, read once for all the persons.
    rates: BTreeMap<Period, Rates>,
}

impl<'a> Contributions<'a> {
    pub fn new(month: &'a TaxMonth<'a>) -> Self {
        Contributions {
            month,
            rates: BTreeMap::new(),
        }
    }

    /// The ESV lines of a person, the months of action ascending.
    pub fn of_person(&mut self, person: &Person<'_>, info: &PersonInfo) -> Result<Vec<EsvLine>> {
        let mut out = Vec::new();
        for action in self.months(person) {
            out.extend(self.of_month(person, info, action)?);
        }
        Ok(out)
    }

    fn months(&self, person: &Person<'_>) -> BTreeSet<Period> {
        let mut out = BTreeSet::new();
        for record in &person.records {
            out.extend(record.own.esv.keys());
            out.extend(record.other.esv.keys());
            if record.base_only {
                out.insert(self.month.p);
            }
        }
        out
    }

    fn of_month(
        &mut self,
        person: &Person<'_>,
        info: &PersonInfo,
        action: Period,
    ) -> Result<Vec<EsvLine>> {
        let month = self.month;
        let rates = match self.rates.entry(action) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(slot) => {
                slot.insert(Rates::of_month(month.env.ctx, &month.env.org, action)?)
            }
        };
        let mut parts = Vec::new();
        for record in &person.records {
            parts.extend(esv_part(month, record, info, action)?);
        }
        if parts.is_empty() {
            return Ok(Vec::new());
        }
        // For грошове забезпечення військовослужбовців, поліцейських, осіб рядового і начальницького
        // складу, the maximum base of the person's month is that of the military pay (ст. 39 Закону
        // № 4059-IX у ред. Закону № 4561-IX — з 01.08.2025; ст. 32 Закону № 4695-IX — 2026 рік).
        let military_pay = person.records.iter().any(|r| {
            r.own.military_esv.contains(&action) || r.other.military_esv.contains(&action)
        });
        let military_rates;
        let rates = if military_pay {
            military_rates = rates.clone().with_military_pay(month.env.ctx, action)?;
            &military_rates
        } else {
            &*rates
        };

        let others = OtherRecords::read(month, person, &parts, action)?;
        // Дія Сіті: the minimum contribution of a specialist (ч. 14¹ ст. 8 Закону № 2464-VI)
        let minimum = if rates.diia_pdfo_rate.is_some() {
            diia_esv_person_month(
                &parts,
                action,
                rates,
                &others.same_pool,
                others.other_pool_base,
                month.ex,
            )
        } else {
            None
        };
        Ok(match minimum {
            Some(lines) => lines,
            None => esv_person_month(
                &parts,
                action,
                rates,
                others.same_pool.sums.eff + others.other_pool_base,
                others.same_pool.sums.base,
                month.ex,
                rule::ESV,
            ),
        })
    }
}

/// The base of a record in a month of action; `None` if nothing was accrued for the month in any
/// document.
fn esv_part<'r>(
    month: &TaxMonth<'_>,
    record: &'r Record,
    info: &PersonInfo,
    action: Period,
) -> Result<Option<EsvPart<'r>>> {
    let env = month.env;
    let emp = &record.emp;
    let base_own = sum_of(&record.own.esv, action);
    let base_interim = sum_of(&record.other.esv, action);
    let base = base_own + base_interim;
    let tl = Timeline::load(env.ctx, &env.org, emp)?;
    let prev = esv_prev(
        env,
        emp.reference(),
        action,
        month.bound,
        Some(month.doc),
        &month.interim_ids,
    )?;
    if base.is_zero() && prev.base.is_zero() && prev.eff.is_zero() {
        return Ok(None);
    }

    let min_refusal = minimum_refusal(month, record, info, &tl, action)?;
    Ok(Some(EsvPart {
        emp,
        base,
        base_own,
        own_rows: own_rows(&record.own, action),
        base_interim,
        row: None,
        prev,
        min_applies: min_refusal.is_none(),
        min_refusal,
        disabled: info.disabled_on(emp, action.last_day()),
        pref_base: if diia::is_specialist(emp) {
            sum_of(&record.own.diia_esv, action) + sum_of(&record.other.diia_esv, action)
        } else {
            Amount::ZERO
        },
    }))
}

fn sum_of(sums: &BTreeMap<Period, Amount>, action: Period) -> Amount {
    // saturate: the sums have no entry for a month without accruals of the employee
    sums.get(&action).copied().unwrap_or(Amount::ZERO)
}

fn own_rows(own: &IncomeSums, action: Period) -> usize {
    // saturate: the same for the number of the rows
    own.esv_rows.get(&action).copied().unwrap_or(0)
}

/// Why the minimum base does not apply to a record in a month of action; `None` if it applies.
fn minimum_refusal(
    month: &TaxMonth<'_>,
    record: &Record,
    info: &PersonInfo,
    tl: &Timeline,
    action: Period,
) -> Result<Option<&'static str>> {
    if action > month.p {
        return Ok(Some(reasons::ESV_MIN_LATER_MONTH));
    }
    let refusal = esv_minimum_refusal(month.env, &record.emp, info, tl, action)?;
    // «сума єдиного внеску, нарахована за кожний місяць вимушеного прогулу … не може бути меншою за
    // розмір мінімального страхового внеску» (абз. 2 ч. 2 ст. 7 Закону № 2464-VI у ред. Закону
    // № 4697-IX; the version of the norm is the one in force on the accrual date): a month of forced
    // absence gets the minimum even though it is not a full month in employment. The other refusals
    // (not the main place, a disability, the non-fixed hours) still apply (unverified).
    if refusal == Some(reasons::ESV_MIN_INCOMPLETE_MONTH)
        && action < month.p
        && forced_absence_minimum(month, &record.emp.id, action)?
    {
        return Ok(None);
    }
    Ok(refusal)
}

/// Whether the document accrues the employee's forced absence average for month `action`, and the
/// rule of a minimum contribution for each month of the absence is in force in the accrual month
/// (`payroll.esv_min_each_month_forced_absence`).
fn forced_absence_minimum(month: &TaxMonth<'_>, emp: &Id, action: Period) -> Result<bool> {
    let env = month.env;
    let accrued = month.rows.iter().any(|r| {
        r.employee == *emp
            && r.action == action
            && r.amount.is_positive()
            && env
                .kinds
                .get(&r.kind)
                .is_some_and(|k| k.method == Method::ForcedAbsence)
    });
    Ok(accrued && ESV_MIN_EACH_MONTH_FORCED_ABSENCE.in_force(env.ctx, month.p.last_day())?)
}

/// The person's records outside the document: they keep what other documents charged for them.
struct OtherRecords<'e> {
    /// The records of the same pool of the minimum contribution.
    same_pool: EsvFixed<'e>,
    /// The effective base of the records of the other pool (the gig fee): only their base counts
    /// (the payroll has no contractors).
    other_pool_base: Amount,
}

impl<'e> OtherRecords<'e> {
    fn read(
        month: &TaxMonth<'e>,
        person: &Person<'_>,
        parts: &[EsvPart<'_>],
        action: Period,
    ) -> Result<Self> {
        let env = month.env;
        let pool = parts.first().map(|part| diia::esv_pool(part.emp));
        let mut out = OtherRecords {
            same_pool: EsvFixed::default(),
            other_pool_base: Amount::ZERO,
        };
        for other in env.persons.get(&person.key).into_iter().flatten() {
            if person.records.iter().any(|r| r.emp.id == other.id) {
                continue;
            }
            let mut prev = esv_prev(
                env,
                other.reference(),
                action,
                month.bound,
                Some(month.doc),
                &month.interim_ids,
            )?;
            if !diia::is_specialist(other) {
                prev.pref_base = Amount::ZERO;
            }
            if Some(diia::esv_pool(other)) == pool {
                out.same_pool.add(other, &prev);
            } else {
                out.other_pool_base += prev.eff;
            }
        }
        Ok(out)
    }
}
