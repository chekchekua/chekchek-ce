//! The part of the step `fop.lease_depreciation` for the entrepreneur's own fixed assets, when the
//! entrepreneur chose to depreciate them: those put into use on the general system
//! ([`OwnAssetsDepreciation`]) and those put into use on the single tax, after the move to the
//! general system ([`DepreciationAfterSingleTax`]).
//!
//! пп. 177.4.7, 177.4.9 ПКУ give the amount of a month (the initial cost over the term of the card,
//! not shorter than the minimum) and nothing of the transition. The wear of the months on the single
//! tax is no expense; the depreciation starts in the month after the month of the transition and
//! goes on for the rest of the term (ЗІР 104.05 № 38549 names the month; an explanation, not a
//! norm).
//!
//! An object put into use on the general system: the payment for it is no expense (пп. 177.4.5
//! ПКУ, `calculators::supplier_expense`), the depreciation goes by the initial cost with the
//! improvements ([`improved_month_amount`]) from the month after its use starts. The amount is
//! booked every month, as for a leased object; the ДПС reads the year as one record (ЗІР 104.05
//! № 41076, an explanation), and the sum of the year is the same. In the first month after the
//! update of a database whose closed months hold the payment itself, the months of the year
//! already closed are booked too.

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{AssetUsage, EntrepreneurAsset};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref};

use super::asset_payments::Month;
use super::fop_lease_depreciation::{correcting, expense, minimum_term};
use crate::domain::lease_depreciation::{AfterSingleTax, after_single_tax, improved_month_amount};
use crate::model::policy::{DepreciationAfterSingleTax, FopPolicy, OwnAssetsDepreciation};
use crate::model::status::{System, Timeline};
use crate::queries::general::general_status_in;
use crate::rules::notices::FopNotice;

