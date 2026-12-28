//! The step `fop.lease_depreciation` «ФОП на загальній системі: амортизація у витратах»: the expense
//! of the month in the book of income and expenses (`fop.expense`), when the entrepreneur chose in
//! the policy to depreciate an object of a finance lease before the ownership passes
//! ([`FinanceLeaseDepreciationStart`]) or the own fixed assets ([`own_depreciation`]), and the
//! payments for fixed assets, which are no expense ([`asset_payments`]), nor are some of the taxes
//! ([`tax_payments`]). It makes no entries: the depreciation of the accounts is the step of the
//! fixed assets module. It runs before the ЄСВ за себе and the ПДФО, whose base it
//! reduces (п. 177.2 ПКУ).
//!
//! The right to depreciate a leased object is conditional, so every month with its amount carries
//! the warning.

use module_sdk_ledger::ProfileFlag;
use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::core_catalogs::{OrgKind, Vehicle, VehicleData, VehicleType};
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::Months;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{AssetUsage, EntrepreneurGroup, LeasedAssets};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, RegisterRecord};

use super::{GENERAL_SYSTEM, asset_payments, former_expenses, own_depreciation, tax_payments};
use crate::domain::lease_depreciation::month_amount;
use crate::model::policy::{FinanceLeaseDepreciationStart, FopPolicy};
use crate::model::rates;
use crate::model::status::{Timeline, org_kind};
use crate::queries::general::general_status_in;
use crate::registers::EXPENSE;
use crate::registers::fop_expense::{ExpenseKind, ExpenseRecord, OfClosedMonths};
use crate::rules::notices::FopNotice;

pub struct LeaseDepreciationStep;

/// Code (and `source`) of the step.
pub const STEP: &str = "fop.lease_depreciation";

impl ClosingStep for LeaseDepreciationStep {
    // 2: besides the leased objects, the depreciation of the own fixed assets by the choice of the
    // entrepreneur and the correction of the payments for assets and unsold goods that are no
    // expense (пп. 177.4.5, 177.4.6 ПКУ; Порядок № 261, графа 6)
    fn version(&self) -> u32 {
        2
    }
    fn code(&self) -> &str {
        STEP
    }
    fn label(&self) -> &str {
        "ФОП на загальній системі: амортизація у витратах"
    }
    fn applies(&self) -> Option<Visibility> {
        Some(crate::model::visibility::for_fop())
    }
    /// A month of the single tax has nothing of the general system to show.
    fn concerns(&self) -> Option<(Visibility, &'static str)> {
        Some((Visibility::flag(ProfileFlag::GeneralSystem), GENERAL_SYSTEM))
    }
    fn after(&self) -> &[&str] {
        &["fop.staff_check"]
    }
    fn before(&self) -> &[&str] {
        &["fop.esv_self", "fop.general_pdfo"]
    }
    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }
    fn registers(&self) -> &[&str] {
        const { &[EXPENSE] }
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let ctx = cx.read();
        let policy = FopPolicy::of(&ctx, org, period.last_day())?;
        let of_leases = policy.finance_lease_depreciation_start
            == FinanceLeaseDepreciationStart::FromCommissioning;
        let t = Timeline::load(&ctx, org)?;
        if !general_status_in(&t, period) || org_kind(&ctx, org)? == OrgKind::Legal {
            return Ok(StepOutcome::skipped());
        }
        let leased = match ctx.port::<dyn LeasedAssets>() {
            Some(leases) => leases.under_finance_lease(&ctx, org, period.last_day())?,
            None => Vec::new(),
        };
        // пп. 177.4.6 ПКУ: a passenger car is not depreciated
        let cars = passenger_cars(&ctx, org)?;
        let mut excluded: Vec<Ref<FixedAsset>> = cars.iter().filter_map(|c| c.asset).collect();
        let mut out = StepOutcome::default();
        if of_leases {
            add_leased(&ctx, org, &t, period, (&leased, &excluded), &mut out)?;
        }
        let month = asset_payments::Month::of(&ctx, org, &t, period)?;
        asset_payments::add(&ctx, org, &month, &mut out)?;
        former_expenses::add(&ctx, org, &month, &mut out)?;
        tax_payments::add(&ctx, org, &t, period, &mut out)?;
        excluded.extend(leased);
        own_depreciation::add(&ctx, org, (&month, &policy), &excluded, &mut out)?;
        out.diagnostics
            .extend(passenger_car_fuel(&ctx, org, period, &cars)?);
        if out.movements.is_empty() && out.diagnostics.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        Ok(out)
    }
}

