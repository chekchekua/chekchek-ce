//! «Розрахунок екологічного податку» `localtax.eco_tax_calc` calculates for a quarter the tax on
//! the emissions of a stationary source, `Σ Мі × Нпі` separately for every pollutant (п. 249.2
//! ПКУ), with CO₂ taxed only above 500 т a year from 01.01.2019 (п. 240.7, 242.4 ПКУ); the
//! discharges into water bodies `Σ Мі × Нпі × Кос` (п. 249.5); the placement of waste
//! `Σ Нпі × Мі × Кт × Ко` (п. 249.6); and, for the sources of ionizing radiation of the other
//! payers, 10 % of the cost (п. 249.7). The entries are Dt the expense Ct 641 by tax (`eco_tax`,
//! `eco_tax_co2`, `eco_tax_discharge`, `eco_tax_waste`, `eco_tax_radioactive`). The print form is
//! in `print/`.

use chrono::Datelike;
use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Ref, TypedRow,
};

use super::common::{check_quarter_date, earlier_in_year};
use crate::domain::eco::{self, Co2Year};
use crate::domain::units::{PerTonne, Tonnes, int};
use crate::model::MODULE;
use crate::model::accounts;
use crate::model::catalogs::pollutant::{Medium, is_co2, medium_of, pollutant_rate};
use crate::model::catalogs::{
    EmissionSource, EmissionSourceData, Pollutant, WasteKind, WasteKindData,
};
use crate::model::eco_rates::{
    DISCHARGE_LAKE_COEFFICIENT, DISCHARGE_RATE_SHARE, RADIATION_SOURCE_SHARE, RATES_BEFORE_2014,
    WASTE_DUMP_COEFFICIENT, WASTE_FAR_COEFFICIENT, WASTE_NEAR_COEFFICIENT, WASTE_RATES,
};
use crate::model::expense::Expense;
use crate::model::norms;
use crate::model::norms::Rated;
use crate::model::taxes::{LocalTax, TaxExpense};
use crate::rules::notices::LocaltaxNotice;
use module_sdk_ledger::kernel::{Exact, Rounding};

pub mod print {
    pub mod eco_tax_calc_form;
}

module_sdk_ledger::document_kind!(
    /// «Розрахунок екологічного податку».
    pub EcoTaxCalc = "localtax.eco_tax_calc"
);
module_sdk_ledger::typed_document!(EcoTaxCalc => header = EcoTaxHeader, tables = EcoTaxTables, totals = EcoTaxTotals);

pub const ECO_DOC: &str = EcoTaxCalc::CODE;

/// The header of the calculation.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct EcoTaxHeader {
    #[field(label = "Стаціонарне джерело")]
    pub source: Ref<EmissionSource>,
    /// «Адреса витрат» of the tax: the account (92 by default), the item of expenses (blank means
    /// the item of the tax), the division and the types of the organization.
    #[field(
        label = "Рахунок витрат",
        default_value(module_sdk_ledger::meta::address_default(accounts::DEFAULT_EXPENSE.code())),
        meta = |f| crate::model::catalogs::common::expense_address(f, "Порожньо — стаття екологічного податку")
    )]
    pub expense: Option<CostAddress>,
}

/// A pollutant emitted in the quarter.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct EmissionLine {
    #[field(label = "Забруднююча речовина")]
    pub pollutant: Ref<Pollutant>,
    #[field(label = "Обсяг, т")]
    pub volume: Tonnes,
    #[field(label = "Ставка, грн/т", read_only, skip_on_tab)]
    pub rate: Option<PerTonne>,
    #[field(label = "Сума податку", read_only, skip_on_tab)]
    pub amount: Option<Amount>,
}

/// A pollutant discharged into a water body in the quarter (ст. 245 ПКУ).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DischargeLine {
    #[field(label = "Стаціонарне джерело")]
    pub source: Ref<EmissionSource>,
    #[field(label = "Забруднююча речовина")]
    pub pollutant: Ref<Pollutant>,
    #[field(label = "Обсяг, т")]
    pub volume: Tonnes,
    #[field(label = "Ставка, грн/т", read_only, skip_on_tab)]
    pub rate: Option<PerTonne>,
    #[field(
        label = "Кос",
        read_only,
        skip_on_tab,
        hint = "1,5 — скид у ставки й озера (п. 245.4 ПКУ), інакше 1"
    )]
    pub pond_coefficient: Option<Exact>,
    #[field(label = "Сума податку", read_only, skip_on_tab)]
    pub amount: Option<Amount>,
}

