//! The single tax payer's part of the core document «Податковий статус» (the capability
//! `TAX_STATUS`): the rate for groups 1–2 set by the local council and its decision, the exemptions
//! from ЄСВ за себе, the military service, the territories of combat actions, and the kinds of
//! activity under the simplified system. Posting projects the status with this part into the
//! module's register `fop.tax_status` (its timeline, [`Timeline`]) from the same document, so the
//! document is the only source. A transition that registers a ФОП as a VAT payer fills in the ІПН
//! of the ФОП (the card sync in [`crate::documents::fop_tax_status`]).

use chrono::Datelike;
use module_sdk_ledger::extension::{
    Anchor, Checks, Draft, Event, Extension, Moves, Phase, Read, RegisterKey, TargetField,
};
use module_sdk_ledger::kernel::{Percent, Year, format_amount_ua};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::rules::notices::FopNotice;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::tax_profile::status_doc::{
    Group, System, TaxStatusDocs, TaxStatusHeader as CoreHeader, ThirdGroupRate,
};
use module_sdk_ledger::typed::{AnyDocRef, ByCap, DocFields, FieldSet, RegisterRecord};

use crate::documents::fop_tax_status::{KvedLine, TaxStatusHeader, TaxStatusTables};
use crate::domain::group_activity;

use crate::model::rates::{LEGAL_ENTITY_BEFORE_GROUP3, YearRates, legal_entity_before_group3};
use crate::model::status::{CombatRelief, EsvExemption, Timeline};
use crate::queries::opening::RateGap;
use crate::registers::fop_status_marks::StatusMarkRecord;
use crate::registers::fop_tax_status::StatusRecord;

/// The fixed rate is of groups 1–2 only (п. 293.2 ПКУ).
fn of_fixed_group() -> Condition {
    Condition::field_in(CoreHeader::F.group, &[Group::G1.code(), Group::G2.code()])
}

/// The single tax payer's part of «Податковий статус».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct FopStatusPart {
    #[field(
        label = "Ставка ЄП на місяць (груп 1–2), грн",
        hint = "Встановлює місцева рада; не більше 10 % ПМ (група 1) або 20 % МЗП (група 2) на 1 січня. Кілька видів діяльності чи громад — вкажіть найвищу зі ставок (п. 293.6, 293.7 ПКУ)",
        facet = "Ставка за рішенням місцевої ради",
        visible_when(of_fixed_group()),
        default
    )]
    pub fixed_rate: Amount,
    /// The percent wins over the amount ([`crate::model::status::CouncilRate`]).
    #[field(
        label = "Ставка за рішенням ради, %",
        hint = "Відсоток прожиткового мінімуму (група 1, до 10 %) або мінімальної зарплати (група 2, до 20 %) на 1 січня. Якщо його вказано, програма рахує суму ставки сама — щороку за новим мінімумом. Кілька видів діяльності чи громад — вкажіть найвищий відсоток (п. 293.6, 293.7 ПКУ)",
        facet = "Ставка за рішенням місцевої ради",
        visible_when(of_fixed_group())
    )]
    pub council_rate_percent: Option<Percent>,
    #[field(
        label = "Рішення місцевої ради (номер і дата)",
        facet = "Ставка за рішенням місцевої ради",
        visible_when(of_fixed_group())
    )]
    pub local_council_decision: Option<String>,
    #[field(
        label = "Звільнення від ЄСВ за себе",
        default_value(json!(EsvExemption::NotExempt.code())),
        facet = "Пільги і звільнення",
        // A legal entity pays no ЄСВ for itself.
        meta = |f: module_sdk_ledger::meta::FieldMeta| f.applies(crate::model::visibility::for_fop())
    )]
    pub esv_exempt: Option<EsvExemption>,
    #[field(
        label = "Звільнення від ЄСВ з",
        facet = "Пільги і звільнення",
        meta = |f: module_sdk_ledger::meta::FieldMeta| f.applies(crate::model::visibility::for_fop())
    )]
    pub esv_exempt_from: Option<Date>,
    #[field(
        label = "Звільнення від ЄСВ по",
        facet = "Пільги і звільнення",
        meta = |f: module_sdk_ledger::meta::FieldMeta| f.applies(crate::model::visibility::for_fop())
    )]
    pub esv_exempt_to: Option<Date>,
    #[field(label = "Військова служба з", facet = "Пільги і звільнення")]
    pub mobilized_from: Option<Date>,
    #[field(label = "Військова служба по", facet = "Пільги і звільнення")]
    pub mobilized_to: Option<Date>,
    #[field(
        label = "Територія бойових дій / окупації з",
        facet = "Пільги і звільнення"
    )]
    pub combat_territory_from: Option<Date>,
    #[field(
        label = "Територія бойових дій / окупації по",
        facet = "Пільги і звільнення"
    )]
    pub combat_territory_to: Option<Date>,
    #[field(
        label = "Не сплачується на території бойових дій",
        hint = "Групи 1–2 за ці місяці мають право не сплачувати єдиний податок і військовий збір (п. 11 підрозд. 8, пп. 1.12 п. 16¹ підрозд. 10 розд. XX ПКУ). Місяці, за які ви податок сплачуєте, у період не включайте",
        facet = "Пільги і звільнення"
    )]
    pub combat_relief: Option<CombatRelief>,
}

