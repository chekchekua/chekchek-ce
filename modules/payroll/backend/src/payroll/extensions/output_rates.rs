//! «Розцінки за показниками» ([`OutputRatesOnEmployee`]) on the core card `employee`: what a
//! kilometre, a trip or the revenue of a shop pays the employee, by dates.
//!
//! КЗпП ст. 97 ч. 1–2: labour is paid by the piece too, and the enterprise sets the rates in the
//! collective agreement. The measures come from the posted documents of other modules
//! ([`module_sdk_ledger::ports::MeasuredWorks`]); the pay is in
//! [`crate::payroll::documents::piece_work::measured`]. A card without a row is paid as before.
//!
//! What the law leaves to the enterprise is stated in the row and not assumed: the days whose
//! revenue counts ([`RevenueDays`]), how those of a shift share it ([`RevenueSplit`]), and, by the
//! measure, whether the revenue is with the VAT.

use std::collections::BTreeSet;

use module_sdk_ledger::core_catalogs::{WarehouseData, WarehouseKind};
use module_sdk_ledger::extension::{Checks, Draft, Extension, Of, Phase, Read};
use module_sdk_ledger::kernel::{Percent, Price};
use module_sdk_ledger::kinds::{Employee, Warehouse};
use module_sdk_ledger::ports::{PaidMeasures, WorkMeasure};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocFields, DocTables, FieldEnum, FieldKey, FieldSet, Kind, NoFields, Ref,
};

use crate::hr::{Employee as EmployeeCard, table_rows};

/// The key of the table in the data of the card.
const OUTPUT_RATES: &str = "outputRates";

/// The days whose revenue the percent is taken from.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RevenueDays {
    /// A day worked in part counts whole, unless the hours share it ([`RevenueSplit::ByHours`]).
    #[value(code = "WORKED_DAYS", label = "Дні, коли працівник працював")]
    WorkedDays,
    /// Every day of the employment, the absences too: the percent of a manager of the shop.
    #[value(code = "WHOLE_MONTH", label = "Усі дні місяця")]
    WholeMonth,
}

/// How the revenue of a day is shared by those who worked in the shop.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RevenueSplit {
    #[value(code = "EACH", label = "Кожному — від усієї виручки дня")]
    Each,
    #[value(code = "EQUALLY", label = "Порівну між тими, хто працював")]
    Equally,
    #[value(code = "BY_HOURS", label = "За відпрацьованими годинами")]
    ByHours,
}

/// A row of «Розцінки за показниками»: the rate of a measure from a date.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct OutputRateRow {
    #[field(
        label = "Діє з",
        hint = "Якщо зарплату за минулі місяці вже проведено, вкажіть перше число місяця, за який її ще немає: за місяці з проведеною зарплатою програма оплати за цією розцінкою не донараховує"
    )]
    pub from: Date,
    #[field(
        label = "Показник",
        hint = "Пробіг і рейси — з подорожніх листів працівника, виручка — із Z-звітів магазину. Повернення покупців її зменшують"
    )]
    pub work_measure: WorkMeasure,
    #[field(
        label = "Склад магазину",
        hint = "Лише для виручки. Порожньо — усі магазини організації",
        choice(
            ChoiceParam::values(WarehouseData::F.kind.name(), &[WarehouseKind::Retail.code()])
                .message("Склад «{value}» — не склад магазину")
        )
    )]
    pub warehouse: Option<Ref<Warehouse>>,
    #[field(
        label = "Розцінка",
        hint = "Гривень за кілометр чи рейс. Щоб припинити оплату, додайте рядок з нулем"
    )]
    pub piece_rate: Option<Price>,
    #[field(
        label = "Відсоток виручки, %",
        ctor = decimal,
        hint = "Щоб припинити оплату, додайте рядок з нулем"
    )]
    pub revenue_percent: Option<Percent>,
    #[field(
        label = "Виручка для відсотка",
        hint = "Як у наказі чи положенні про оплату праці. Дні, коли працював, — за табелем, неповний день рахується цілим; усі дні — також вихідні, відпустка й лікарняний"
    )]
    pub revenue_days: Option<RevenueDays>,
    #[field(
        label = "Поділ виручки дня",
        hint = "Коли в магазині того дня працюють кілька працівників з відсотком. Порівну й за годинами — лише за проведеним табелем"
    )]
    pub revenue_split: Option<RevenueSplit>,
    #[field(
        label = "Підстава",
        hint = "Колективний договір, положення про оплату праці чи наказ, яким встановлено розцінку (ст. 97 КЗпП)"
    )]
    pub basis: Option<String>,
}