/// Waste placed in the quarter (ст. 246 ПКУ).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct WasteLine {
    #[field(label = "Місце розміщення")]
    pub site: Ref<EmissionSource>,
    #[field(label = "Вид відходів")]
    pub waste_kind: Ref<WasteKind>,
    #[field(
        label = "Кількість, т (шт.)",
        hint = "Тонни; для видів п. 246.1 ПКУ (лампи, обладнання з ртуттю) — штуки"
    )]
    pub quantity: Exact,
    #[field(label = "Ставка, грн", read_only, skip_on_tab)]
    pub rate: Option<Exact>,
    #[field(
        label = "Кт × Ко",
        read_only,
        skip_on_tab,
        hint = "Кт: 3 — у межах населеного пункту або ближче 3 км, 1 — далі (п. 246.5 ПКУ); Ко: 3 — звалище без повного виключення забруднення (п. 246.4)"
    )]
    pub place_coefficient: Option<Exact>,
    #[field(label = "Сума податку", read_only, skip_on_tab)]
    pub amount: Option<Amount>,
}

/// A source of ionizing radiation of another payer (п. 249.7 абз. останній ПКУ).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct RadiationLine {
    #[field(label = "Найменування")]
    pub name: String,
    #[field(label = "Дата придбання")]
    pub acquired_on: Date,
    #[field(label = "Вартість без ПДВ")]
    pub cost_without_vat: Amount,
    #[field(
        label = "Договір повернення виробникові",
        hint = "Укладено до кінця кварталу придбання договір повернення відпрацьованого джерела виробникові за межі України — не платник (пп. 240.3.1 ПКУ)"
    )]
    pub return_contract: bool,
    #[field(label = "Сума податку", read_only, skip_on_tab)]
    pub amount: Option<Amount>,
}

/// The table parts of the calculation.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct EcoTaxTables {
    #[table(label = "Викиди за квартал")]
    pub emissions: Vec<EmissionLine>,
    #[table(label = "Скиди у водні об'єкти")]
    pub discharges: Vec<DischargeLine>,
    #[table(label = "Розміщення відходів")]
    pub waste_placement: Vec<WasteLine>,
    #[table(label = "Джерела іонізуючого випромінювання")]
    pub radiation_sources: Vec<RadiationLine>,
}

/// The totals of the calculation (`recalc`).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct EcoTaxTotals {
    /// The main total: its label is the caption of the total of the generic print form.
    #[field(label = "Сума екологічного податку", default)]
    pub total: Amount,
}

/// The document with its print form and its invariants.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(EcoTaxDoc)
        .print(print::eco_tax_calc_form::EcoForm)
        .typed::<EcoTaxCalc>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<EcoTaxCalc>(),
        Placement::new(MODULE, "documents", 10),
    ));
}

/// The invariants of «Розрахунок екологічного податку» on its structure
/// (`module_sdk_ledger::typed::DocInvariants`): the date of the quarter, the volume and the rate of
/// every pollutant on the date. The pipeline runs them on posting together with the generic checks
/// and reports every error at once (1001).
impl DocInvariants for EcoTaxCalc {
    type Reading = DocDraft<EcoTaxCalc>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let date = doc.doc.date;
        check_quarter_date(&doc.doc, errors);
        check_emissions(ctx, &doc.tables.emissions, date, errors)?;
        check_discharges(ctx, &doc.tables.discharges, date, errors)?;
        check_waste(ctx, &doc.tables.waste_placement, date, errors)?;
        check_radiation(&doc.tables.radiation_sources, date, errors);
        Ok(())
    }
}

// The texts of the errors name the tables «Викиди», «Скиди», not by their labels («Викиди за
// квартал»): the paths of the rows are written by the checks, not by `TableId::row_error`.

