//! The Дія Сіті regime in the annexes: the minimum contribution of a specialist in Д1 ([`split`]),
//! and the surcharges of a month that does not comply with the requirements, which the step
//! `payroll.diia_city_check` charged ([`Surcharges`]).

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::prelude::*;

use super::d1::{Draft, Split};
use super::staff::{ReportMonth, Staff};
use super::sums::EsvAcc;
use super::{DfRow, allocate};
use crate::payroll::domain::diia_decisions;
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::model::rates::Rates;
use crate::payroll::queries::diia::compliance::{
    PersonSurcharge, month_surcharges, outdated, outdated_error,
};

/// Splits Д1 for a Дія Сіті record whose ESV is the minimum contribution. The other ESV-able income
/// (sick pay, a separate row by its category, Порядок № 4, Д1 графа 16) keeps its own base and ESV
/// at the line's rate; the preferential rows get the rest of the effective base (the minimum wage)
/// and of the ESV (the minimum contribution). The row with the largest preferential income takes
/// the minimum-base addition.
pub(super) fn split(acc: &EsvAcc, accrued: &[Amount], prefs: &[Amount]) -> Split {
    let mut left = (acc.delta - acc.min_add).max_of(Amount::ZERO);
    let ordinary_within: Vec<Amount> = accrued
        .iter()
        .zip(prefs)
        .map(|(accrued, pref)| {
            let within = (*accrued - *pref).max_of(Amount::ZERO).min_of(left);
            left -= within;
            within
        })
        .collect();
    let ordinary_esv: Vec<Amount> = ordinary_within
        .iter()
        .map(|base| base.percent(acc.rate, Rounding::Kopeck))
        .collect();

    let main = (0..prefs.len())
        .max_by_key(|i| (prefs[*i], std::cmp::Reverse(*i)))
        // saturate: a month of action has at least one row, so there is always the largest
        .unwrap_or(0);
    let pref_within = allocate(left, prefs);
    let mut bases = pref_within.clone();
    bases[main] += acc.min_add;
    let pref_esv = allocate(
        acc.esv - ordinary_esv.iter().copied().sum::<Amount>(),
        &bases,
    );
    Split {
        within: sum_by_row(&ordinary_within, &pref_within),
        esv: sum_by_row(&ordinary_esv, &pref_esv),
        main,
    }
}

fn sum_by_row(a: &[Amount], b: &[Amount]) -> Vec<Amount> {
    a.iter().zip(b).map(|(a, b)| *a + *b).collect()
}

/// The surcharges of the month by person ([`crate::hr::Employee::person_key`]); empty for a month
/// that complies.
pub(super) struct Surcharges(BTreeMap<String, PersonSurcharge>);

impl Surcharges {
    /// Reads the surcharges the closing charged. Those of a month that «потребує перезакриття» by a
    /// change of its data are not used: the report is refused with the same reason that «Закриття»
    /// shows.
    pub fn read(month: ReportMonth<'_, '_>) -> Result<Self> {
        let ReportMonth { ctx, org, p, .. } = month;
        if let Some(why) = outdated(ctx, org, p)? {
            return Err(outdated_error(p, &why));
        }
        Ok(Surcharges(month_surcharges(ctx, org, p)?))
    }

