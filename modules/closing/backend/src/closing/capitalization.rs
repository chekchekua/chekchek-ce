//! `closing.capitalization` (47): the costs of an object of the mode «Капіталізується» go from 23 to
//! the capital investments, Дт 154 [the object of the capital investments of the card] Кт 23 [the
//! object of costs] (НП(С)БО 8 «Нематеріальні активи» п. 7–9, 17; Інструкція № 291, рах. 15).
//!
//! The costs before the date the criteria of п. 7 are met are the expenses of the period and never
//! become a part of an asset (п. 8, 9). «Облік часу за об'єктами витрат» already refuses the hours before
//! that date; what another document left on 23 stays there with a warning, because the step cannot
//! choose the account of the expenses for the accountant.
//!
//! П. 7 of НП(С)БО 8 is about an intangible asset, so the account is 154: a tangible asset is made
//! through 151 and 152 without this mode. The step runs after the allocation of the overheads (40);
//! the objects of this mode are not in its base. The levels of the production module leave the costs
//! of these objects on 23 too, so the step works the same with it.

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::object::{
    AnalyticObject, AnalyticObjectData, ClosingMode, cost_object_card,
};
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::closing::gl::end_of;
use module_sdk_ledger::gl::{CarriedSide, SideBalanceRow, split_by_rows};
use module_sdk_ledger::kinds::{Division, ExpenseItem, Item};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::CostObjectKey;
use module_sdk_ledger::prelude::*;

use module_sdk_ledger::typed::{Kind, Ref};

use super::services_cost::ref_of;
use crate::domain::capitalization::{EarlyCosts, early_costs};
use crate::domain::format::money;
use crate::model::changed_rules::{COST_OBJECTS, by_cost_objects};
use crate::queries::capitalized::Since;
use crate::queries::services_cost::{balances, net_of};
use crate::rules::notices::ClosingNotice;