impl Extension for FopStatusPart {
    type On = ByCap<TaxStatusDocs>;
    type Fields = Self;
    type Tables = TaxStatusTables;
    const ANCHOR: Anchor = Anchor::After(CoreHeader::F.rate.name());
    /// Choosing the martial-law rate outside its window, or the single tax for a legal entity
    /// before it was a payer of the third group, is an error on the core's fields.
    const GUARDS: &'static [TargetField<ByCap<TaxStatusDocs>>] = &[
        TargetField::owner(CoreHeader::F.rate),
        TargetField::owner(CoreHeader::F.system),
    ];
    const MOVES: &'static [RegisterKey] = &[
        RegisterKey::info::<StatusRecord>(),
        RegisterKey::of::<StatusMarkRecord>(),
    ];

    /// The income of the year sums the receipts of the year (other documents): a warning of the
    /// posting, not of the form.
    fn check_books(
        r: &dyn PostingReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        if phase != Phase::Commit {
            return Ok(());
        }
        // The rate of the status that the books start with; a later status has no months before it.
        if let Some(gap) = RateGap::at_start(r, &on.doc.org)?
            && on.doc.date <= gap.start
        {
            out.notice(gap.notice().at(Self::F.fixed_rate.name()));
        }
        limit_warning(r, &on.doc.org, on.doc.date, on.view.group, out)?;
        activities_of_fixed_group(r, on, out)
    }

    fn check(
        r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        let h = &on.view;
        let (date, org) = (on.doc.date, on.doc.org);
        let single = h.system == Some(System::Single);
        match phase {
            Phase::Withdraw | Phase::Edit => return Ok(()),
            Phase::Commit => {}
        }
        // Under пп. 3 п. 291.4 ПКУ a legal entity has been a payer of the third group since Закон
        // № 71-VIII; before that it was in groups 4 and 6, which chekchek does not support.
        if single && legal_entity_before_group3(r, &org, date)? {
            out.error_on(CoreHeader::F.system, LEGAL_ENTITY_BEFORE_GROUP3);
        }
        // п. 9 підрозд. 8 розд. XX ПКУ: the rate of 2 % from 01.04.2022 to 31.07.2023
        if h.rate == Some(ThirdGroupRate::Two)
            && crate::model::rates::FOP_G3_RATE_MARTIAL
                .on(r, date)?
                .is_none()
        {
            out.error_on(
                CoreHeader::F.rate,
                "Ставку 2 % (п. 9 підрозд. 8 розд. XX ПКУ) можна було обрати лише з 01.04.2022 по 31.07.2023: з 01.08.2023 платники повернулися на ставку, яку застосовували до переходу",
            );
        }
        if single && let Some(g) = h.group.filter(|g| g.is_fixed()) {
            let year = YearRates::load(r, Year::of(date))?;
            check_council_rate(&year, g, ext, out);
            check_rate_of_other_group(r, on, ext, (&year, g), out)?;
        }
        if single {
            let rows: Vec<KvedLine> = on.doc.table(TaxStatusTables::F.kveds)?;
            if rows.is_empty() {
                out.error_table(
                    TaxStatusTables::F.kveds,
                    "Вкажіть хоча б один вид діяльності (КВЕД), за яким обрано спрощену систему",
                );
            } else if rows.iter().filter(|r| r.main).count() > 1 {
                out.error_table(
                    TaxStatusTables::F.kveds,
                    "Основним може бути лише один вид діяльності",
                );
            }
        }
        for (a, b, to) in [
            (
                ext.esv_exempt_from,
                ext.esv_exempt_to,
                Self::F.esv_exempt_to,
            ),
            (ext.mobilized_from, ext.mobilized_to, Self::F.mobilized_to),
            (
                ext.combat_territory_from,
                ext.combat_territory_to,
                Self::F.combat_territory_to,
            ),
        ] {
            if let (Some(x), Some(y)) = (a, b)
                && y < x
            {
                out.error(to, "Кінець періоду раніше за початок");
            }
        }
        // Both taxes are a right (п. 11 підрозд. 8, пп. 1.12 п. 16¹ підрозд. 10 розд. XX ПКУ): the
        // payer says which one it uses.
        if single
            && h.group.is_some_and(Group::is_fixed)
            && ext.combat_territory_from.is_some()
            && ext.combat_relief.is_none()
        {
            out.error(
                Self::F.combat_relief,
                "Вкажіть, чого ви не сплачуєте за місяці на території бойових дій: єдиного податку, військового збору чи обох",
            );
        }
        Ok(())
    }

    fn contribute(
        _r: &PostingCtx<'_>,
        on: &Read<Self>,
        ext: &Draft<Self>,
        out: &mut Moves<Self>,
    ) -> Result<()> {
        let h = CoreHeader::read(&on.doc.header)?;
        let record = StatusRecord {
            doc: AnyDocRef(on.doc.id),
            header: TaxStatusHeader::of_parts(&h, ext),
            kveds: on.doc.table(TaxStatusTables::F.kveds)?,
        };
        out.info(crate::registers::info_write(
            &record,
            on.doc.org,
            on.doc.date,
        ))?;
        // Mark the change for the income book calculator, as the book depends on the status.
        out.movement(
            StatusMarkRecord {
                reason: h.reason,
                count: 1,
            }
            .receipt(),
        )?;
        Ok(())
    }

    /// The ІПН of a ФОП registered as a VAT payer.
    fn after(tx: &mut WriteCtx<'_>, on: &Read<Self>, _ext: &Draft<Self>, e: Event) -> Result<()> {
        match e {
            Event::Posted | Event::Unposted | Event::Deleted => {
                crate::documents::fop_tax_status::sync_organization(tx, &on.doc.org)
            }
            Event::Created => Ok(()),
        }
    }
}