/// The table of the extension.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct OutputRateTables {
    #[table(label = "Розцінки за показниками", rename = "outputRates")]
    pub output_rates: Vec<OutputRateRow>,
}

/// The extension of «Працівник».
pub struct OutputRatesOnEmployee;

impl Extension for OutputRatesOnEmployee {
    type On = Of<Employee>;
    type Fields = NoFields;
    type Tables = OutputRateTables;

    /// A measure has one rate from a date, in its own unit.
    fn check(
        _r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        if phase != Phase::Commit {
            return Ok(());
        }
        let table = OutputRateTables::F.output_rates;
        let mut seen = BTreeSet::new();
        for (i, r) in (0..).zip(table_rows(&on.item.data, OUTPUT_RATES)) {
            let row = OutputRateRow::read_draft(r).strict()?;
            let mut errors = row_errors(&row);
            if let (Some(from), Some(measure)) = (row.from, row.work_measure)
                && !seen.insert((from, measure, row.warehouse.map(|w| w.id())))
            {
                errors.push((
                    OutputRateRow::F.from.key(),
                    "для цього показника розцінку з цієї дати вже вказано",
                ));
            }
            for (field, text) in errors {
                let text = format!("Розцінки за показниками, рядок {}: {text}", i + 1);
                out.error_in(table, i, field, text);
            }
        }
        Ok(())
    }
}

/// What is wrong in a row by itself: the field and the text.
fn row_errors(row: &OutputRateRowDraft) -> Vec<(FieldKey<OutputRateRow>, &'static str)> {
    let f = OutputRateRow::F;
    let mut out: Vec<(FieldKey<OutputRateRow>, &'static str)> = Vec::new();
    let Some(measure) = row.work_measure else {
        return out;
    };
    if measure.is_revenue() {
        let valid = |p: Percent| p >= Percent::ZERO && p <= Percent::HUNDRED;
        if !row.revenue_percent.is_some_and(valid) {
            out.push((
                f.revenue_percent.key(),
                "вкажіть відсоток виручки від 0 до 100",
            ));
        }
        if row.piece_rate.is_some() {
            out.push((
                f.piece_rate.key(),
                "за виручку платять відсоток: приберіть розцінку",
            ));
        }
        if row.revenue_days.is_none() {
            out.push((
                f.revenue_days.key(),
                "вкажіть, з виручки яких днів рахується відсоток: це встановлює підприємство (ст. 97 КЗпП)",
            ));
        }
        match (row.revenue_days, row.revenue_split) {
            (_, None) => out.push((
                f.revenue_split.key(),
                "вкажіть, як ділиться виручка дня, коли працюють кілька працівників: це встановлює підприємство (ст. 97 КЗпП)",
            )),
            (Some(RevenueDays::WholeMonth), Some(RevenueSplit::Equally | RevenueSplit::ByHours)) => {
                out.push((
                    f.revenue_split.key(),
                    "ділиться лише виручка днів, коли працівник працював",
                ));
            }
            (_, Some(_)) => {}
        }
        return out;
    }

    if !row.piece_rate.is_some_and(|p| !p.is_negative()) {
        out.push((
            f.piece_rate.key(),
            "вкажіть розцінку в гривнях за одиницю, не меншу за нуль",
        ));
    }
    if row.revenue_percent.is_some() {
        out.push((
            f.revenue_percent.key(),
            "відсоток — лише для виручки: приберіть його",
        ));
    }
    if row.revenue_days.is_some() {
        out.push((
            f.revenue_days.key(),
            "дні виручки — лише для виручки: приберіть їх",
        ));
    }
    if row.revenue_split.is_some() {
        out.push((
            f.revenue_split.key(),
            "поділ виручки — лише для виручки: приберіть його",
        ));
    }
    if row.warehouse.is_some() {
        out.push((
            f.warehouse.key(),
            "склад магазину — лише для виручки: приберіть його",
        ));
    }
    out
}

/// A percent of the revenue of a shop, as the enterprise set it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Commission {
    pub percent: Percent,
    pub days: RevenueDays,
    pub split: RevenueSplit,
}

