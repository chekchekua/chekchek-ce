//! The rules of the mark «Невиробничий» of the card (ПКУ пп. 138.3.2): the assets it applies to
//! ([`check`]) and the months it may change ([`check_change`]). The mark acts from its date, so a
//! new date or its removal never changes the tax depreciation of a month already depreciated.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref};

use super::{AssetCard, DepreciationFields};
use crate::model::groups::TaxGroup;
use crate::queries::plan_bases::last_accrual;
use crate::queries::state;

/// The errors of the mark in the data of a card: the mark without its date, and the mark on an
/// asset without tax differences (land and the groups 10, 11 are not fixed assets of
/// ПКУ пп. 14.1.138).
pub(super) fn check(
    err: &mut impl FnMut(&str, String),
    dep: &<DepreciationFields as FieldSet>::Draft,
    group: Option<&TaxGroup>,
    land: bool,
) {
    if dep.non_production != Some(true) {
        return;
    }
    let f = DepreciationFields::F;
    if land || group.is_some_and(TaxGroup::outside_tax_differences) {
        err(
            f.non_production.name(),
            "Невиробничими позначають основні засоби й нематеріальні активи: земля, бібліотечні фонди й малоцінні необоротні матеріальні активи податкової амортизації за п. 138.3 ПКУ не мають, різниць за ними немає".to_string(),
        );
    }
    if dep.non_production_from.is_none() {
        err(
            f.non_production_from.name(),
            "Вкажіть дату, з якої об'єкт невиробничий".to_string(),
        );
    }
}

/// The errors of a change of the mark of a stored card: a month already depreciated would get
/// another tax depreciation, or an asset that has left the books other differences.
pub(super) fn check_change(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    item: &CatalogItem,
    card: &AssetCard,
) -> Result<Vec<FieldError>> {
    let (Some(org), Some(stored)) = (
        item.org,
        ctx.catalog_item_opt(&item.id)?
            .filter(|s| s.catalog_type == item.catalog_type),
    ) else {
        return Ok(Vec::new());
    };
    let Ok(stored) = AssetCard::parse(&stored) else {
        return Ok(Vec::new());
    };
    let (was, now) = (stored.non_production_from, card.non_production_from);
    // The months after the earlier of the two dates change.
    let Some(earlier) = was.into_iter().chain(now).min().filter(|_| was != now) else {
        return Ok(Vec::new());
    };
    let f = DepreciationFields::F;
    let path = if now.is_some() {
        f.non_production_from.name()
    } else {
        f.non_production.name()
    };
    let error = |text: String| Ok(vec![FieldError::new(format!("data.{path}"), text)]);

    let usage = state::usage(ctx, &org, Ref::new(item.id), state::far_future())?;
    if usage.disposed.is_some() && !usage.on_balance() {
        return error(
            "Об'єкт уже вибув: ознака «Невиробничий» змінила б податкові різниці його вибуття. Скасуйте проведення вибуття, змініть картку і проведіть його знову".to_string(),
        );
    }
    let Some(last) = last_accrual(ctx, &org, &stored)?.map(Period::of) else {
        return Ok(Vec::new());
    };
    // For the accelerated depreciation the transfer is a breach of its conditions, recorded in the
    // month of the date itself (п. 43-1 підрозд. 4 розд. XX ПКУ).
    let first = if stored.accelerated {
        Period::of(earlier)
    } else {
        Period::of(earlier).next()
    };
    if last < first {
        return Ok(Vec::new());
    }
    error(format!(
        "Амортизацію за «{}» уже нараховано, а ця зміна змінює податкову амортизацію з місяця «{}». Вкажіть дату не раніше {} або перевідкрийте місяці з «{}» і запишіть картку знову",
        last.label_ua(),
        first.label_ua(),
        module_sdk_ledger::kernel::format_date_ua(last.first_day()),
        first.label_ua(),
    ))
}