/// The rate of `group` in the year `year` that repeats the rate of the other group. The same amount
/// in a new or changed status is an error. A status posted earlier with it is only named: its month
/// is posted again after an update as it is. The same percent is only named too: a council may set
/// it for both groups, and it gives each its own amount.
fn check_rate_of_other_group(
    r: &dyn module_sdk_ledger::BoundedReads,
    on: &Read<FopStatusPart>,
    ext: &Draft<FopStatusPart>,
    (year, group): (&YearRates, Group),
    out: &mut Checks<FopStatusPart>,
) -> Result<()> {
    let f = FopStatusPart::F;
    let Some(from) = rate_of_other_group(r, on, ext, group)? else {
        return Ok(());
    };
    if let Some(percent) = ext.council_rate_percent {
        let text = format!(
            "Відсоток {} — той самий, що в групі {}. Перевірте, чи рада встановила його й для групи {}: за ним ставка — {} грн на місяць (п. 293.2 ПКУ)",
            percent.format_ua(),
            from.number(),
            group.number(),
            format_amount_ua(year.monthly_rate(group, percent)),
        );
        out.notice(
            Notice::new(FopNotice::RateOfOtherGroup, text).at(f.council_rate_percent.name()),
        );
        return Ok(());
    }
    let Some(rate) = ext.fixed_rate else {
        return Ok(());
    };

    let text = format!(
        "Ставка {} грн — ставка групи {}: її перенесено з попереднього статусу. Вкажіть ставку групи {} за рішенням місцевої ради, не більше {} грн (п. 293.2 ПКУ). Якщо рада встановила саме таку, заповніть «Рішення місцевої ради» цієї групи",
        format_amount_ua(rate),
        from.number(),
        group.number(),
        format_amount_ua(year.max_monthly_rate(group))
    );
    if posted_with_this_rate(r, on, ext, group)? {
        out.notice(Notice::new(FopNotice::RateOfOtherGroup, text).at(f.fixed_rate.name()));
    } else {
        out.error(f.fixed_rate, text);
    }
    Ok(())
}