/// Adds the depreciation of the month for every object but the `excluded` ones (the passenger cars
/// and the objects under a finance lease).
pub(super) fn add(
    ctx: &ReadCtx<'_>,
    org: &Id,
    (month, policy): (&Month<'_>, &FopPolicy),
    excluded: &[Ref<FixedAsset>],
    out: &mut StepOutcome,
) -> Result<()> {
    let Some(assets) = ctx.port::<dyn AssetUsage>() else {
        return Ok(());
    };
    let own = policy.own_assets_depreciation == OwnAssetsDepreciation::FromCommissioning;
    let moved = policy.depreciation_after_single_tax == DepreciationAfterSingleTax::FromNextMonth;
    if own || moved {
        let at = MomentBound::start_of_day(month.period.first_day());
        let objects = own_assets(ctx, assets, org, at, excluded)?;
        let (known, unknown): (Vec<_>, Vec<_>) = objects
            .into_iter()
            .partition(|o| system_of(month.timeline, o).is_some());
        if own {
            add_own(ctx, (assets, org), month, &known, out)?;
        }
        if moved {
            add_moved(ctx, org, month, &known, out)?;
        }
        if !unknown.is_empty() {
            out.diagnostics.push(unknown_notice(month.period, &unknown));
        }
    }
    if !own {
        let at = MomentBound::end_of_day(month.period.last_day());
        let new: Vec<String> = own_assets(ctx, assets, org, at, excluded)?
            .into_iter()
            .filter(|o| system_of(month.timeline, o) == Some(System::General) && new_in(month, o))
            .map(|o| format!("«{}»", o.name))
            .collect();
        if !new.is_empty() {
            out.diagnostics.push(not_chosen_notice(month.period, &new));
        }
    }
    Ok(())
}

/// The system of the taxation on the day the object was put into use; `None`: not in the records.
fn system_of(timeline: &Timeline, own: &OwnAsset) -> Option<System> {
    let status = timeline
        .on(own.object.commissioned_on)
        .map(OnDate::into_value)?;
    Some(if status.is_single() {
        System::Single
    } else {
        System::General
    })
}

/// Whether the object is put into use in the month, or in the months of the year closed before it by
/// the former rule.
fn new_in(month: &Month<'_>, own: &OwnAsset) -> bool {
    let start = Period::of(own.object.commissioned_on);
    start == month.period
        || month
            .closed_before()
            .is_some_and(|(from, to)| from <= start && start <= to)
}

/// The objects put into use on the general system.
fn add_own(
    ctx: &ReadCtx<'_>,
    (assets, org): (&dyn AssetUsage, &Id),
    month: &Month<'_>,
    objects: &[OwnAsset],
    out: &mut StepOutcome,
) -> Result<()> {
    let at = MomentBound::start_of_day(month.period.first_day());
    for own in objects {
        if system_of(month.timeline, own) != Some(System::General) {
            continue;
        }
        let Some(minimum) = minimum_term(ctx, own.object.group, month.period)? else {
            continue;
        };
        let improvements: Vec<(Period, Amount)> = assets
            .improvements(ctx, org, own.asset, at)?
            .into_iter()
            .map(|(date, amount)| (Period::of(date), amount))
            .collect();
        let of = |period: Period| {
            improved_month_amount(
                own.object.cost,
                &improvements,
                own.object.tax_life.max_of(minimum),
                Period::of(own.object.commissioned_on),
                period,
            )
        };
        let closed: Amount = month
            .closed_before()
            .into_iter()
            .flat_map(|(from, to)| from.through(to))
            .filter(|p| general_status_in(month.timeline, *p))
            .map(of)
            .sum();
        if closed.is_positive() {
            let last = month.period.prev().last_day();
            let record = correcting(expense(own.asset, closed), last, month.period);
            out.movements.movement(record);
        }
        let amount = of(month.period);
        if amount.is_positive() {
            out.movements.movement(expense(own.asset, amount));
        }
    }
    Ok(())
}

/// The objects put into use on the single tax.
fn add_moved(
    ctx: &ReadCtx<'_>,
    org: &Id,
    month: &Month<'_>,
    objects: &[OwnAsset],
    out: &mut StepOutcome,
) -> Result<()> {
    let (timeline, period) = (month.timeline, month.period);
    // The first month of the depreciation in the expenses: after a transition, or after the choice in
    // the policy.
    let first = moved_in(timeline, period.prev())
        || FopPolicy::of(ctx, org, period.prev().last_day())?.depreciation_after_single_tax
            != DepreciationAfterSingleTax::FromNextMonth;
    let mut unsettled = Vec::new();
    for own in objects {
        if system_of(timeline, own) != Some(System::Single) {
            continue;
        }
        if let Some(month) = after_transition(ctx, timeline, &own.object, period)? {
            out.movements.movement(expense(own.asset, month.amount));
            unsettled.extend(line(own, &month, period, first));
        }
    }
    if !unsettled.is_empty() {
        out.diagnostics.push(unsettled_notice(period, &unsettled));
    }
    Ok(())
}

/// An own fixed asset that an entrepreneur may depreciate.
struct OwnAsset {
    asset: Ref<FixedAsset>,
    name: String,
    object: EntrepreneurAsset,
}

/// The own fixed assets in use at `at`.
fn own_assets(
    ctx: &ReadCtx<'_>,
    assets: &dyn AssetUsage,
    org: &Id,
    at: MomentBound,
    excluded: &[Ref<FixedAsset>],
) -> Result<Vec<OwnAsset>> {
    let mut out = Vec::new();
    for item in ctx.catalog_items(FixedAsset::CODE, Some(org))? {
        let asset = Ref::<FixedAsset>::new(item.id);
        if item.is_group || excluded.contains(&asset) {
            continue;
        }
        if let Some(object) = assets.entrepreneur_asset(ctx, org, asset, at)? {
            out.push(OwnAsset {
                asset,
                name: item.name,
                object,
            });
        }
    }
    Ok(out)
}

/// The month of an object put into use on the single tax; `None`: no amount in it.
fn after_transition(
    ctx: &ReadCtx<'_>,
    timeline: &Timeline,
    object: &EntrepreneurAsset,
    period: Period,
) -> Result<Option<AfterSingleTax>> {
    let Some(minimum) = minimum_term(ctx, object.group, period)? else {
        return Ok(None);
    };
    let start = Period::of(object.commissioned_on);
    let transitions: Vec<Period> = start
        .next()
        .through(period)
        .filter(|p| moved_in(timeline, *p))
        .collect();
    Ok(after_single_tax(
        object.cost,
        object.tax_life.max_of(minimum),
        start,
        &transitions,
        period,
    ))
}

/// Whether the entrepreneur moved to the general system in `period`.
fn moved_in(timeline: &Timeline, period: Period) -> bool {
    general_status_in(timeline, period) && !general_status_in(timeline, period.prev())
}

/// The object in the warning: in the `first` month of the depreciation in the expenses the whole
/// calculation, in a month after the end of the term counted from the use the dispute about it.
fn line(own: &OwnAsset, month: &AfterSingleTax, period: Period, first: bool) -> Option<String> {
    let OwnAsset { name, object, .. } = own;
    let amount = format::amount(month.amount);
    if period > month.end_of_term {
        return Some(format!(
            "«{name}» — {amount} грн за місяць після кінця строку від введення ({})",
            month.end_of_term.label_ua()
        ));
    }
    first.then(|| {
        format!(
            "«{name}» — {amount} грн на місяць по {}: первісна вартість {} грн, строк {} міс., знос до цього місяця {} грн, залишок {} грн",
            month.last.label_ua(),
            format::amount(object.cost),
            month_count(object, month),
            format::amount(month.wear),
            format::amount(object.cost - month.wear),
        )
    })
}

/// The term in months: from the use to the end of the term.
fn month_count(object: &EntrepreneurAsset, month: &AfterSingleTax) -> i32 {
    Period::of(object.commissioned_on).months_until(month.end_of_term)
}

fn unsettled_notice(period: Period, lines: &[String]) -> Diagnostic {
    Notice::new(
        FopNotice::DepreciationAfterSingleTax,
        format!(
            "{}: у витрати ФОП включено амортизацію основних засобів, введених на єдиному податку: {}. Податковий кодекс прямо не каже, з якого місяця й до якого амортизувати об'єкт після переходу; за аналогією з узагальнюючою консультацією (наказ Мінфіну № 66) строк рахують від введення, тоді останнього місяця у витратах немає. Радимо отримати індивідуальну податкову консультацію (ст. 52 ПКУ)",
            period.label_ua(),
            lines.join("; ")
        ),
    )
    .into()
}

fn unknown_notice(period: Period, objects: &[OwnAsset]) -> Diagnostic {
    let names: Vec<String> = objects
        .iter()
        .map(|o| {
            format!(
                "«{}» (введено {})",
                o.name,
                super::date(o.object.commissioned_on)
            )
        })
        .collect();
    Notice::new(
        FopNotice::DepreciationSystemUnknown,
        format!(
            "{}: амортизацію не включено до витрат ФОП: {}. На день введення немає документа «Податковий статус», тож невідомо, чи був ФОП на єдиному податку",
            period.label_ua(),
            names.join(", ")
        ),
    )
    .into()
}

fn not_chosen_notice(period: Period, names: &[String]) -> Diagnostic {
    Notice::new(
        FopNotice::OwnDepreciationNotChosen,
        format!(
            "{}: на загальній системі введено в експлуатацію {}. Оплата основного засобу витратою не є (пп. 177.4.5 ПКУ), а його амортизації у витратах немає, бо її не обрано в обліковій політиці",
            period.label_ua(),
            names.join(", ")
        ),
    )
    .into()
}
