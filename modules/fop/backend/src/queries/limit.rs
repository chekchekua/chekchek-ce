//! How much of the income limit of the group is used from 1 January to a date (п. 291.4 ПКУ): the
//! limit, the income, what remains, the share, and the dates of the excess and of the mandatory
//! transition (п. 298.2.3 ПКУ).

use std::collections::{BTreeMap, HashMap};

use crate::calculators::agent_money::CorrectedPayment;
use crate::registers::fop_income::IncomeKind;
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::rules::notices::FopNotice;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::Year;
use schemars::JsonSchema;
use serde::Serialize;

use crate::documents::fop_income_entry::{IncomeEntry, IncomeEntryHeader, IncomeEntryKind};
use crate::domain::calendar::{self, jan1};
use crate::domain::income_split::split_by_limit;
use crate::model::rates::YearRates;
use crate::model::rates::{
    FOP_LIMIT_EXCESS_APPLICATION_DAY, FOP_LIMIT_PROPORTIONAL_AFTER_MARTIAL,
    FOP_PLATFORM_INCOME_IN_LIMIT, LEGAL_ENTITY_BEFORE_GROUP3, legal_entity_before_group3,
};
use crate::model::settings::{INCOME_LIMIT_DOCUMENT_WARNING_PERCENT, INCOME_LIMIT_WARNING_PERCENT};
use crate::model::status::{Group, RateClass, ThirdGroupRate, Timeline, org_kind};
use crate::queries::income::{self, Known};
use crate::queries::opening;
use module_sdk_ledger::typed::{FieldSet, Kind};

/// Whether an amount is left out of the answer: the zero of a figure that most payers do not have.
fn blank_amount(amount: &Amount) -> bool {
    amount.is_zero()
}

/// Use of the limit up to a date.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "FopLimit")]
pub struct LimitState {
    pub group: Option<u8>,
    pub limit: Option<Amount>,
    /// The income from 1 January that counts toward the limit, [`LimitState::platform_income`]
    /// included.
    pub income: Amount,
    /// The part of [`LimitState::income`] that a ФОП received through digital platforms as a natural
    /// person (п. 292.17 ПКУ, from 01.01.2027): the single tax does not apply to it.
    #[serde(skip_serializing_if = "blank_amount")]
    pub platform_income: Amount,
    pub remaining: Option<Amount>,
    /// Share of the limit, % (2 decimals).
    #[schemars(with = "Option<Decimal>")]
    pub share: Option<Percent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exceeded_on: Option<Date>,
    /// First day of the quarter after the excess: the mandatory transition (п. 298.2.3 ПКУ).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition_on: Option<Date>,
    /// The part of the excess received in the months of the military service (п. 25 підрозд. 10
    /// розд. XX ПКУ): chekchek does not charge 15 % on it, but the tax authority (ЗІР № 44389)
    /// does, and the messages about the excess say so.
    #[serde(skip)]
    #[schemars(skip)]
    pub mobilized_excess: Amount,
    /// The part of the excess that the income of the book makes: only it is taxed at the higher rate
    /// (п. 293.4, 293.5 ПКУ). The income through digital platforms outside the business counts
    /// toward the limit but is not income of the single tax payer.
    #[serde(skip_serializing_if = "blank_amount")]
    pub taxed_excess: Amount,
    /// A reminder to enter the income through digital platforms outside the business
    /// ([`platform_income_notice`]). Only for a ФОП from 01.01.2027 without such records.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform_income_note: Option<String>,
}

/// How much of a limit is used: the income as a percentage of the limit with 2 decimals, rounded
/// half away from zero (`module_sdk_ledger::kernel::ROUNDING`; scenario
/// `fop/limit-share-half-away-from-zero`: 50,005 % → 50,01 %). It is not a share, as the income can
/// go over the limit (101,08 %); a zero limit gives 0 %.
pub fn share_of(income: Amount, limit: Amount) -> Percent {
    if limit.is_zero() {
        return Percent::ZERO;
    }
    // The order of operations is × 100, then ÷ the limit, then rounding.
    Percent::new(
        (income.decimal() * Percent::HUNDRED.value() / limit.decimal())
            .round_dp_with_strategy(2, module_sdk_ledger::kernel::ROUNDING),
    )
}

impl LimitState {
    /// The use of the limit, % ([`share_of`]).
    pub fn share_percent(&self) -> Option<Percent> {
        self.share
    }
}