/// «Викиди»: the volume of every row, and a substance of the air with a rate on the date.
fn check_emissions(
    ctx: &dyn module_sdk_ledger::PostingReads,
    rows: &[EmissionLineDraft],
    date: chrono::NaiveDate,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = EmissionLine::F;
    let table = EcoTaxTables::F.emissions.name();
    for (i, row) in rows.iter().enumerate() {
        let number = i + 1;
        if !row.volume.is_some_and(|v| v.is_positive()) {
            errors.push(FieldError::new(
                format!("{table}[{i}].{}", f.volume.name()),
                format!("Викиди, рядок {number}: обсяг має бути більшим за нуль"),
            ));
        }
        let Some(pollutant) = card_of(ctx, row.pollutant)? else {
            continue;
        };
        let problem = if medium_of(&pollutant)? == Medium::Water {
            format!(
                "Викиди, рядок {number}: речовина «{}» — речовина скидів у водні об'єкти: внесіть її в таблицю «Скиди»",
                pollutant.name
            )
        } else if let Rated::Missing(reason) = pollutant_rate(ctx, &pollutant, date)? {
            format!("Викиди, рядок {number}: {reason}")
        } else {
            continue;
        };
        errors.push(FieldError::new(
            format!("{table}[{i}].{}", f.pollutant.name()),
            problem,
        ));
    }
    Ok(())
}

/// «Скиди»: the volume of every row, and a substance of the water with a rate on the date.
fn check_discharges(
    ctx: &dyn module_sdk_ledger::PostingReads,
    rows: &[DischargeLineDraft],
    date: chrono::NaiveDate,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = DischargeLine::F;
    let table = EcoTaxTables::F.discharges.name();
    for (i, row) in rows.iter().enumerate() {
        let number = i + 1;
        if !row.volume.is_some_and(|v| v.is_positive()) {
            errors.push(FieldError::new(
                format!("{table}[{i}].{}", f.volume.name()),
                format!("Скиди, рядок {number}: обсяг має бути більшим за нуль"),
            ));
        }
        let Some(pollutant) = card_of(ctx, row.pollutant)? else {
            continue;
        };
        let problem = if medium_of(&pollutant)? != Medium::Water || is_co2(&pollutant)? {
            format!(
                "Скиди, рядок {number}: речовина «{}» — речовина викидів в атмосферне повітря: для скидів у картці речовини оберіть «Скиди у водні об'єкти»",
                pollutant.name
            )
        } else if let Rated::Missing(reason) = pollutant_rate(ctx, &pollutant, date)? {
            format!("Скиди, рядок {number}: {reason}")
        } else {
            continue;
        };
        errors.push(FieldError::new(
            format!("{table}[{i}].{}", f.pollutant.name()),
            problem,
        ));
    }
    Ok(())
}

/// «Відходи»: the quantity of every row and a rate of its kind of waste on the date.
fn check_waste(
    ctx: &dyn module_sdk_ledger::PostingReads,
    rows: &[WasteLineDraft],
    date: chrono::NaiveDate,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = WasteLine::F;
    let table = EcoTaxTables::F.waste_placement.name();
    for (i, row) in rows.iter().enumerate() {
        let number = i + 1;
        let positive = row
            .quantity
            .is_some_and(|q| q.decimal().is_sign_positive() && !q.is_zero());
        if !positive {
            errors.push(FieldError::new(
                format!("{table}[{i}].{}", f.quantity.name()),
                format!("Відходи, рядок {number}: кількість має бути більшою за нуль"),
            ));
        }
        if let Some(kind) = card_of(ctx, row.waste_kind)?
            && let Rated::Missing(reason) = waste_rate(ctx, &kind, date)?
        {
            errors.push(FieldError::new(
                format!("{table}[{i}].{}", f.waste_kind.name()),
                format!("Відходи, рядок {number}: {reason}"),
            ));
        }
    }
    Ok(())
}