/// Whether the status is already posted with this group and rate: its record in the register is the
/// posted version, while the stored document is already the version being posted.
fn posted_with_this_rate(
    r: &dyn module_sdk_ledger::BoundedReads,
    on: &Read<FopStatusPart>,
    ext: &Draft<FopStatusPart>,
    group: Group,
) -> Result<bool> {
    let timeline = Timeline::load(r, &on.doc.org)?;
    Ok(timeline.records.iter().any(|s| {
        s.doc == on.doc.id
            && s.group == Some(group)
            && s.council_rate
                .is_repeated_by(ext.fixed_rate, ext.council_rate_percent)
    }))
}

/// The other of groups 1–2 whose rate the status of `group` repeats. The council sets the rate of
/// each group on its own (п. 293.2 ПКУ), and a new status starts as a copy of the one in force, so
/// the same amount is the rate nobody changed. The decision of the council entered for the new group
/// confirms it.
fn rate_of_other_group(
    r: &dyn module_sdk_ledger::BoundedReads,
    on: &Read<FopStatusPart>,
    ext: &Draft<FopStatusPart>,
    group: Group,
) -> Result<Option<Group>> {
    let timeline = Timeline::load(r, &on.doc.org)?;
    let last = timeline
        .records
        .iter()
        .rfind(|s| s.valid_from < on.doc.date && s.group.is_some_and(Group::is_fixed));
    let Some((last, from)) = last.and_then(|s| Some((s, s.group?))) else {
        return Ok(None);
    };
    let copied = last
        .council_rate
        .is_repeated_by(ext.fixed_rate, ext.council_rate_percent);
    if from == group || !copied {
        return Ok(None);
    }

    let confirmed =
        ext.local_council_decision.is_some() && ext.local_council_decision != last.council_decision;
    Ok((!confirmed).then_some(from))
}

/// The monthly rate of groups 1–2 (п. 293.2 ПКУ): the percent of the decision of the council or its
/// amount, not over the limit of the year `year` the status begins in. With both, the percent is in
/// force, and another amount is named.
fn check_council_rate(
    year: &YearRates,
    group: Group,
    ext: &Draft<FopStatusPart>,
    out: &mut Checks<FopStatusPart>,
) {
    let f = FopStatusPart::F;
    let max = year.max_monthly_rate(group);
    let over = |rate: Amount| {
        let base = if group == Group::G1 {
            format!("10 % прожиткового мінімуму на 01.01.{}", year.year)
        } else {
            format!("20 % МЗП на 01.01.{}", year.year)
        };
        format!(
            "Ставка {} грн перевищує граничну {} грн ({base}, п. 293.2 ПКУ)",
            format_amount_ua(rate),
            format_amount_ua(max)
        )
    };

    let amount = ext.fixed_rate.filter(|a| a.is_positive());
    let Some(percent) = ext.council_rate_percent else {
        match amount {
            None => {
                out.error(
                    f.fixed_rate,
                    "Вкажіть ставку єдиного податку на місяць, встановлену місцевою радою",
                );
            }
            Some(rate) if rate > max => {
                out.error(f.fixed_rate, over(rate));
            }
            Some(_) => {}
        }
        return;
    };

    let rate = year.monthly_rate(group, percent);
    if !rate.is_positive() {
        out.error(
            f.council_rate_percent,
            "Відсоток за рішенням ради має бути більшим за нуль",
        );
    } else if rate > max {
        out.error(f.council_rate_percent, over(rate));
    } else if let Some(other) = amount.filter(|a| *a != rate) {
        out.notice(
            Notice::new(
                FopNotice::CouncilPercentInForce,
                format!(
                    "Діє відсоток за рішенням ради: {} — це {} грн на місяць у {} році. Суму {} грн програма не застосовує",
                    percent.format_ua(),
                    format_amount_ua(rate),
                    year.year,
                    format_amount_ua(other)
                ),
            )
            .at(f.fixed_rate.name()),
        );
    }
}

