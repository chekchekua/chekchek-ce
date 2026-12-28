//! The rules of the mark «Прискорена податкова амортизація» of the card (п. 43-1 підрозд. 4 розд. XX
//! ПКУ): the groups it applies to ([`check`]), the dates of the commissioning
//! ([`commissioning_problem`]) and the months it may change ([`check_change`]).

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::closing::months_to_close_before;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref};

use super::{AssetCard, DepreciationFields};
use crate::domain::term::Months;
use crate::model::groups::{self, TaxGroup};
use crate::queries::plan_bases::last_accrual;
use crate::queries::state;

/// The errors of the mark in the data of a card: a group without the right.
pub(super) fn check(
    err: &mut impl FnMut(&str, String),
    dep: &<DepreciationFields as FieldSet>::Draft,
    group: Option<&TaxGroup>,
) {
    if dep.accelerated == Some(true)
        && group.is_some_and(|g| !groups::ACCELERATED_GROUPS.contains(&g.code))
    {
        err(
            DepreciationFields::F.accelerated.name(),
            "Прискорену податкову амортизацію застосовують до груп 4, 5, 9 і передавальних пристроїв групи 3 (п. 43-1 підрозд. 4 розд. XX ПКУ): зніміть позначку або оберіть іншу податкову групу".to_string(),
        );
    }
}

/// The term of п. 43-1 for the group of the card put into use on `on`; `None` when the law gives no
/// right on that date.
pub fn accelerated_term(
    ctx: &dyn BoundedReads,
    card: &AssetCard,
    on: Date,
) -> Result<Option<Months>> {
    if !groups::ACCELERATED_GROUPS.contains(&card.tax_group.code) {
        return Ok(None);
    }
    let member = groups::min_term_member(card.tax_group.code);
    Ok(groups::ACCELERATED_TERM
        .version(ctx, &member, on)?
        .map(|(years, _)| years)
        .filter(|years| *years > 0)
        .map(Months::of_years))
}

/// Why an asset put into use on `on` cannot be depreciated by п. 43-1, or `None`.
pub fn commissioning_problem(
    ctx: &dyn BoundedReads,
    card: &AssetCard,
    on: Date,
) -> Result<Option<String>> {
    if !card.accelerated || accelerated_term(ctx, card, on)?.is_some() {
        return Ok(None);
    }
    Ok(Some(format!(
        "на дату введення в експлуатацію {} права на прискорену податкову амортизацію немає (п. 43-1 підрозд. 4 розд. XX ПКУ): зніміть позначку в картці",
        module_sdk_ledger::kernel::format_date_ua(on)
    )))
}

/// The errors of a change of the mark of a stored card: the right is chosen before the first
/// depreciation, and the month of a breach may only be one neither depreciated nor closed yet.
pub(super) fn check_change(
    ctx: &dyn BoundedReads,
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
    let marked = stored.accelerated != card.accelerated;
    let (was, now) = (stored.accelerated_ended_on, card.accelerated_ended_on);
    if !marked && was == now {
        return Ok(Vec::new());
    }

    let f = DepreciationFields::F;
    let error = |path: &str, text: String| Ok(vec![FieldError::new(format!("data.{path}"), text)]);
    let usage = state::usage(ctx, &org, Ref::new(item.id), state::far_future())?;
    if usage.disposed.is_some() && !usage.on_balance() {
        return error(
            f.accelerated.name(),
            "Об'єкт уже вибув: зміна прискореної амортизації змінила б податкові різниці його вибуття. Скасуйте проведення вибуття, змініть картку і проведіть його знову".to_string(),
        );
    }
    let Some(last) = last_accrual(ctx, &org, &stored)?.map(Period::of) else {
        return Ok(Vec::new());
    };
    if marked {
        return error(
            f.accelerated.name(),
            if card.accelerated {
                "Податкову амортизацію цього об'єкта вже нараховано за п. 138.3 ПКУ: перехід на прискорену амортизацію посеред строку програма не веде. Позначку ставлять до першого нарахування".to_string()
            } else {
                "Прискорену амортизацію за об'єктом уже нараховано: щоб припинити її, вкажіть дату в полі «Умови прискореної амортизації порушено з дати», позначку не знімайте".to_string()
            },
        );
    }
    let Some(earliest) = was.into_iter().chain(now).min().map(Period::of) else {
        return Ok(Vec::new());
    };
    if last < earliest {
        // A month of a conservation has no depreciation, but its closing records the breach.
        let closed = months_to_close_before(ctx, &org, earliest.next())?.is_empty();
        if !closed {
            return Ok(Vec::new());
        }
        return error(
            f.accelerated_ended_on.name(),
            format!(
                "Місяць «{}» уже закрито, а порушення умов враховує закриття місяця, у якому воно сталося. Перевідкрийте цей місяць і запишіть картку знову або вкажіть дату у відкритому місяці",
                earliest.label_ua(),
            ),
        );
    }
    error(
        f.accelerated_ended_on.name(),
        format!(
            "Амортизацію за «{}» уже нараховано, а порушення умов враховує місяць, у якому воно сталося. Вкажіть дату не раніше {} або перевідкрийте цей місяць і запишіть картку знову",
            last.label_ua(),
            module_sdk_ledger::kernel::format_date_ua(last.next().first_day()),
        ),
    )
}