/// «Джерела випромінювання»: the cost of every source, bought in the quarter of the calculation.
fn check_radiation(
    rows: &[RadiationLineDraft],
    date: chrono::NaiveDate,
    errors: &mut Vec<FieldError>,
) {
    let f = RadiationLine::F;
    let table = EcoTaxTables::F.radiation_sources.name();
    let quarter = Period::of(date).quarter_start().first_day();
    for (i, row) in rows.iter().enumerate() {
        let number = i + 1;
        if !row.cost_without_vat.is_some_and(|c| c.is_positive()) {
            errors.push(FieldError::new(
                format!("{table}[{i}].{}", f.cost_without_vat.name()),
                format!(
                    "Джерела випромінювання, рядок {number}: вартість без ПДВ має бути більшою за нуль"
                ),
            ));
        }
        // п. 249.7: the cost is determined as of the date of purchase, so the tax belongs to the
        // quarter of purchase.
        if let Some(on) = row.acquired_on
            && (on < quarter || on > date)
        {
            errors.push(FieldError::new(
                format!("{table}[{i}].{}", f.acquired_on.name()),
                format!(
                    "Джерела випромінювання, рядок {number}: джерело придбано {} — податок за нього нараховує розрахунок кварталу придбання (п. 249.7 ПКУ)",
                    module_sdk_ledger::kernel::format_date_ua(on)
                ),
            ));
        }
    }
}

/// The card a row refers to; `None` for a blank reference or a card that is not in the base (the
/// generic check of references reports it).
fn card_of<K>(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    reference: Option<Ref<K>>,
) -> Result<Option<CatalogItem>> {
    match reference {
        Some(r) => ctx.catalog_item_opt(&r.id()),
        None => Ok(None),
    }
}

/// The rate of a kind of waste on a date (п. 246.1–246.3 ПКУ), or the text of what is missing
/// (`Rated::Missing`).
fn waste_rate(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    item: &CatalogItem,
    date: chrono::NaiveDate,
) -> Result<Rated<Exact>> {
    let kind = item.data_draft::<WasteKindData>().strict()?;
    let code = WasteKindData {
        waste_class: kind.waste_class,
        listed_item: kind.listed_item,
    }
    .rate_code();
    // Before 01.01.2014 the list is not in force (`RATES_BEFORE_2014`).
    let Some(rows) = WASTE_RATES.on(ctx, date)? else {
        return Ok(Rated::Missing(RATES_BEFORE_2014.to_string()));
    };
    Ok(match rows.iter().find(|r| r.code == code) {
        Some(r) => Rated::Found(r.rate.exact()),
        None => Rated::Missing(format!(
            "для відходів «{}» немає рядка «{code}» у нормі «{}» на {}",
            item.name,
            WASTE_RATES.code(),
            module_sdk_ledger::kernel::format_date_ua(date)
        )),
    })
}

/// The flags of a source: a pond or a lake, a waste disposal site within a settlement (or closer
/// than 3 km), a dump without the full protection (a source that is not found has none).
#[derive(Debug, Clone, Copy, Default)]
struct SourceFlags {
    pond_or_lake: bool,
    within_settlement: bool,
    dump_without_full_protection: bool,
}

fn source_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: Option<Ref<EmissionSource>>,
) -> Result<SourceFlags> {
    let Some(s) = source else {
        return Ok(SourceFlags::default());
    };
    let Some(item) = ctx.catalog_item_opt(&s.id())? else {
        return Ok(SourceFlags::default());
    };
    let d = item.data_draft::<EmissionSourceData>().strict()?;
    Ok(SourceFlags {
        pond_or_lake: d.pond_or_lake == Some(true),
        within_settlement: d.within_settlement == Some(true),
        dump_without_full_protection: d.dump_without_full_protection == Some(true),
    })
}

/// The amounts of a document by tax, as `fill` wrote them in the rows.
#[derive(Debug, Clone, Copy, Default)]
struct Amounts {
    emissions: Amount,
    co2: Amount,
    discharges: Amount,
    waste: Amount,
    radiation: Amount,
}

pub struct EcoTaxDoc;

/// The emissions of a document as drafts (a blank field is `None`, a malformed one is an error).
fn emissions(doc: &Document) -> Result<Vec<<EmissionLine as FieldSet>::Draft>> {
    doc.table_draft(EcoTaxTables::F.emissions).strict()
}

