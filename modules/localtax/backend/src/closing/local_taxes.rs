//! Closing step `localtax.local_taxes` «Нарахування місцевих податків» (order 22, every month):
//! accrues the land payment, the property tax and the transport tax of the month for every object,
//! Dt the expense account of the object (92 by default; 23, 91, 93, 94x as the card sets) Ct 641
//! «Розрахунки за податками» with the subconto of the tax (Інструкція до Плану рахунків, наказ МФУ
//! № 291; П(С)БО 16 «Витрати» — податки в складі витрат). The step runs before the cost calculation
//! (32–40), so the taxes on 23 and 91 are distributed with the other costs of the month.

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{Gate, RuleScope};

use module_sdk_ledger::typed::{Ref, RegisterRecord};

use crate::domain::{land, transport};
use crate::model::accounts::POSTS_TO;
use crate::model::catalogs::{LAND_PLOT, TerritorialCommunity, VEHICLE};
use crate::model::expense::Expense;
use crate::model::norms;
use crate::model::objects;
use crate::model::taxes::{LocalTax, TaxExpense};
use crate::queries;
use crate::queries::communities::Communities;
use crate::registers::localtax_settlements::{self as settlements, LocalTaxSettlement};
use crate::rules::notices::LocaltaxNotice;

pub const STEP_CODE: &str = "localtax.local_taxes";
pub const STEP_ORDER: u32 = 22;

pub struct LocalTaxStep;

/// One accrual of the month.
#[derive(Debug, Clone)]
pub struct Accrual {
    pub tax: LocalTax,
    pub community: Ref<TerritorialCommunity>,
    /// The card of the object (a land plot, an object of real estate, a vehicle).
    pub object: Id,
    pub object_name: String,
    pub expense: Expense,
    pub expense_item: TaxExpense,
    pub amount: Amount,
}

/// The accruals and the diagnostics of a month.
#[derive(Default)]
pub struct Month {
    pub accruals: Vec<Accrual>,
    pub diagnostics: Vec<Diagnostic>,
    /// The objects of the month without a rate of the council (the texts of the rule
    /// `localtax.rate_present`, which the step requests from the registry): the preview and the
    /// fingerprint of the month read them.
    pub rate_missing: Vec<String>,
}