/// The income limit of `group` in the year of `rates` for the payer of `timeline` (п. 291.4 ПКУ).
/// It is the limit of the year; in 2023, after the 2 % regime, it is in proportion to the calendar
/// months of the year in which the payer did not apply the regime (пп. 9-1.4.3 п. 9-1 підрозд. 8
/// розд. XX ПКУ, Закон № 3219-IX; norm `fop.limit_proportional_after_martial`), rounded to the
/// kopeck. A month with any day of the regime counts as a month of the regime. A payer that did not
/// use the regime in the year has the whole limit, as the rule is for payers that used it
/// (п. 9-1.4, «платників, які до 1 серпня 2023 року використовували особливості оподаткування»). A
/// legal entity in a year before it was a payer of the third group (2012–2014: groups 4 and 6) is
/// rejected ([`LEGAL_ENTITY_BEFORE_GROUP3`]).
pub fn group_limit(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    rates: &YearRates,
    group: Group,
    year: Year,
) -> Result<Option<Amount>> {
    if legal_entity_before_group3(ctx, org, year.last_day())? {
        return Err(Error::business(LEGAL_ENTITY_BEFORE_GROUP3));
    }
    let Some(limit) = rates.limit(group) else {
        return Ok(None);
    };
    if !FOP_LIMIT_PROPORTIONAL_AFTER_MARTIAL.in_force(ctx, year.first_day())? {
        return Ok(Some(limit));
    }
    let all_months = year.first_period().through(year.last_period()).count();
    let regime_months = year
        .first_period()
        .through(year.last_period())
        .filter(|m| {
            timeline
                .periods(m.first_day(), m.last_day())
                .iter()
                .any(|(_, _, s)| s.normal_class() == RateClass::R2)
        })
        .count();
    if regime_months == 0 {
        return Ok(Some(limit));
    }
    let months = |n: usize| -> Result<module_sdk_ledger::kernel::Exact> {
        Ok(Exact::new(Decimal::from(u32::try_from(n).map_err(
            |_| Error::internal("the number of the months of a year is not a u32"),
        )?)))
    };
    let without = months(all_months.saturating_sub(regime_months))?;
    let all = months(all_months)?;
    let proportional = limit
        .exact()
        .checked_mul(without)
        .and_then(|x| x.checked_div(all))
        .ok_or_else(|| Error::internal("the proportional income limit overflows"))?;
    Ok(Some(proportional.round(Rounding::Kopeck)))
}

/// Whether the income a person received through digital platforms outside the business counts toward
/// the limit of `org` on `date` (п. 292.17 ПКУ, from 01.01.2027). Not for a legal entity, which has
/// no other income than that of its books.
pub fn counts_platform_income(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: Date,
) -> Result<bool> {
    let legal = org_kind(ctx, org)? == OrgKind::Legal;
    Ok(!legal && FOP_PLATFORM_INCOME_IN_LIMIT.in_force(ctx, date)?)
}