/// Adds the depreciation of the month for the leased objects but the passenger cars, with the
/// warning.
fn add_leased(
    ctx: &ReadCtx<'_>,
    org: &Id,
    t: &Timeline,
    period: Period,
    (leased, cars): (&[Ref<FixedAsset>], &[Ref<FixedAsset>]),
    out: &mut StepOutcome,
) -> Result<()> {
    let Some(assets) = ctx.port::<dyn AssetUsage>() else {
        return Ok(());
    };
    let mut named = Vec::new();
    let mut total = Amount::ZERO;
    for asset in leased.iter().filter(|a| !cars.contains(a)) {
        // In use when the month starts: the month of the disposal is the last one.
        let at = MomentBound::start_of_day(period.first_day());
        let Some(object) = assets.entrepreneur_asset(ctx, org, *asset, at)? else {
            continue;
        };
        let start = Period::of(object.commissioned_on);
        // A leased object put into use on the single tax is left out: the rule of the transition is
        // settled for the own assets only (`own_depreciation`).
        if !general_status_in(t, start) {
            continue;
        }
        let Some(minimum) = minimum_term(ctx, object.group, period)? else {
            continue;
        };
        let amount = month_amount(object.cost, object.life.max_of(minimum), start, period);
        if !amount.is_positive() {
            continue;
        }
        out.movements.movement(expense(*asset, amount));
        total += amount;
        named.push(format!(
            "«{}» — {} грн",
            ctx.catalog_item_of(FixedAsset::CODE, &asset.id())?.name,
            format::amount(amount)
        ));
    }
    if named.is_empty() {
        return Ok(());
    }
    out.diagnostics.push(
        Notice::new(
            FopNotice::LeaseDepreciationUnconfirmed,
            format!(
                "{}: у витрати ФОП включено амортизацію об'єкта фінансового лізингу {} грн ({}). Право амортизувати об'єкт фінансового лізингу до переходу права власності Податковий кодекс прямо не встановлює; радимо отримати індивідуальну податкову консультацію (ст. 52 ПКУ)",
                period.label_ua(),
                format::amount(total),
                named.join(", ")
            ),
        )
        .into(),
    );
    Ok(())
}

/// The record made in `period` about the days of the month of `day`: of the months before it
/// ([`OfClosedMonths`]), or of its own days, when the former rule ended inside the month (the date
/// that forbids changes).
pub(super) fn correcting(record: RegMovement, day: Date, period: Period) -> RegMovement {
    if day >= period.first_day() {
        return record;
    }
    record.with(&OfClosedMonths {
        corrected_in: period.first_day(),
    })
}

/// The depreciation of an object as an expense of the book.
pub(super) fn expense(asset: Ref<FixedAsset>, amount: Amount) -> RegMovement {
    ExpenseRecord {
        kind: ExpenseKind::Depreciation,
        counterparty: None,
        employee: None,
        tax: None,
        amount,
        gross: Amount::ZERO,
        vat: Amount::ZERO,
        asset: Some(asset),
    }
    .receipt()
}

/// The minimum of the term for a group (пп. 177.4.9 ПКУ); `None`: before the table was in force.
pub(super) fn minimum_term(
    ctx: &ReadCtx<'_>,
    group: EntrepreneurGroup,
    period: Period,
) -> Result<Option<Months>> {
    let norm = match group {
        EntrepreneurGroup::LandImprovement => rates::FOP_MIN_TERM_LAND_IMPROVEMENT,
        EntrepreneurGroup::Building => rates::FOP_MIN_TERM_BUILDING,
        EntrepreneurGroup::Equipment => rates::FOP_MIN_TERM_EQUIPMENT,
        EntrepreneurGroup::Intangible => rates::FOP_MIN_TERM_INTANGIBLE,
    };
    Ok(norm.on(ctx, period.first_day())?.map(Months::of_years))
}

/// A passenger car by its card.
struct Car {
    name: String,
    asset: Option<Ref<FixedAsset>>,
}

fn passenger_cars(ctx: &ReadCtx<'_>, org: &Id) -> Result<Vec<Car>> {
    let mut out = Vec::new();
    for item in ctx.catalog_items(Vehicle::CODE, Some(org))? {
        if item.deletion_mark || item.is_group {
            continue;
        }
        let card = item.data_draft::<VehicleData>().strict()?;
        if card.vehicle_type == Some(VehicleType::Car) {
            out.push(Car {
                name: item.name,
                asset: card.asset,
            });
        }
    }
    Ok(out)
}

/// The fuel written off in a month of an entrepreneur with a passenger car: whether the fuel of the
/// car is its upkeep, which is no expense (пп. 177.4.5 ПКУ), or a material expense (пп. 177.4.1) the
/// Code does not say. The expenses stay as they are.
fn passenger_car_fuel(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    cars: &[Car],
) -> Result<Option<Diagnostic>> {
    if cars.is_empty() {
        return Ok(None);
    }
    let q = AccountQuery::new(acc::FUEL.code());
    let written_off: Amount = ctx
        .account_turnovers(org, &q, period.first_day(), period.last_day())?
        .iter()
        .map(|t| t.cr)
        .sum();
    if !written_off.is_positive() {
        return Ok(None);
    }
    let names: Vec<String> = cars.iter().map(|c| format!("«{}»", c.name)).collect();
    Ok(Some(
        Notice::new(
            FopNotice::PassengerCarFuel,
            format!(
                "{}: списано пального на {} грн, а серед транспортних засобів є легковий автомобіль ({}). Оплату пального програма включає до витрат; чи є витратою пальне легкового автомобіля, Податковий кодекс прямо не каже",
                period.label_ua(),
                format::amount(written_off),
                names.join(", ")
            ),
        )
        .into(),
    ))
}