/// Whether the pollutant of a line is CO₂ (a pollutant that is not found is not).
fn line_is_co2(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    pollutant: Option<Ref<Pollutant>>,
) -> Result<bool> {
    Ok(match pollutant {
        Some(p) => match ctx.catalog_item_opt(&p.id())? {
            Some(i) => is_co2(&i)?,
            None => false,
        },
        None => false,
    })
}

/// CO₂ of the organization in the year before the document, т.
fn co2_before(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Tonnes> {
    let mut sum = Tonnes::ZERO;
    for d in earlier_in_year::<EcoTaxCalc>(ctx, doc)? {
        for row in emissions(&d)? {
            if row.pollutant.is_some() && line_is_co2(ctx, row.pollutant)? {
                // saturate: a blank field of a draft counts as zero, as in the form and in the
                // recalculation
                sum += row.volume.unwrap_or_default();
            }
        }
    }
    Ok(sum)
}

/// The CO₂ of the year with the threshold on the document date.
fn co2_year(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Co2Year> {
    // п. 240.7, 242.4 ПКУ apply from 01.01.2019: before that there is no threshold, and every tonne
    // is taxed.
    let threshold = match norms::ECO_CO2_THRESHOLD.on(ctx, doc.date)? {
        Some(t) => t,
        None => Tonnes::ZERO,
    };
    Ok(Co2Year::new(co2_before(ctx, doc)?, threshold))
}

/// Emissions: Мі × Нпі (п. 249.2); CO₂ is taxed above the threshold of the year (п. 242.4). Returns
/// the sum of the rows.
fn fill_emissions(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    doc: &mut Document,
) -> Result<Amount> {
    let f = EmissionLine::F;
    let date = doc.date;
    let mut co2 = co2_year(ctx, doc)?;
    let mut total = Amount::ZERO;
    let lines = emissions(doc)?;
    let rows = doc.rows_mut(EcoTaxTables::F.emissions.name());
    for (row, line) in rows.iter_mut().zip(lines) {
        // saturate: a blank volume of a draft counts as zero, as in the form
        let volume = line.volume.unwrap_or_default();
        let Some(pollutant) = card_of(ctx, line.pollutant)? else {
            continue;
        };
        let rate = pollutant_rate(ctx, &pollutant, date)?.found();
        row.write_opt(f.rate, rate);
        let amount = match rate {
            None => Amount::ZERO,
            // п. 242.4 ПКУ: the base of the year is reduced by the threshold; the quarter pays for
            // the part above it accumulated since January
            Some(rate) if is_co2(&pollutant)? => co2.taxed(volume, rate),
            Some(rate) => eco::amount(volume, rate),
        };
        row.write(f.amount, amount);
        total += amount;
    }
    Ok(total)
}

/// The figures of a row of discharges or waste: the rate, the coefficient and the amount. A row
/// without its rate or quantity has no amount yet (a draft).
struct Priced<R> {
    rate: Option<R>,
    coefficient: Exact,
    amount: Option<Amount>,
}

/// Discharges: Мі × Нпі × Кос (п. 249.5; Кос = 1,5 for ponds and lakes, п. 245.4). Returns the sum
/// of the rows.
fn fill_discharges(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    doc: &mut Document,
) -> Result<Amount> {
    let f = DischargeLine::F;
    let date = doc.date;
    let lines = doc.table_draft(EcoTaxTables::F.discharges).strict()?;
    let lake = DISCHARGE_LAKE_COEFFICIENT.get(ctx, date)?;
    // п. 37 підрозд. 5 розд. XX ПКУ: for the liabilities of 2022–2024 the rates of п. 245.1, 245.2
    // are taken at 30 / 60 / 90 %. The reduced rate keeps its kopecks, because the formula of
    // п. 249.5 takes «Нпі — ставки податку в поточному році за тонну … у гривнях з копійками»
    // (369,52 × 30 % = 110,856 → 110,86; the appendix form of наказ № 715 is unverified).
    let share = DISCHARGE_RATE_SHARE.on(ctx, date)?;

    let mut priced = Vec::new();
    for line in lines {
        let source = source_of(ctx, line.source)?;
        let full_rate = match card_of(ctx, line.pollutant)? {
            Some(pollutant) => pollutant_rate(ctx, &pollutant, date)?.found(),
            None => None,
        };
        let rate = match share {
            Some(part) => {
                full_rate.map(|r| PerTonne::new((r.value() * part).round(Rounding::Kopeck).exact()))
            }
            None => full_rate,
        };
        let coefficient = if source.pond_or_lake { lake } else { int(1) };
        let amount = match (rate, line.volume) {
            (Some(rate), Some(volume)) => {
                Some((rate.of(volume) * coefficient).round(Rounding::Kopeck))
            }
            (None, _) | (_, None) => None,
        };
        priced.push(Priced {
            rate,
            coefficient,
            amount,
        });
    }

    let mut total = Amount::ZERO;
    let rows = doc.rows_mut(EcoTaxTables::F.discharges.name());
    for (row, figures) in rows.iter_mut().zip(priced) {
        row.write_opt(f.rate, figures.rate);
        row.write(f.pond_coefficient, figures.coefficient);
        row.write_opt(f.amount, figures.amount);
        if let Some(amount) = figures.amount {
            total += amount;
        }
    }
    Ok(total)
}

/// Відходи: Нпі × Мі × Кт × Ко (п. 249.6). Returns the sum of the rows.
fn fill_waste(ctx: &dyn module_sdk_ledger::InteractiveReads, doc: &mut Document) -> Result<Amount> {
    let f = WasteLine::F;
    let date = doc.date;
    let lines = doc.table_draft(EcoTaxTables::F.waste_placement).strict()?;
    let near = WASTE_NEAR_COEFFICIENT.get(ctx, date)?;
    let far = WASTE_FAR_COEFFICIENT.get(ctx, date)?;
    let dump = WASTE_DUMP_COEFFICIENT.get(ctx, date)?;

    let mut priced = Vec::new();
    for line in lines {
        let site = source_of(ctx, line.site)?;
        let rate = match card_of(ctx, line.waste_kind)? {
            Some(kind) => waste_rate(ctx, &kind, date)?.found(),
            None => None,
        };
        let place = if site.within_settlement { near } else { far };
        let protection = if site.dump_without_full_protection {
            dump
        } else {
            int(1)
        };
        let coefficient = place * protection;
        let amount = match (rate, line.quantity) {
            (Some(rate), Some(quantity)) => {
                Some((rate * quantity * coefficient).round(Rounding::Kopeck))
            }
            (None, _) | (_, None) => None,
        };
        priced.push(Priced {
            rate,
            coefficient,
            amount,
        });
    }

    let mut total = Amount::ZERO;
    let rows = doc.rows_mut(EcoTaxTables::F.waste_placement.name());
    for (row, figures) in rows.iter_mut().zip(priced) {
        row.write_opt(f.rate, figures.rate);
        row.write(f.place_coefficient, figures.coefficient);
        row.write_opt(f.amount, figures.amount);
        if let Some(amount) = figures.amount {
            total += amount;
        }
    }
    Ok(total)
}

/// Sources of ionizing radiation: 10 % of the cost without VAT (п. 249.7). With a contract for
/// returning the source to the manufacturer the organization is not a payer (пп. 240.3.1). Returns
/// the sum of the rows.
fn fill_radiation(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    doc: &mut Document,
) -> Result<Amount> {
    let f = RadiationLine::F;
    let lines = doc
        .table_draft(EcoTaxTables::F.radiation_sources)
        .strict()?;
    let share = RADIATION_SOURCE_SHARE.get(ctx, doc.date)?;

    let mut total = Amount::ZERO;
    let rows = doc.rows_mut(EcoTaxTables::F.radiation_sources.name());
    for (row, line) in rows.iter_mut().zip(lines) {
        let amount = match (line.return_contract, line.cost_without_vat) {
            (Some(true), _) => Some(Amount::ZERO),
            (_, Some(cost)) => Some(cost.percent(share, Rounding::Kopeck)),
            (_, None) => None,
        };
        row.write_opt(f.amount, amount);
        if let Some(amount) = amount {
            total += amount;
        }
    }
    Ok(total)
}

impl DocumentType for EcoTaxDoc {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            ECO_DOC,
            "Розрахунок екологічного податку",
            "Розрахунки екологічного податку",
        )
        .number_prefix("ЕП-")
        // Posting writes entries and does not move any register.
        .writes_entries()
        .header_of::<EcoTaxHeader>()
        .tables_of::<EcoTaxTables>()
        .totals_of::<EcoTaxTotals>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let total = fill_emissions(ctx, doc)?
            + fill_discharges(ctx, doc)?
            + fill_waste(ctx, doc)?
            + fill_radiation(ctx, doc)?;
        doc.totals.write(EcoTaxTotals::F.total, total);
        Ok(())
    }

    /// The CO₂ of the year adds up the earlier calculations of the year (other documents), so this
    /// warning is given on posting, not in the form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        let f = EmissionLine::F;
        let table = EcoTaxTables::F.emissions.name();
        let mut co2 = co2_year(ctx, doc)?;
        for (i, row) in emissions(doc)?.iter().enumerate() {
            if row.pollutant.is_none() || !line_is_co2(ctx, row.pollutant)? {
                continue;
            }
            // saturate: a blank volume of a draft row counts as none; the check of the row rejects
            // it
            if co2.within(row.volume.unwrap_or_default()) {
                out.notice(
                    Notice::new(
                        LocaltaxNotice::Co2WithinThreshold,
                        format!(
                            "Викиди двоокису вуглецю з початку року — {} т, не більше {} т: екологічний податок за них не сплачується (п. 240.7, 242.4 ПКУ)",
                            co2.accumulated().normalize(),
                            co2.threshold().normalize()
                        ),
                    )
                    .at(format!("{table}[{i}].{}", f.volume.name())),
                );
            }
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let chart = ctx.chart()?;
        let h = EcoTaxHeader::read_draft(&doc.header).strict()?;
        let expense = Expense::of_address(h.expense.as_ref(), None)?;
        let a = amounts(ctx, doc)?;
        let quarter = Period::of(doc.date).quarter();
        let mut set = MovementSet::new();
        for (tax, amount) in [
            (LocalTax::Eco, a.emissions),
            (LocalTax::EcoCo2, a.co2),
            (LocalTax::EcoDischarge, a.discharges),
            (LocalTax::EcoWaste, a.waste),
            (LocalTax::EcoRadioactive, a.radiation),
        ] {
            if amount.is_zero() {
                continue;
            }
            let item = tax.item(ctx)?;
            set.entry(expense.entry(
                ctx,
                &chart,
                TaxExpense::EcoTax,
                &item,
                amount,
                format!(
                    "{} за {quarter} квартал {} р.",
                    tax.label(),
                    doc.date.year()
                ),
            )?);
        }
        Ok(set)
    }
}

/// The amounts of the rows of a document by tax.
fn amounts(ctx: &dyn PostingReads, doc: &Document) -> Result<Amounts> {
    let mut a = Amounts::default();
    for row in emissions(doc)? {
        // saturate: the amount of a row is recalculated from its volume and rate (the check rejects
        // a blank volume); a blank amount adds nothing
        let amount = row.amount.unwrap_or_default();
        if line_is_co2(ctx, row.pollutant)? {
            a.co2 += amount;
        } else {
            a.emissions += amount;
        }
    }
    // A blank amount (of a row that the draft could not calculate) adds nothing.
    a.discharges = doc
        .table_draft(EcoTaxTables::F.discharges)
        .strict()?
        .iter()
        .filter_map(|r| r.amount)
        .sum();
    a.waste = doc
        .table_draft(EcoTaxTables::F.waste_placement)
        .strict()?
        .iter()
        .filter_map(|r| r.amount)
        .sum();
    a.radiation = doc
        .table_draft(EcoTaxTables::F.radiation_sources)
        .strict()?
        .iter()
        .filter_map(|r| r.amount)
        .sum();
    Ok(a)
}