/// The income through digital platforms outside the business in `from..=to`, by date: the posted
/// manual records of the kind [`IncomeEntryKind::PlatformLimit`].
pub fn platform_income(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<(Date, Amount)>> {
    if !counts_platform_income(ctx, org, to)? {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for doc in ctx.documents_of_period(org, IncomeEntry::CODE, from, to)? {
        let h = IncomeEntryHeader::read(&doc.header)?;
        if h.kind == IncomeEntryKind::PlatformLimit {
            out.push((doc.date, h.amount));
        }
    }
    out.sort_by_key(|(date, _)| *date);
    Ok(out)
}

/// The reminder beside the income limit of a ФОП on `date`: from 01.01.2027 the income the person
/// received through digital platforms outside the business counts toward the limit as well
/// (п. 292.17 ПКУ), and only the accountant knows of it. `None` before the norm is in force, for a
/// legal entity, and when the year has such a record. The caller checks that the payer is on the
/// single tax.
pub fn platform_income_notice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: Date,
) -> Result<Option<Notice>> {
    if !counts_platform_income(ctx, org, date)?
        || !platform_income(ctx, org, jan1(Year::of(date)), date)?.is_empty()
    {
        return Ok(None);
    }
    Ok(Some(Notice::new(
        FopNotice::PlatformIncomeNotCounted,
        "З 01.01.2027 до обсягу доходу, від якого залежить право на єдиний податок, входить і дохід, який ви отримали через цифрові платформи як фізична особа, не як підприємець: оренда нерухомості й транспорту, особисті послуги, продаж товарів (п. 292.17 ПКУ). Якщо такий дохід є, внесіть його документом «Запис доходу (вручну)» з видом «Через цифрову платформу, не як підприємець»: він увійде лише в ліміт. Єдиним податком він не оподатковується: податок з нього утримує оператор платформи (ст. 178¹ ПКУ)",
    )))
}

/// The use of the limit from 1 January to `to`, by what is recorded through that day.
pub fn limit_state(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    rates: &YearRates,
    year: Year,
    to: Date,
) -> Result<LimitState> {
    limit_state_as_of(ctx, org, timeline, rates, (year, to), Known::through(to))
}

/// [`limit_state`] with the corrections of the income of these days that are `known` later, as the
/// declaration of the period has them.
pub fn limit_state_as_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    rates: &YearRates,
    (year, to): (Year, Date),
    known: Known,
) -> Result<LimitState> {
    let status = timeline.single_on(to).map(OnDate::into_value).or_else(|| {
        timeline
            .periods(jan1(year), to)
            .iter()
            .rev()
            .find(|(_, _, s)| s.is_single())
            .map(|(_, _, s)| *s)
    });
    let group = status.and_then(|s| s.group);
    let limit = match group {
        Some(g) => group_limit(ctx, org, timeline, rates, g, year)?,
        None => None,
    };
    // `income` is what counts toward the limit, `book` its part from the book of income.
    let mut income = Amount::ZERO;
    let mut book = Amount::ZERO;
    let mut exceeded_on = None;
    // The income of the year before the start of accounting in the program (document «Вступні дані
    // єдиного податку»): the limit is the income «протягом календарного року» (п. 291.4 ПКУ).
    if let Some(o) = opening::of_year(ctx, org, year)? {
        for q in o.quarters.iter().filter(|q| q.as_of <= to) {
            income += q.income + q.excess;
            book = income;
            if exceeded_on.is_none()
                && !q.excess.is_zero()
                && let Some(l) = limit
                && income > l
            {
                exceeded_on = Some(q.as_of);
            }
        }
    }
    let mut platform = platform_income(ctx, org, jan1(year), to)?
        .into_iter()
        .peekable();
    let mut platform_total = Amount::ZERO;
    // Adds the income through digital platforms received before a day of the book (all of it at the
    // end): it may bring the income over the limit by itself.
    let mut add_platform =
        |before: Option<Date>, income: &mut Amount, exceeded: &mut Option<Date>| {
            while let Some((date, amount)) =
                platform.next_if(|(date, _)| before.is_none_or(|day| *date < day))
            {
                platform_total += amount;
                *income += amount;
                if exceeded.is_none() && limit.is_some_and(|l| *income > l) {
                    *exceeded = Some(date);
                }
            }
            !platform_total.is_zero()
        };
    let mut mobilized_excess = Amount::ZERO;
    for (m, signed) in counted_rows(ctx, org, (year, to), known)? {
        // Under пп. 9-1.4.1 п. 9-1 підрозд. 8 розд. XX ПКУ the income of the 2 % regime does not
        // count toward the limit.
        let rec = income::record(&m)?;
        let class = rec.rate_class;
        if class == Some(RateClass::R2) {
            continue;
        }
        let with_platform = add_platform(Some(m.moment.date), &mut income, &mut exceeded_on);
        let before = book;
        income += signed;
        book += signed;
        let receipt = rec.kind != IncomeKind::Refund;
        // Under п. 25 підрозд. 10 розд. XX ПКУ the income of the months of the service is not split
        // off at 15 %, but it counts toward the limit (п. 291.4), so its part over the limit is
        // also an excess.
        let mobilized = class == Some(RateClass::Mobilized) && receipt;
        if mobilized
            && let Some(l) = limit
            && book > l
        {
            mobilized_excess += book - before.max_of(l);
        }
        if exceeded_on.is_none()
            && (class.is_some_and(RateClass::is_excess) || mobilized || with_platform)
            && receipt
        {
            // Only an excess of the limit, not a violation of the conditions.
            if let Some(l) = limit
                && income > l
            {
                exceeded_on = Some(m.moment.date);
            }
        }
    }
    add_platform(None, &mut income, &mut exceeded_on);
    // A later refund lowers the excess.
    // saturate: with no limit, nothing is over it
    let taxed_excess = limit.map_or(Amount::ZERO, |l| (book - l).max_of(Amount::ZERO));
    let mobilized_excess = mobilized_excess.min_of(taxed_excess);
    let platform_income_note = match limit {
        Some(_) => platform_income_notice(ctx, org, to)?.map(|n| n.message().to_string()),
        None => None,
    };
    Ok(LimitState {
        group: group.map(Group::number),
        limit,
        income,
        platform_income: platform_total,
        remaining: limit.map(|l| l - income),
        share: limit.filter(|l| !l.is_zero()).map(|l| share_of(income, l)),
        exceeded_on,
        transition_on: exceeded_on.map(calendar::next_quarter_start),
        mobilized_excess,
        taxed_excess,
        platform_income_note,
    })
}

/// The income over the limit of a quarter that was taxed at the rate of the group.
pub struct UntaxedExcess {
    /// The last month of the quarter.
    pub quarter: Period,
    pub excess: Amount,
    /// What the higher rate adds to the tax given.
    pub tax: Amount,
}