/// What the step accrues for `period` (also the preview of `localtax.calculate {month}`).
pub fn month(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<Month> {
    let mut out = Month::default();
    let mut communities = Communities::default();
    land_month(ctx, org, period, &mut communities, &mut out)?;
    property_month(ctx, org, period, &mut communities, &mut out)?;
    transport_month(ctx, org, period, &mut out)?;
    out.accruals.retain(|a| !a.amount.is_zero());
    Ok(out)
}

/// The amount of `period` among the twelve months of its year.
fn of_month(months: &[Amount; 12], period: Period) -> Amount {
    months[usize::from(period.month_of().index0())]
}

/// The land payment of every plot held in the month.
fn land_month(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    communities: &mut Communities,
    out: &mut Month,
) -> Result<()> {
    let year = period.year_of();
    let single = queries::land::single_tax_months(ctx, org, year)?;
    for plot in objects::plots(ctx, org)? {
        if plot.exempt()
            || single.frees(&plot, period.month_of())
            || land::held_share(&plot, period).is_zero()
        {
            continue;
        }
        let community = communities.get(ctx, plot.community)?.clone();
        match queries::land::plot_year(ctx, &single, &plot, &community, year)? {
            // A month without the rate of the council is reported by the rule
            // `localtax.rate_present` of the registry (the step calls it; the preview shows the
            // same text).
            Err(p @ land::Problem::RateMissing { .. }) => {
                out.rate_missing.push(p.message(&plot));
            }
            Err(p) => {
                out.diagnostics.push(
                    Notice::new(LocaltaxNotice::NgoMissing, p.message(&plot))
                        .cause(format!("Ділянка «{}»", plot.name))
                        .link(Link::Catalog {
                            catalog_type: LAND_PLOT.into(),
                            id: plot.id.id(),
                        })
                        .into(),
                );
            }
            Ok(None) => {}
            Ok(Some(y)) => out.accruals.push(Accrual {
                tax: y.kind.tax(),
                community: plot.community,
                object: plot.id.id(),
                object_name: plot.name.clone(),
                expense: plot.expense.clone(),
                expense_item: y.kind.expense(),
                amount: of_month(&y.months, period),
            }),
        }
    }
    Ok(())
}

/// The property tax of every object. Before 2015 the program does not compute it: there is no
/// accrual, and the month says why once.
fn property_month(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    communities: &mut Communities,
    out: &mut Month,
) -> Result<()> {
    let year = period.year_of();
    let in_force = norms::property_in_force(ctx, year)?;
    let mut not_computed_told = false;
    for estate in objects::estates(ctx, org)? {
        if estate.exempt {
            continue;
        }
        let owned = Period::of(estate.owned_from) <= period
            && estate.owned_to.is_none_or(|t| period < Period::of(t));
        if !in_force {
            if owned && !not_computed_told {
                not_computed_told = true;
                out.diagnostics.push(
                    Notice::new(
                        LocaltaxNotice::PropertyNotComputed,
                        norms::PROPERTY_BEFORE_2015,
                    )
                    .cause(format!("Об'єкт нерухомості «{}»", estate.name))
                    .into(),
                );
            }
            continue;
        }

        let community = communities.get(ctx, estate.community)?.clone();
        match queries::property::estate_year(ctx, &estate, &community, year)? {
            // A month without the rate of the council: the rule `localtax.rate_present` (only an
            // object owned in the month stops the closing).
            Err(p) => {
                if owned {
                    out.rate_missing.push(p.message());
                }
            }
            Ok(None) => {}
            Ok(Some(y)) => out.accruals.push(Accrual {
                tax: estate.tax(),
                community: estate.community,
                object: estate.id.id(),
                object_name: estate.name.clone(),
                expense: estate.expense.clone(),
                expense_item: TaxExpense::PropertyTax,
                amount: of_month(&y.months, period),
            }),
        }
    }
    Ok(())
}

/// The transport tax of every car. пп. 267.2.1 ПКУ: in 2015 the taxable object is determined by the
/// engine capacity, and the list of Мінекономіки applies from 2016; before 01.01.2015 there was no
/// transport tax, so nothing is accrued.
fn transport_month(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    out: &mut Month,
) -> Result<()> {
    let year = period.year_of();
    let (Some(car_age), Some(object)) = (
        norms::TRANSPORT_CAR_AGE_YEARS.on(ctx, year.first_day())?,
        queries::transport::object_of(ctx, year)?,
    ) else {
        return Ok(());
    };
    let by_list = match object {
        transport::Object::MarketValueList => true,
        transport::Object::EngineOver { .. } => false,
    };
    for car in objects::cars(ctx, org)? {
        if by_list && car.listed_in(year.get()) != Some(true) {
            let unmarked = car.listed_in(year.get()).is_none();
            let months = transport::car_months(&car, year, car_age);
            if unmarked && months[usize::from(period.month_of().index0())] {
                out.diagnostics.push(not_on_the_list(&car, year));
            }
            continue;
        }
        if let Some(y) = queries::transport::car_year(ctx, &car, year)? {
            out.accruals.push(Accrual {
                tax: LocalTax::Transport,
                community: car.community,
                object: car.id.id(),
                object_name: car.name.clone(),
                expense: car.expense.clone(),
                expense_item: TaxExpense::TransportTax,
                amount: of_month(&y.months, period),
            });
        }
    }
    Ok(())
}

/// A young car the accountant has not checked against the list of Мінекономіки: no tax is accrued.
fn not_on_the_list(car: &objects::Car, year: module_sdk_ledger::kernel::Year) -> Diagnostic {
    Notice::new(
        LocaltaxNotice::LuxuryUnknown,
        format!(
            "Автомобіль «{}» (VIN {}) молодший за п'ять років, але не позначений у переліку Мінекономіки на {year} рік: транспортний податок не нараховано",
            car.name, car.vin
        ),
    )
    .cause("Об'єкт транспортного податку — легковий автомобіль з переліку Мінекономіки на рік (пп. 267.2.1 ПКУ)")
    .link(Link::Catalog {
        catalog_type: VEHICLE.into(),
        id: car.id.id(),
    })
    .into()
}

impl ClosingStep for LocalTaxStep {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        STEP_CODE
    }

    fn label(&self) -> &str {
        "Нарахування місцевих податків"
    }

    fn order(&self) -> u32 {
        STEP_ORDER
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn posts_to(&self) -> &[&str] {
        // Dt the expense account of the object Ct 641
        POSTS_TO
    }

    /// The accrued taxes by community (`localtax.settlements`).
    fn registers(&self) -> &[&str] {
        &[settlements::REGISTER]
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let month = month(&read, org, period)?;
        let chart = read.chart()?;
        let mut set = MovementSet::new();
        for a in &month.accruals {
            let tax = a.tax.item(&read)?;
            set.entry(a.expense.entry(
                &read,
                &chart,
                a.expense_item,
                &tax,
                a.amount,
                format!(
                    "{}: {} за {}",
                    a.tax.label(),
                    a.object_name,
                    period.label_ua()
                ),
            )?);
            set.movement(
                LocalTaxSettlement {
                    tax: Ref::new(tax.id),
                    community: a.community,
                    amount: a.amount,
                }
                .receipt(),
            );
        }
        let mut diagnostics = month.diagnostics;
        // The rules of the registry `localtax.object_held` and `localtax.rate_present` (one check)
        // report the objects whose fixed asset was disposed of while the right has no end date, and
        // the months without the rate of the council.
        diagnostics.extend(cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[settlements::OBJECT_HELD, crate::rules::rate_present::CODE]),
            Gate::Close,
        )?);
        let skipped = month.accruals.is_empty() && diagnostics.is_empty();
        Ok(StepOutcome {
            movements: set,
            diagnostics,
            skipped,
        })
    }
}