/// What a unit of a measure pays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Pay {
    /// Hryvnias for a kilometre or a trip.
    PerUnit(Price),
    /// The percent of the revenue.
    OfRevenue(Commission),
}

impl Pay {
    /// A rate of zero stops the pay.
    pub(crate) fn is_zero(self) -> bool {
        match self {
            Pay::PerUnit(rate) => rate.decimal().is_zero(),
            Pay::OfRevenue(commission) => commission.percent.is_zero(),
        }
    }
}

/// The rate of a measure from a date.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OutputRate {
    pub from: Date,
    pub measure: WorkMeasure,
    /// The shop; `None` is every shop of the organization.
    pub warehouse: Option<Ref<Warehouse>>,
    pub pay: Pay,
}

/// The rates of the card of an employee, in the order of its table.
pub(crate) fn of_card(card: &CatalogItem) -> Result<Vec<OutputRate>> {
    let mut out = Vec::new();
    for r in table_rows(&card.data, OUTPUT_RATES) {
        let row = OutputRateRow::read_draft(r).strict()?;
        // The card of a row without them is not saved.
        let (Some(from), Some(measure)) = (row.from, row.work_measure) else {
            continue;
        };
        let commission = || {
            Some(Commission {
                percent: row.revenue_percent?,
                days: row.revenue_days?,
                split: row.revenue_split?,
            })
        };
        let pay = if measure.is_revenue() {
            commission().map(Pay::OfRevenue)
        } else {
            row.piece_rate.map(Pay::PerUnit)
        };
        let Some(pay) = pay else {
            continue;
        };
        out.push(OutputRate {
            from,
            measure,
            warehouse: row.warehouse,
            pay,
        });
    }
    Ok(out)
}

/// The rate of `measure` in force on `day`, with its place among `rates`: that of the shop, else
/// the one of every shop.
pub(crate) fn in_force(
    rates: &[OutputRate],
    measure: WorkMeasure,
    shop: Option<Ref<Warehouse>>,
    day: Date,
) -> Option<(usize, &OutputRate)> {
    rates
        .iter()
        .enumerate()
        .filter(|(_, r)| r.measure == measure && r.from <= day)
        .filter(|(_, r)| r.warehouse.is_none() || r.warehouse == shop)
        .max_by_key(|(_, r)| (r.warehouse.is_some(), r.from))
}

/// [`PaidMeasures`] by the rates of the cards.
struct RatesOfCards;

impl PaidMeasures for RatesOfCards {
    fn is_paid(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        employee: Ref<Employee>,
        measure: WorkMeasure,
        on: Date,
    ) -> Result<bool> {
        let card = ctx.catalog_item_of(Employee::CODE, &employee.id())?;
        if EmployeeCard::from_item(&card)?.employment.is_contractor() {
            return Ok(false);
        }
        let rates = of_card(&card)?;
        Ok(in_force(&rates, measure, None, on).is_some_and(|(_, rate)| !rate.pay.is_zero()))
    }
}

/// Provides the port of the rates.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn PaidMeasures>(RatesOfCards);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn day(d: u32) -> Date {
        Date::from_ymd_opt(2026, 11, d).unwrap()
    }

    fn revenue(from: Date, warehouse: Option<Ref<Warehouse>>, percent: Percent) -> OutputRate {
        OutputRate {
            from,
            measure: WorkMeasure::Revenue,
            warehouse,
            pay: Pay::OfRevenue(Commission {
                percent,
                days: RevenueDays::WorkedDays,
                split: RevenueSplit::Each,
            }),
        }
    }

    #[test]
    fn the_rate_of_the_shop_comes_before_that_of_every_shop() {
        let (first, second): (Ref<Warehouse>, Ref<Warehouse>) =
            (Ref::new(Id::new()), Ref::new(Id::new()));
        let rates = [
            revenue(day(1), None, Percent::new(dec!(2))),
            revenue(day(1), Some(first), Percent::new(dec!(3))),
            revenue(day(16), None, Percent::new(dec!(1))),
        ];
        let at = |shop, d| {
            in_force(&rates, WorkMeasure::Revenue, Some(shop), day(d)).map(|(row, _)| row)
        };

        assert_eq!(at(first, 20), Some(1));
        assert_eq!(at(second, 10), Some(0));
        assert_eq!(at(second, 16), Some(2));
        assert_eq!(in_force(&rates, WorkMeasure::Mileage, None, day(20)), None);
    }
}