/// The income over the limit through `last`, by quarters of `year`, that the former rule
/// ([`OPENING_INCOME`](crate::model::changed_rules::OPENING_INCOME)) taxed at the rate of the group,
/// for it did not count the income before the start of accounting. Each receipt is over the limit of
/// the group of its own day, whatever the status is later.
pub fn untaxed_excess(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    year: Year,
    last: Date,
) -> Result<Vec<UntaxedExcess>> {
    let mut counted = opening::income_of_year(ctx, org, year)?;
    if !counted.is_positive() {
        return Ok(Vec::new());
    }
    let rates = YearRates::load(ctx, year)?;
    let to = last.min(year.last_day());

    // The parts over the limit in the order of the receipts.
    let mut over: Vec<(Period, RateClass, Amount)> = Vec::new();
    for (m, signed) in counted_rows(ctx, org, (year, to), Known::through(to))? {
        let date = m.moment.date;
        let (Some(class), Some(status)) =
            (income::record(&m)?.rate_class, timeline.single_on(date))
        else {
            continue;
        };
        if matches!(class, RateClass::R2 | RateClass::General) {
            continue;
        }
        let before = counted;
        counted += signed;
        if class.is_excess() || class == RateClass::Mobilized {
            continue;
        }
        if signed.is_negative() {
            // What was given back is of the latest receipt: its part over the limit goes first.
            let mut back = -signed;
            while let Some((_, _, part)) = over.last_mut().filter(|_| back.is_positive()) {
                let taken = back.min_of(*part);
                *part -= taken;
                back -= taken;
                if part.is_zero() {
                    over.pop();
                }
            }
            continue;
        }
        let Some(group) = status.value().group else {
            continue;
        };
        if let Some(limit) = group_limit(ctx, org, timeline, &rates, group, year)? {
            let excess = split_by_limit(before, signed, limit).1;
            if excess.is_positive() {
                over.push((Period::of(date).quarter_end(), class, excess));
            }
        }
    }

    let legal = org_kind(ctx, org)? == OrgKind::Legal;
    let mut sums: BTreeMap<(Period, RateClass), Amount> = BTreeMap::new();
    for (quarter, class, excess) in over {
        *sums.entry((quarter, class)).or_default() += excess;
    }
    let mut out: Vec<UntaxedExcess> = Vec::new();
    for ((quarter, class), excess) in sums {
        let rate = match class {
            RateClass::R3 => rates.rate_vat,
            RateClass::R5 => rates.rate_novat,
            // The tax of groups 1–2 does not depend on the income.
            // The others are not over the limit of the group.
            RateClass::Fixed
            | RateClass::R2
            | RateClass::R15
            | RateClass::Double3
            | RateClass::Double5
            | RateClass::General
            | RateClass::Mobilized => Percent::ZERO,
        };
        let higher = match legal {
            true => YearRates::double_tax(excess, rate),
            false => YearRates::tax(excess, rates.rate_excess),
        };
        let tax = higher - YearRates::tax(excess, rate);
        match out.last_mut().filter(|q| q.quarter == quarter) {
            Some(q) => {
                q.excess += excess;
                q.tax += tax;
            }
            None => out.push(UntaxedExcess {
                quarter,
                excess,
                tax,
            }),
        }
    }
    Ok(out)
}

/// The rows of the book of a year through `to` with what each adds to the income of the year; a
/// refund of an advance of an earlier year adds nothing. The
/// money of a committent never was the income of its agent (п. 292.4 ПКУ), so it does not exceed the
/// limit on the day it came either: a reduction of the income of a payment counts with the payment,
/// not on the day of the document that showed it. The corrections recorded after `to` that are
/// `known` are among them.
fn counted_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    (year, to): (Year, Date),
    known: Known,
) -> Result<Vec<(StoredMovement, Amount)>> {
    let mut rows = Vec::new();
    let mut reductions: HashMap<Id, Amount> = HashMap::new();
    let mut recorded = income::income_rows(ctx, org, jan1(year), to)?;
    recorded.extend(income::later_corrections(ctx, org, to, known)?);
    for m in recorded {
        let signed = income::year_signed_income(&m, year)?;
        match m.attr::<CorrectedPayment>()? {
            Some(of) if signed.is_negative() => {
                *reductions.entry(of.payment).or_default() += signed;
            }
            Some(_) | None => rows.push((m, signed)),
        }
    }
    for (m, signed) in &mut rows {
        if let Some(reduction) = reductions.remove(&m.recorder_id) {
            *signed += reduction;
        }
    }
    Ok(rows)
}

/// How the excess over the limit is taxed, for the messages about it (the finding
/// `fop.income_limit` and the warning of a receipt): «Сума перевищення оподатковується 15 %». When
/// the excess, or part of it, came in the months of the military service, chekchek does not charge
/// 15 % on it (п. 25 підрозд. 10 розд. XX ПКУ), while the tax authority does (ЗІР, категорія
/// 107.01.01, № 44389): the message names both and the amount that is not charged. `None` if no
/// part of the excess is in the months of the service.
pub fn mobilized_excess_text(st: &LimitState, rates: &YearRates, rate: &str) -> Option<String> {
    if st.mobilized_excess.is_zero() {
        return None;
    }
    let money = module_sdk_ledger::kernel::format_amount_ua;
    let outside = st.taxed_excess - st.mobilized_excess;
    let mut text = String::new();
    if outside.is_positive() {
        text.push_str(&format!(
            "Сума перевищення поза місяцями військової служби {} грн оподатковується {rate}. ",
            money(outside)
        ));
    }
    text.push_str(&format!(
        "Дохід місяців військової служби програма не оподатковує (п. 25 підрозд. 10 розд. XX ПКУ), тому 15 % із суми перевищення {} грн ({} грн) не нараховано. ДПС вважає, що таке перевищення декларують і оподатковують 15 % на загальних умовах і подають заяву про перехід (ЗІР, категорія 107.01.01, № 44389).",
        money(st.mobilized_excess),
        money(YearRates::tax(st.mobilized_excess, rates.rate_excess))
    ));
    Some(text)
}