/// The activities that the group of the status may not have: group 1 has only retail and household
/// services (пп. 1 п. 291.4, п. 291.7 ПКУ), and some activities are of group 3 only (пп. 2
/// п. 291.4 ПКУ).
fn activities_of_fixed_group(
    r: &dyn PostingReads,
    on: &Read<FopStatusPart>,
    out: &mut Checks<FopStatusPart>,
) -> Result<()> {
    let Some(group) = on.view.group.filter(|g| g.is_fixed()) else {
        return Ok(());
    };
    let rows: Vec<KvedLine> = on.doc.table(TaxStatusTables::F.kveds)?;
    for row in rows {
        let kved = r.catalog_item(&row.kved.id())?;
        let notice = if group == Group::G1 && !group_activity::possible_in_group_1(&kved.code) {
            Notice::new(
                FopNotice::GroupOneActivity,
                format!(
                    "КВЕД {} «{}» не схожий ні на роздрібний продаж на ринку, ні на побутову послугу населенню, а група 1 — лише для них (пп. 1 п. 291.4, п. 291.7 ПКУ)",
                    kved.code, kved.name
                ),
            )
        } else if let Some(what) = group_activity::of_group_3_only(&kved.code) {
            Notice::new(
                FopNotice::GroupThreeOnlyActivity,
                format!(
                    "КВЕД {} «{}» може означати {what}: з такою діяльністю ФОП належить лише до групи 3 (пп. 2 п. 291.4 ПКУ)",
                    kved.code, kved.name
                ),
            )
        } else {
            continue;
        };
        out.notice(notice.at(TaxStatusTables::F.kveds.name()));
    }
    Ok(())
}

/// A transition from the 3rd group to groups 1–2 within a year needs the income since 1 January to
/// be within the limit of the group (п. 291.4), пп. 298.1.5 ПКУ. It is a warning of the posting.
fn limit_warning(
    r: &dyn PostingReads,
    org: &Id,
    date: Date,
    group: Option<Group>,
    out: &mut Checks<FopStatusPart>,
) -> Result<()> {
    let t = Timeline::load(r, org)?;
    // The status in force the day before: the warning of the posting reads the books after the
    // posting is sealed, where the status on `date` is this document itself.
    let (Some(prev), Some(g)) = (
        date.pred_opt()
            .and_then(|d| t.on(d))
            .map(OnDate::into_value),
        group,
    ) else {
        return Ok(());
    };
    if prev.group != Some(Group::G3) || !g.is_fixed() || (date.month() == 1 && date.day() == 1) {
        return Ok(());
    }
    let Some(limit) = YearRates::load(r, Year::of(date))?.limit(g) else {
        return Ok(());
    };
    let jan1 = Year::of(date).first_day();
    let mut income = Amount::ZERO;
    for m in crate::queries::income::income_rows(r, org, jan1, date)? {
        income += crate::queries::income::year_signed_income(&m, Year::of(date))?;
    }
    // The income of the year before the start of the accounting (the opening of a ФОП), if any.
    if let Some(o) = crate::queries::opening::of_year(r, org, Year::of(date))? {
        income += o.income_between(jan1, date);
    }
    if income > limit {
        out.notice(
            Notice::new(
                FopNotice::TransitionOverLimit,
                format!(
                    "Дохід з початку року {} грн перевищує ліміт групи {} {} грн: перехід до неї неможливий (пп. 298.1.5, п. 291.4 ПКУ)",
                    module_sdk_ledger::kernel::format_amount_ua(income),
                    g.number(),
                    module_sdk_ledger::kernel::format_amount_ua(limit)
                ),
            )
            .at(CoreHeader::F.group.name()),
        );
    }
    Ok(())
}