pub struct Capitalization;

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.capitalization` (47).
    pub CapitalizationStep = "closing.capitalization"
);

const POSTS_TO: &[&str] = &[
    acc::INTANGIBLE_ASSET_ACQUISITION.code(),
    acc::PRODUCTION.code(),
];

impl ClosingStep for Capitalization {
    fn version(&self) -> u32 {
        1
    }
    fn added_by_rule(&self) -> Option<&'static str> {
        Some(COST_OBJECTS.code)
    }
    fn code(&self) -> &str {
        CapitalizationStep::CODE
    }

    fn label(&self) -> &str {
        "Капіталізація витрат на розробку (23 → 154)"
    }

    fn order(&self) -> u32 {
        47
    }

    fn posts_to(&self) -> &[&str] {
        POSTS_TO
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        if !by_cost_objects(&read, org, period)? {
            return Ok(StepOutcome::skipped());
        }

        let mut out = StepOutcome::default();
        let by_key = balances(&read, org, end_of(period))?;
        for (key, rows) in by_key {
            let Some(id) = key.cost_object() else {
                continue;
            };
            let Some(card) = cost_object_card(&read, Ref::new(*id))? else {
                continue;
            };
            if card.data.closing_mode != Some(ClosingMode::Capitalized) {
                continue;
            }
            let object = Object {
                id: *id,
                name: card.name,
                data: card.data,
            };
            let early = before_criteria(&read, org, &key, &object, period)?;
            out.diagnostics.extend(removal_notices(&object, &early));
            capitalize(&object, &rows, early.left, period, &mut out)?;
        }
        out.skipped = out.movements.is_empty() && out.diagnostics.is_empty();
        Ok(out)
    }
}

/// An object of the mode «Капіталізується» with its card.
struct Object {
    id: Id,
    name: String,
    data: AnalyticObjectData,
}

impl Object {
    fn link(&self) -> Link {
        Link::Catalog {
            catalog_type: AnalyticObject::CODE.to_string(),
            id: self.id,
        }
    }
}

/// The costs from before the criteria that are still on 23: they are the expenses of the period
/// whatever the later months show (п. 8). What was taken off the object since is shared by
/// [`early_costs`].
fn before_criteria(
    read: &ReadCtx<'_>,
    org: &Id,
    key: &CostObjectKey,
    object: &Object,
    period: Period,
) -> Result<EarlyCosts> {
    let Some(criteria) = object
        .data
        .criteria_date
        .filter(|d| *d <= period.last_day())
    else {
        return Ok(EarlyCosts::default());
    };
    let early = match balances(read, org, MomentBound::start_of_day(criteria))?.get(key) {
        Some(rows) => net_of(rows),
        None => Amount::ZERO,
    };
    if !early.is_positive() {
        return Ok(EarlyCosts::default());
    }
    let since = Since { org, key, criteria };
    let changes = since.changes(read, period.last_day(), CapitalizationStep::CODE)?;
    Ok(early_costs(early, &changes, period))
}

/// What the closing says about the costs taken off an object in the month: which nobody named and
/// which it counted as early ones.
fn removal_notices(object: &Object, early: &EarlyCosts) -> Vec<Diagnostic> {
    let Some(criteria) = object.data.criteria_date else {
        return Vec::new();
    };
    let day = criteria.format("%d.%m.%Y").to_string();
    let (counted, rest) = early.expensed;
    [
        early
            .unnamed
            .is_positive()
            .then(|| unnamed(object, &day, early.unnamed)),
        counted
            .is_positive()
            .then(|| expensed(object, &day, counted, rest)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The warning that nothing says which costs were taken off, so the asset was reduced.
fn unnamed(object: &Object, day: &str, amount: Amount) -> Diagnostic {
    Diagnostic::from(Notice::new(
        ClosingNotice::CapitalizedCostsUnnamed,
        format!(
            "«{}»: не вказано, яких витрат стосується зняття {} — до {day} чи пізніших; вартість активу зменшено на цю суму",
            object.name,
            money(amount)
        ),
    ))
    .cause("На об'єкті є і витрати до дати виконання критеріїв, і пізніші. Якщо знято ранні, вартість активу занижено, а на рахунку 23 лишилося зайве")
    .link(object.link())
}

/// The note that what went to 941 was counted as the costs from before the criteria.
fn expensed(object: &Object, day: &str, counted: Amount, rest: Amount) -> Diagnostic {
    let rest = if rest.is_positive() {
        format!("; решта {} зменшила вартість активу", money(rest))
    } else {
        String::new()
    };
    Diagnostic::from(Notice::new(
        ClosingNotice::EarlyCostsExpensed,
        format!(
            "«{}»: віднесене на рахунок 941 зараховано як витрати до {day} — {}{rest}",
            object.name,
            money(counted)
        ),
    ))
    .link(object.link())
}

fn capitalize(
    object: &Object,
    rows: &[SideBalanceRow],
    early: Amount,
    period: Period,
    out: &mut StepOutcome,
) -> Result<()> {
    let amount = net_of(rows) - early;
    if early.is_positive() {
        out.diagnostics.push(waits(
            object,
            early,
            "їх понесено до дати виконання критеріїв: це витрати періоду, а не актив",
        ));
    }
    if amount.is_zero() {
        return Ok(());
    }

    let met = object
        .data
        .criteria_date
        .is_some_and(|d| d <= period.last_day());
    let asset = match object.data.asset {
        Some(asset) if met => asset,
        _ => {
            out.diagnostics
                .push(waits(object, amount, &missing(object, period)));
            return Ok(());
        }
    };

    let content = format!("Капіталізація витрат: «{}»", object.name);
    // П2: the credit is each row of 23 as read, the capital investment object is the only
    // analytics of 154 (Інструкція № 291, рах. 15).
    let sides: Vec<(CarriedSide, Amount)> = rows.iter().map(|r| (r.side.clone(), r.net)).collect();
    for (side, share) in split_by_rows(amount, &sides)? {
        let entry = acc::entry(
            acc::INTANGIBLE_ASSET_ACQUISITION.with(Some(Ref::<FixedAsset>::new(asset.id()))),
            acc::PRODUCTION.with((
                ref_of::<ExpenseItem>(side.sub[0].as_deref())?,
                ref_of::<Division>(side.sub[1].as_deref())?,
                ref_of::<Item>(side.sub[2].as_deref())?,
            )),
            share,
        );
        out.movements
            .entry(entry.cr_carried(&side).content(content.clone()));
    }
    out.diagnostics.push(Diagnostic::from(Notice::new(
        ClosingNotice::CostsCapitalized,
        if amount.is_negative() {
            format!(
                "«{}»: вартість капітальних інвестицій зменшено на {} (сторно Дт 154 Кт 23)",
                object.name,
                money(-amount)
            )
        } else {
            format!(
                "«{}»: на капітальні інвестиції віднесено {} (Дт 154 Кт 23)",
                object.name,
                money(amount)
            )
        },
    )));
    Ok(())
}

/// Why the costs of the month cannot go to an asset.
fn missing(object: &Object, period: Period) -> String {
    match object.data.criteria_date {
        None => "у картці немає дати виконання критеріїв".to_string(),
        Some(d) if d > period.last_day() => format!(
            "критерії виконано лише з {}: витрати до цієї дати — витрати періоду",
            d.format("%d.%m.%Y")
        ),
        Some(_) => "у картці немає об'єкта капітальних інвестицій".to_string(),
    }
}

/// The warning about costs that stay on 23.
fn waits(object: &Object, amount: Amount, why: &str) -> Diagnostic {
    Diagnostic::from(Notice::new(
        ClosingNotice::CapitalizationWaits,
        format!(
            "«{}»: {} лишаються на рахунку 23 — {why}",
            object.name,
            money(amount)
        ),
    ))
    .cause("Витрати на розробку визнають активом лише з дати, коли виконано критерії п. 7 НП(С)БО 8; витрачене раніше активом не стає (п. 8)")
    .link(object.link())
}