/// What the verdict on the limit of a year at a date reads ([`limit_facts`]): the state of the
/// limit and the facts that its texts name. The rule `fop.income_limit` (the closing,
/// `integrity.start`) and the review `fop.income_limit_use` share this one reading.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitFacts {
    pub state: LimitState,
    /// A legal entity: the excess is taxed at the double rate (п. 293.5 ПКУ, п. 293.8 пп. 3
    /// абз. 2), not at 15 %.
    pub legal: bool,
    /// How the excess is taxed, in words with the norm («за ставкою 15 % (п. 293.4 ПКУ)»).
    pub rate_text: &'static str,
    /// The tax on the excess at that rate, to the kopeck. `None` if not computed (the rate of the
    /// status is not one of п. 293.3).
    pub excess_tax: Option<Amount>,
    /// The excess in the months of the military service ([`mobilized_excess_text`]).
    pub mobilized: Option<String>,
    /// The last day for the application after the excess: the day set by the norm
    /// `fop.limit_excess_application_day` in the month after the quarter of the excess (п. 293.8
    /// ПКУ). `None` if there is no version of the norm on the day of the excess.
    pub apply_by: Option<Date>,
    /// Whether the transition after the excess is registered: a status from a day after the excess,
    /// up to the day of the transition, that is not the single tax of the same group (a «Податковий
    /// статус» document with the transition, or with the group of the application).
    pub transition_registered: bool,
}

/// The limit facts of the year of `to`, as of `to` ([`LimitFacts`]).
pub fn limit_facts(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    t: &Timeline,
    to: Date,
) -> Result<LimitFacts> {
    let year = Year::of(to);
    let rates = YearRates::load(ctx, year)?;
    let state = limit_state(ctx, org, t, &rates, year, to)?;
    let legal = org_kind(ctx, org)? == OrgKind::Legal;
    let rate_text = crate::registers::fop_income::excess_rate_text(ctx, org)?;
    // Only the excess of the book is income of the single tax payer (п. 292.17, 293.4 ПКУ).
    let over = state.taxed_excess;
    let excess_tax = if legal {
        // The double rate of п. 293.3, from the status on the day of the excess.
        let status = state
            .exceeded_on
            .and_then(|d| t.single_on(d).map(OnDate::into_value))
            .or(t.single_on(to).map(OnDate::into_value));
        match status.and_then(|s| s.rate) {
            Some(ThirdGroupRate::Three) => Some(YearRates::double_tax(over, rates.rate_vat)),
            Some(ThirdGroupRate::Five) => Some(YearRates::double_tax(over, rates.rate_novat)),
            Some(ThirdGroupRate::Two) | None => None,
        }
    } else {
        Some(YearRates::tax(over, rates.rate_excess))
    };
    let mobilized = mobilized_excess_text(&state, &rates, rate_text);
    let apply_by = match (state.exceeded_on, state.transition_on) {
        (Some(on), Some(transition)) => match FOP_LIMIT_EXCESS_APPLICATION_DAY.on(ctx, on)? {
            Some(day) => Some(
                Date::from_ymd_opt(
                    chrono::Datelike::year(&transition),
                    chrono::Datelike::month(&transition),
                    day,
                )
                .ok_or_else(|| {
                    Error::internal(format!(
                        "норма «{}»: числа {day} немає в місяці {}",
                        FOP_LIMIT_EXCESS_APPLICATION_DAY.code(),
                        Period::of(transition).label_ua()
                    ))
                })?,
            ),
            None => None,
        },
        _ => None,
    };
    let transition_registered = match (state.exceeded_on, state.transition_on, state.group) {
        (Some(on), Some(transition), Some(group)) => t.records.iter().any(|s| {
            s.valid_from > on
                && s.valid_from <= transition
                && !(s.is_single() && s.group.map(Group::number) == Some(group))
        }),
        _ => false,
    };
    Ok(LimitFacts {
        state,
        legal,
        rate_text,
        excess_tax,
        mobilized,
        apply_by,
        transition_registered,
    })
}

/// The facts the state of the limit is judged by on a day ([`current_facts`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CurrentFacts {
    pub facts: LimitFacts,
    /// The facts come from the year before the day, read on its last day (this date): its excess is
    /// not followed by a registered transition, and the duty to move does not end on 1 January.
    pub carried_from: Option<Date>,
}

impl CurrentFacts {
    /// The year the facts are of: the year carried from, else the year of `on`.
    pub fn year(&self, on: Date) -> i32 {
        match self.carried_from {
            Some(end) => chrono::Datelike::year(&end),
            None => chrono::Datelike::year(&on),
        }
    }