    /// Applies the ESV surcharges to the rows of Д1. In a month that does not comply with the
    /// requirements, the step `payroll.diia_city_check` charged the ordinary ESV (ч. 14¹ абз. 1,
    /// ч. 5 ст. 8 Закону № 2464-VI; Порядок № 4, дод. 1: база коду 83 / 82 is «сума винагороди … у
    /// разі невідповідності»). So the minimum-contribution rows get the actual base within the
    /// maximum and the ESV surcharge.
    pub fn apply_to_d1(
        &self,
        month: ReportMonth<'_, '_>,
        rows: &mut [Draft],
        staff: &Staff<'_, '_>,
    ) -> Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let max_base = Rates::on(month.ctx, month.p.first_day())?.max_base;
        let persons = rows
            .iter()
            .map(|d| Ok(staff.get(&d.row.employee)?.emp.person_key()))
            .collect::<Result<Vec<String>>>()?;
        for (person, surcharge) in &self.0 {
            // A storno changes the rows too: the minimum contribution above the ordinary ESV of
            // ч. 5 ст. 8.
            if surcharge.esv.is_zero() {
                continue;
            }
            let mut of_month: Vec<&mut Draft> = rows
                .iter_mut()
                .zip(&persons)
                .filter(|(d, key)| d.row.action == Some(month.p) && *key == person)
                .map(|(d, _)| d)
                .collect();
            if of_month.iter().any(|d| d.row.diia) {
                charge_person(&mut of_month, surcharge, max_base)?;
            }
        }
        Ok(())
    }

    /// Applies the PDFO surcharges to 4ДФ (пп. 170.14¹.5 ПКУ): into the person's rows of the income
    /// they are charged on, by the preferential income of the codes `df_pref`
    /// ([`diia_decisions::SURCHARGE_IN_PAID_COLUMN`]).
    pub fn apply_to_df(
        &self,
        rows: &mut [DfRow],
        df_pref: &BTreeMap<(Id, IncomeFeature), Amount>,
        staff: &mut Staff<'_, '_>,
    ) -> Result<()> {
        let mut preferential: BTreeMap<(String, IncomeFeature), Amount> = BTreeMap::new();
        for ((employee, code), amount) in df_pref {
            let person = staff.load(employee)?.emp.person_key();
            *preferential.entry((person, *code)).or_insert(Amount::ZERO) += *amount;
        }
        for (person, surcharge) in &self.0 {
            if !surcharge.pdfo.is_positive() {
                continue;
            }
            let mut targets: Vec<(&mut DfRow, Amount)> = Vec::new();
            for row in rows.iter_mut() {
                if staff.get(&row.employee)?.emp.person_key() != *person {
                    continue;
                }
                if let Some(pref) = preferential.get(&(person.clone(), row.income_code)) {
                    targets.push((row, *pref));
                }
            }
            let weights: Vec<Amount> = targets.iter().map(|(_, pref)| *pref).collect();
            for ((row, _), part) in targets.iter_mut().zip(allocate(surcharge.pdfo, &weights)) {
                row.pdfo_accrued += part;
                if diia_decisions::SURCHARGE_IN_PAID_COLUMN {
                    row.pdfo_paid += part;
                }
            }
        }
        Ok(())
    }
}

/// Charges a person's ESV surcharge on the minimum-contribution rows of the month: `rows` are the
/// person's rows of the month, sick pay included.
fn charge_person(
    rows: &mut [&mut Draft],
    surcharge: &PersonSurcharge,
    max_base: Amount,
) -> Result<()> {
    let accrued: Amount = rows.iter().map(|d| d.row.accrued).sum();
    let others: Amount = rows
        .iter()
        .filter(|d| !d.row.diia)
        .map(|d| d.row.within_max)
        .sum();
    let mut minimum: Vec<&mut Draft> = rows
        .iter_mut()
        .map(|d| &mut **d)
        .filter(|d| d.row.diia)
        .collect();

    let base = (accrued.min_of(max_base) - others).max_of(Amount::ZERO);
    let weights: Vec<Amount> = minimum.iter().map(|d| d.row.accrued).collect();
    let within = allocate(base, &weights);
    // The addition up to the minimum wage of абз. 2 ч. 5 ст. 8 (the main place of work, a full
    // month) is how far the closing's ordinary base exceeds the actual one; the employee's other
    // rows (sick pay) keep their own base. The step writes the base with every ESV surcharge
    // (`month_surcharges`), so a surcharge without it is a defect (no records of an earlier format
    // remain).
    let Some(ordinary_base) = surcharge.esv_base else {
        return Err(Error::internal(
            "донарахування ЄСВ Дія Сіті без звичайної бази ЄСВ",
        ));
    };
    let min_add =
        (ordinary_base - others - within.iter().copied().sum::<Amount>()).max_of(Amount::ZERO);

    // Each row is charged at its own rate (`Rates::esv_percent_for`: 8,41 % for the wages of a person
    // with a disability, 22 % for the gig fee), and the rounding difference from the charged total
    // goes to the largest row, which also takes the addition.
    let charged = minimum.iter().map(|d| d.row.esv).sum::<Amount>() + surcharge.esv;
    let largest = (0..within.len()).max_by_key(|i| within[*i]);
    for (i, draft) in minimum.iter_mut().enumerate() {
        let row = &mut draft.row;
        row.within_max = within[i];
        row.min_add = if Some(i) == largest {
            min_add
        } else {
            Amount::ZERO
        };
        row.esv = (row.within_max + row.min_add).percent(row.rate, Rounding::Kopeck);
    }
    let rounding = charged - minimum.iter().map(|d| d.row.esv).sum::<Amount>();
    if let Some(largest) = largest {
        minimum[largest].row.esv += rounding;
    }
    Ok(())
}