    /// What the verdict says is wrong. An excess carried over from the year before names that year
    /// («Дохід за 2026 рік …»), because in January «з початку року» would read as the new year.
    pub fn what(&self, v: &LimitVerdict) -> String {
        match self.carried_from {
            Some(end) => v.what_since(&format!("за {} рік", chrono::Datelike::year(&end))),
            None => v.what(),
        }
    }
}

/// The facts of the limit state on `on`: the income of the year of `on` from 1 January, unless the
/// year before has an excess whose transition is not registered and whose application day is known.
/// Such an excess remains the state: the payer must move to the other system from the first day of
/// the month after the quarter of the excess, the application is due by the 20th of the next month
/// (п. 293.8, пп. 298.2.3 ПКУ), and the duty does not end on 1 January (for an excess in the fourth
/// quarter, the application is due in January). The signal «Ліміт доходу» and the review
/// `fop.income_limit_use` of the panel share this one reading.
pub fn current_facts(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    t: &Timeline,
    on: Date,
) -> Result<CurrentFacts> {
    let last_year_end =
        Date::from_ymd_opt(chrono::Datelike::year(&on), 1, 1).and_then(|d| d.pred_opt());
    if let Some(end) = last_year_end {
        let last = limit_facts(ctx, org, t, end)?;
        if last.state.exceeded_on.is_some()
            && last.state.limit.is_some()
            && last.state.group.is_some()
            && !last.transition_registered
            && last.apply_by.is_some()
        {
            return Ok(CurrentFacts {
                facts: last,
                carried_from: Some(end),
            });
        }
    }
    Ok(CurrentFacts {
        facts: limit_facts(ctx, org, t, on)?,
        carried_from: None,
    })
}

/// What the limit of a year says at a date ([`verdict`]).
#[derive(Debug, Clone, PartialEq)]
pub enum LimitVerdict {
    /// The income from 1 January is over the limit and the transition is not registered. This is
    /// not a violation but an event with a deadline (п. 293.8, пп. 298.2.3 ПКУ): a warning until
    /// the application day, after which the core makes it an error.
    Exceeded {
        group: u8,
        limit: Amount,
        income: Amount,
        /// The income over the limit.
        excess: Amount,
        /// Its part that is taxed at the higher rate: the excess of the book of income.
        taxed: Amount,
        /// The income through digital platforms outside the business in `income`.
        platform: Amount,
        exceeded_on: Date,
        /// The first day of the month after the quarter of the excess.
        transition_on: Date,
        apply_by: Option<Date>,
        legal: bool,
        rate_text: &'static str,
        excess_tax: Option<Amount>,
        mobilized: Option<String>,
    },
    /// The share of the limit used reached the setting «Попереджати про наближення до ліміту
    /// доходу».
    Near {
        group: u8,
        limit: Amount,
        income: Amount,
        share: Percent,
        warn_from: Percent,
    },
}

/// The verdict on the limit: an excess not followed by a registered transition, otherwise a share
/// of the limit from `warn_from` up. `None` means nothing to say (no group, no limit, below the
/// share, or the transition is registered). The rule `fop.income_limit` and the review
/// `fop.income_limit_use` share this one condition.
pub fn verdict(f: &LimitFacts, warn_from: Percent) -> Option<LimitVerdict> {
    let st = &f.state;
    let (Some(group), Some(limit), Some(share)) = (st.group, st.limit, st.share_percent()) else {
        return None;
    };
    if f.transition_registered {
        return None;
    }
    if let Some(exceeded_on) = st.exceeded_on {
        return Some(LimitVerdict::Exceeded {
            group,
            limit,
            income: st.income,
            excess: (st.income - limit).max_of(Amount::ZERO),
            taxed: st.taxed_excess,
            platform: st.platform_income,
            exceeded_on,
            transition_on: st
                .transition_on
                .unwrap_or_else(|| calendar::next_quarter_start(exceeded_on)),
            apply_by: f.apply_by,
            legal: f.legal,
            rate_text: f.rate_text,
            excess_tax: f.excess_tax,
            mobilized: f.mobilized.clone(),
        });
    }
    (share >= warn_from).then_some(LimitVerdict::Near {
        group,
        limit,
        income: st.income,
        share,
        warn_from,
    })
}

/// The excess that the income through digital platforms alone makes (п. 292.17 ПКУ).
const PLATFORM_EXCESS: &str = "Ставку 15 % до перевищення не застосовують: його дає дохід через цифрові платформи, отриманий не як підприємець, а він єдиним податком не оподатковується (п. 292.17 ПКУ).";

/// « (з них через цифрові платформи не як підприємець — 300 000,00 грн)»; empty without it.
fn platform_part(platform: Amount) -> String {
    if platform.is_zero() {
        return String::new();
    }
    format!(
        " (з них через цифрові платформи не як підприємець — {} грн)",
        module_sdk_ledger::format::amount(platform)
    )
}

/// A percent with a decimal comma, as the amounts beside it: «98,11».
fn percent_ua(p: Percent) -> String {
    // The scale of the value as computed: the share has two decimals (83,10), a setting none (80).
    p.value().to_string().replace('.', ",")
}

/// A date of a text: «20.01.2027».
fn day_ua(d: Date) -> String {
    d.format("%d.%m.%Y").to_string()
}

impl LimitVerdict {
    /// What is wrong.
    pub fn what(&self) -> String {
        self.what_since("з початку року")
    }

    /// What is wrong, the income named by `since` («з початку року», «за 2026 рік»).
    fn what_since(&self, since: &str) -> String {
        let money = module_sdk_ledger::format::amount;
        match self {
            LimitVerdict::Exceeded {
                group,
                limit,
                income,
                excess,
                platform,
                exceeded_on,
                ..
            } => format!(
                "Дохід {since} {} грн{} перевищив ліміт групи {group} {} грн {} на {} грн",
                money(*income),
                platform_part(*platform),
                money(*limit),
                day_ua(*exceeded_on),
                money(*excess)
            ),
            LimitVerdict::Near {
                group,
                limit,
                income,
                share,
                ..
            } => format!(
                "Використано {} % ліміту доходу групи {group}: {} грн з {} грн, залишок {} грн",
                percent_ua(*share),
                money(*income),
                money(*limit),
                money(*limit - *income)
            ),
        }
    }

    /// Why: the consequences by the law.
    pub fn why(&self) -> String {
        match self {
            LimitVerdict::Exceeded {
                group,
                taxed,
                transition_on,
                rate_text,
                excess_tax,
                mobilized,
                ..
            } => {
                let taxed = match (mobilized, excess_tax) {
                    (None, _) if taxed.is_zero() => PLATFORM_EXCESS.to_string(),
                    // The excess in the months of the service is not charged (п. 25 підрозд. 10
                    // розд. XX ПКУ); the text names the position of ДПС.
                    (Some(t), _) => t.clone(),
                    (None, Some(tax)) => format!(
                        "Сума перевищення {} грн оподатковується {rate_text}: {} грн.",
                        module_sdk_ledger::format::amount(*taxed),
                        module_sdk_ledger::format::amount(*tax)
                    ),
                    (None, None) => format!(
                        "Сума перевищення {} грн оподатковується {rate_text}.",
                        module_sdk_ledger::format::amount(*taxed)
                    ),
                };
                // Under пп. 298.2.3 ПКУ group 3 moves to the other taxes (пп. 3); groups 1 and 2
                // move to the general system unless they apply for a higher group (пп. 1).
                let (advice, norm) = if *group == 3 {
                    (
                        "перейти на загальну систему оподаткування",
                        "пп. 3 пп. 298.2.3 ПКУ",
                    )
                } else {
                    (
                        "перейти до вищої групи (за заявою) або на загальну систему",
                        "пп. 1 пп. 298.2.3 ПКУ",
                    )
                };
                format!(
                    "{taxed} З {} ви зобов'язані {advice} ({norm})",
                    day_ua(*transition_on)
                )
            }
            LimitVerdict::Near {
                share, warn_from, ..
            } => format!(
                "Наростаючий дохід з початку року — {} % граничного обсягу групи (п. 291.4 ПКУ); попередження — з {} % (налаштування «{}»)",
                percent_ua(*share),
                percent_ua(*warn_from),
                setting_name()
            ),
        }
    }

    /// What to do, by group: groups 1 and 2 may apply for a higher group or leave the simplified
    /// system; group 3 (a FOP or a legal entity) has no group to change to, only the transition to
    /// the other taxes.
    pub fn fix(&self) -> String {
        match self {
            LimitVerdict::Exceeded {
                group,
                transition_on,
                apply_by,
                ..
            } => {
                let by = apply_by
                    .map(|d| format!("Не пізніше {} подайте", day_ua(d)))
                    .unwrap_or_else(|| "Подайте".to_string());
                let t = day_ua(*transition_on);
                match group {
                    1 | 2 => {
                        let to = if *group == 1 {
                            "групи 2 чи 3"
                        } else {
                            "групи 3"
                        };
                        format!(
                            "{by} заяву про перехід до {to} або про відмову від спрощеної системи оподаткування (п. 293.8 ПКУ); без заяви з {t} — загальна система (пп. 1 пп. 298.2.3 ПКУ). Оформіть документ «Податковий статус» з {t}"
                        )
                    }
                    _ => format!(
                        "{by} заяву про відмову від спрощеної системи оподаткування (п. 293.8 ПКУ) і оформіть документ «Податковий статус» з переходом на загальну систему з {t}"
                    ),
                }
            }
            LimitVerdict::Near { .. } => {
                "Сплануйте надходження або перехід до іншої групи з наступного кварталу".to_string()
            }
        }
    }

    /// The last day it is a warning: the application day of an excess.
    pub fn deadline(&self) -> Option<Date> {
        match self {
            LimitVerdict::Exceeded { apply_by, .. } => *apply_by,
            LimitVerdict::Near { .. } => None,
        }
    }

    /// The size: the excess, or the income near the limit.
    pub fn magnitude(&self) -> Amount {
        match self {
            LimitVerdict::Exceeded { excess, .. } => *excess,
            LimitVerdict::Near { income, .. } => *income,
        }
    }
}

/// The name of the warning setting as the accountant sees it in the settings, without its unit
/// («Попереджати про наближення до ліміту доходу»).
fn setting_name() -> &'static str {
    let label = INCOME_LIMIT_WARNING_PERCENT.def().label;
    match label.split_once(", %") {
        Some((name, _)) => name,
        None => label,
    }
}

/// Warnings for a posted receipt of money that is income in the book. Either the income from 1
/// January exceeds the limit of the group, so the excess is taxed at 15 % (a legal entity at the
/// double rate, п. 293.4, 293.5 ПКУ) and the transition is mandatory from the next quarter
/// (пп. 298.2.3 ПКУ); or the limit is used up to the share set by
/// `fop.income_limit_document_warning_percent` (90 % by default). The extension
/// `crate::extensions::money_receipts::IncomeLimitWarning` shows them with the receipt on money
/// receipts (bank and cash, the `Cap::MoneyReceipt` capabilities).
pub fn receipt_warnings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let mut w = Vec::new();
    if !doc.is_posted() {
        return Ok(w);
    }
    // A record of the income through digital platforms is outside the book, but it is in the limit.
    let mut income_here = doc.doc_type == IncomeEntry::CODE
        && IncomeEntryHeader::read(&doc.header)?.kind == IncomeEntryKind::PlatformLimit;
    for m in income::income_rows(ctx, &doc.org, doc.date, doc.date)? {
        income_here |= m.recorder_id == doc.id && income::signed_income(&m)?.is_positive();
    }
    if !income_here {
        return Ok(w);
    }
    let t = Timeline::load(ctx, &doc.org)?;
    let year = Year::of(doc.date);
    let rates = YearRates::load(ctx, year)?;
    let st = limit_state(ctx, &doc.org, &t, &rates, year, doc.date)?;
    let (Some(limit), Some(g)) = (st.limit, st.group) else {
        return Ok(w);
    };
    let money = module_sdk_ledger::kernel::format_amount_ua;
    let warn_from = INCOME_LIMIT_DOCUMENT_WARNING_PERCENT.get_in_check(ctx)?;
    if st.income > limit
        && let Some(text) = mobilized_excess_text(&st, &rates, "за ставкою 15 % (п. 293.4 ПКУ)")
    {
        let transition = st
            .transition_on
            .map(|d| {
                format!(
                    " З {} — обов'язковий перехід (пп. 3 пп. 298.2.3 ПКУ)",
                    d.format("%d.%m.%Y")
                )
            })
            // saturate: a structure of ids, dates and texts always serializes
            .unwrap_or_default();
        w.push(Notice::new(
            FopNotice::IncomeLimitExceeded,
            format!(
                "Дохід з початку року {} грн перевищує ліміт групи {g} {} грн на {} грн. {text}{transition}",
                money(st.income),
                money(limit),
                money(st.income - limit)
            ),
        )
        .at("amount"));
    } else if st.income > limit {
        let taxed = if st.taxed_excess.is_zero() {
            "ставка 15 % до перевищення не застосовується, бо його дає дохід через цифрові платформи, отриманий не як підприємець (п. 292.17 ПКУ)".to_string()
        } else {
            let rate = crate::registers::fop_income::excess_rate_text(ctx, &doc.org)?;
            if st.platform_income.is_zero() {
                format!("сума перевищення оподатковується {rate}")
            } else {
                format!(
                    "{} грн перевищення за книгою доходів оподатковується {rate}",
                    money(st.taxed_excess)
                )
            }
        };
        let transition = st
            .transition_on
            .map(|d| {
                format!(
                    "; з {} — обов'язковий перехід (пп. 298.2.3 ПКУ)",
                    d.format("%d.%m.%Y")
                )
            })
            // saturate: a structure of ids, dates and texts always serializes
            .unwrap_or_default();
        w.push(Notice::new(
            FopNotice::IncomeLimitExceeded,
            format!(
                "Дохід з початку року {} грн перевищує ліміт групи {g} {} грн на {} грн: {taxed}{transition}",
                money(st.income),
                money(limit),
                money(st.income - limit)
            ),
        )
        .at("amount"));
    } else if st.share_percent().is_some_and(|s| s >= warn_from) {
        w.push(Notice::new(
            FopNotice::IncomeLimitNear,
            format!(
                "Використано {} % ліміту доходу групи {g}: до перевищення лишилося {} грн (п. 291.4 ПКУ)",
                // saturate: a blank share shows 0
                st.share.unwrap_or_default().to_string().replace('.', ","),
                money(limit - st.income)
            ),
        )
        .at("amount"));
    }
    Ok(w)
}
