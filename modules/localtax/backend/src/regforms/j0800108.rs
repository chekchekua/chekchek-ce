//! J0800108 «Податкова декларація з рентної плати» (квартальна) з додатком 5 J0810508 «Розрахунок з
//! рентної плати за спеціальне використання води» (наказ Мінфіну від 07.09.2023 № 487): filed where
//! the payer is registered for tax (п. 257.3.4 ПКУ), with an annex for every water source, that is
//! a water body code of a permit (примітка 9 до додатка 5).

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::InYear;
use module_sdk_ledger::xml::PayerKind;
use module_sdk_ledger::xml::PreviousForm;
use module_sdk_ledger::xml::forms::{
    Dec0, Dec1, Dec2, Fixed, Int, J0800108, J0800108Required, J0810508, J0810508Required,
};
use module_sdk_ledger::xml::registry;
use module_sdk_ledger::xml::{Check, FillRequest, Filled, FormData, FormPackage};

use module_sdk_ledger::typed::{FieldSet, Kind, Ref, TypedRow};

use super::cells;
use super::common::{self, nonzero, quarter_docs};
use super::quarter_correction::{
    AnnexCorrection, CorrectionTotals, QuarterCorrection, Same, corrected_heading,
};
use crate::documents::water_rent_calc::calc::water_calc;
use crate::documents::water_rent_calc::{WaterRentCalc, WaterRentHeader, WaterRentHeaderDraft};
use crate::domain::units::CubicMeters;
use crate::domain::water::WaterCoefficient;
use crate::model::catalogs::{WaterSource, WaterSourceData, WaterSourceDataDraft};
use crate::model::norms;
use crate::model::objects::Community;

pub const FORM: &str = "J0800108";
pub const ANNEX_WATER: &str = "J0810508";

pub fn package() -> FormPackage {
    let package = FormPackage::new(FORM)
        .own_calendar()
        .for_payer(PayerKind::of_code(FORM))
        .norm("наказ Мінфіну від 07.09.2023 № 487; ПКУ ст. 255, 257")
        .periods(&[InYear::Quarter])
        .valid_from(module_sdk_ledger::kernel::period!(2024, 3))
        .annex(ANNEX_WATER)
        .check(Check::new(
            "R044G3 = sum(J0810508.R013G3)",
            "Рядок 4.4 = сума рядків 13 додатків 5",
        ));
    cells::j0800108::describe(package)
}

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(package(), fill));
}

/// The codes of додаток 5 (J0810508) that the card of each water source of the quarter must have:
/// the place code by КАТОТТГ (`HKATOTTG1`) and the water body code by додаток 16 (`R06G3S`), both
/// required XSD elements (наказ Мінфіну від 07.09.2023 № 487). Without them the annex is refused
/// before the XML is built (1001 with the card's field) rather than filed invalid. The community
/// (`HKATOTTG`, рядок 3) is «код територіальної громади…, на території якої знаходиться водний
/// об'єкт» (примітка 6 до додатка 5): the one of the card, and the payer's own only when the water
/// source is where the payer is registered.
fn missing_codes(ctx: &ReadCtx<'_>, req: &FillRequest, docs: &[Document]) -> Result<()> {
    let f = WaterSourceData::F;
    let mut errors = Vec::new();
    for source in ctx.catalog_items(WaterSource::CODE, Some(&req.org))? {
        let this = Some(Ref::<WaterSource>::new(source.id));
        let mut used = false;
        for d in docs {
            if WaterRentHeader::read_draft(&d.header)
                .strict()?
                .water_source
                == this
            {
                used = true;
                break;
            }
        }
        if !used {
            continue;
        }
        let s = source.data_draft::<WaterSourceData>().strict()?;
        if s.katottg.is_none() {
            errors.push(FieldError::new(
                format!("waterSource.{}", f.katottg.name()),
                format!(
                    "У картці водного об'єкта «{}» не вказано код АТО за КАТОТТГ (місце водного об'єкта): без нього додаток 5 до декларації з рентної плати не сформувати",
                    source.name
                ),
            ));
        }
        if let Some(place) = &s.katottg
            && s.community.is_none()
            && place.as_str() != req.taxpayer.katottg
        {
            errors.push(FieldError::new(
                format!("waterSource.{}", f.community.name()),
                format!(
                    "У картці водного об'єкта «{}» не вказано територіальну громаду, на території якої він розташований, а місце об'єкта — не за місцем реєстрації платника: без громади рядок 3 додатка 5 до декларації з рентної плати не заповнити",
                    source.name
                ),
            ));
        }
        if s.water_body_code
            .as_deref()
            .is_none_or(|c| c.trim().is_empty())
        {
            errors.push(FieldError::new(
                format!("waterSource.{}", f.water_body_code.name()),
                format!(
                    "У картці водного об'єкта «{}» не вказано код водного об'єкта (за додатком 16 до декларації): без нього додаток 5 до декларації з рентної плати не сформувати",
                    source.name
                ),
            ));
        }
    }
    Error::check(errors)
}

fn fill(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let to = req.period.last_day();
    let from = Period::of(to).quarter_start().first_day();
    let docs = quarter_docs::<WaterRentCalc>(ctx, &req.org, from, to)?;
    missing_codes(ctx, req, &docs)?;

    let mut annexes = Vec::new();
    let mut total = Amount::ZERO;
    let mut correction = QuarterCorrection::of(ctx, req)?;
    let mut corrected = CorrectionTotals::default();
    for source in ctx.catalog_items(WaterSource::CODE, Some(&req.org))? {
        let Some(doc) = last_calculation(&docs, Ref::new(source.id))? else {
            continue;
        };
        let header = WaterRentHeader::read_draft(&doc.header).strict()?;
        let card = source.data_draft::<WaterSourceData>().strict()?;
        let number = common::next_annex_number(&annexes)?;
        let community = community_code(ctx, req, &card)?;
        let mut annex = new_annex(req, number, &card, community)?;
        fill_permit(&mut annex, &card);
        fill_volumes(&mut annex, ctx, doc, &header)?;
        let rent = match header.amount {
            Some(rent) => rent,
            None => Amount::ZERO,
        };
        total += rent;
        fill_rent(&mut annex, &header);
        let same = Same {
            codes: &[
                ("HKATOTTG1", annex.HKATOTTG1.as_str()),
                ("R06G3S", annex.R06G3S.as_str()),
            ],
            rows: None,
        };
        let lines = correction.compare(ANNEX_WATER, number, &same, "R013G3", rent)?;
        corrected += fill_correction(&mut annex, req, lines);
        annexes.push(FormData::from(annex).with_doc_count(number));
    }
    // A water source of the filed return without rent in the quarter now: the rent is zero.
    for (filed, lines) in correction.dropped(ANNEX_WATER, "R013G3")? {
        let number = common::next_annex_number(&annexes)?;
        let mut annex = dropped_annex(req, number, filed)?;
        corrected += fill_correction(&mut annex, req, lines);
        annexes.push(FormData::from(annex).with_doc_count(number));
    }
    if annexes.is_empty() {
        // No special water use in the quarter: the declaration is not filed for it.
        return Err(Error::field(
            "period",
            format!(
                "Немає проведених розрахунків рентної плати за воду за {}: спершу проведіть «Розрахунок рентної плати за воду»",
                req.period.label()
            ),
        ));
    }

    let mut main = J0800108::new(J0800108Required {
        HNUM: Int::from(req.sequence),
    });
    main.R04G3 = nonzero(total);
    main.R044G3 = nonzero(total);
    main.R0441G3 = nonzero(corrected.difference);
    main.R0442G3 = nonzero(corrected.fine);
    main.R05G5 = Some(Int::from(annexes.len()));
    corrected_heading!(main, HNUMREG, req);
    let mut filled = Filled::new(main);
    if let Some(notice) = common::no_number_notice(req) {
        filled = filled.notice(notice);
    }
    for annex in annexes {
        filled = filled.annex(annex);
    }
    Ok(filled)
}

/// The last calculation of the quarter for the water source: its figures are cumulative.
fn last_calculation(docs: &[Document], source: Ref<WaterSource>) -> Result<Option<&Document>> {
    for doc in docs.iter().rev() {
        if doc.header.read(WaterRentHeader::F.water_source)? == Some(source) {
            return Ok(Some(doc));
        }
    }
    Ok(None)
}

/// Рядок 3: the code of the community where the water source is (примітка 6 до додатка 5).
/// [`missing_codes`] refused a source outside the payer's place without its community.
fn community_code(
    ctx: &ReadCtx<'_>,
    req: &FillRequest,
    card: &WaterSourceDataDraft,
) -> Result<Option<String>> {
    Ok(match card.community {
        Some(community) => Some(Community::load(ctx, &community.id())?.katottg.to_string()),
        None => Some(req.taxpayer.katottg.clone()).filter(|code| !code.is_empty()),
    })
}

/// An empty annex 5 with its number and the codes of the community, the place and the water body.
fn new_annex(
    req: &FillRequest,
    number: u32,
    card: &WaterSourceDataDraft,
    community: Option<String>,
) -> Result<J0810508> {
    // `missing_codes` refused a card without them above
    let (Some(place), Some(water_body)) = (card.katottg, filled_text(&card.water_body_code)) else {
        return Err(Error::internal("коди водного об'єкта не перевірено"));
    };
    let mut annex = J0810508::new(J0810508Required {
        HNY: Int::from(req.sequence),
        HNUM: Int::from(number),
        HKATOTTG1: place.as_str().to_string(),
        R06G3S: water_body,
    });
    annex.HKATOTTG = community;
    Ok(annex)
}

/// Рядки 14–16 and the heading of the correction (п. 50.1 ПКУ; примітки 18, 19 до додатка 5).
/// Returns the annex's part of рядки 4.4.1, 4.4.2 of the return.
fn fill_correction(
    annex: &mut J0810508,
    req: &FillRequest,
    lines: AnnexCorrection,
) -> CorrectionTotals {
    // The number is a text in the schema of the annex and a whole number in that of the main form.
    let number = req
        .corrected_number()
        .and(req.corrected_receipt.as_deref())
        .map(|n| n.trim().to_string());
    corrected_heading!(annex, HNUMREG = number, req);
    annex.R014G3 = lines.filed;
    annex.R0141G3 = lines.increase;
    annex.R0142G3 = lines.decrease;
    annex.R015G3 = lines.share;
    annex.R016G3 = lines.fine;
    lines.totals
}

/// The annex of a water source that has no rent in the quarter any more: the codes of the filed
/// annex and no volumes.
fn dropped_annex(req: &FillRequest, number: u32, filed: &PreviousForm) -> Result<J0810508> {
    let (Some(place), Some(water_body)) = (filed.text("HKATOTTG1"), filed.text("R06G3S")) else {
        return Err(Error::internal(
            "попередня декларація: додаток без кодів водного об'єкта",
        ));
    };
    let mut annex = J0810508::new(J0810508Required {
        HNY: Int::from(req.sequence),
        HNUM: Int::from(number),
        HKATOTTG1: place.to_string(),
        R06G3S: water_body.to_string(),
    });
    annex.HKATOTTG = filed.text("HKATOTTG").map(str::to_string);
    Ok(annex)
}

/// Рядки 4–4.2: the permit for special water use.
fn fill_permit(annex: &mut J0810508, card: &WaterSourceDataDraft) {
    annex.R04G2S = filled_text(&card.permit_issuer);
    annex.R04G3S = filled_text(&card.permit_number);
    annex.R041G3D = card.permit_date;
    annex.R042G3 = card.permit_years.map(Int::from);
}

/// A text of the card without the spaces around it; a blank one is not written.
fn filled_text(text: &Option<String>) -> Option<String> {
    let text = text.as_deref()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Рядки 7–11, графа 2: the limit, the volumes, the rate and the coefficients.
fn fill_volumes(
    annex: &mut J0810508,
    ctx: &ReadCtx<'_>,
    doc: &Document,
    header: &WaterRentHeaderDraft,
) -> Result<()> {
    let calc = water_calc(ctx, doc)?;
    let limit = calc.as_ref().and_then(|c| c.limit);
    annex.R07G3 = limit.map(volume).transpose()?;
    let nonzero_volume =
        |v: Option<CubicMeters>| v.filter(|v| !v.is_zero()).map(volume).transpose();
    annex.R08G3 = nonzero_volume(header.cumulative_volume)?;
    annex.R081G3 = nonzero_volume(header.within_limit)?;
    annex.R082G3 = nonzero_volume(header.over_limit)?;

    // The form's rate is DGdecimal2: грн за V м³, to the kopeck.
    annex.R09G3 = header
        .rate
        .map(|rate| Dec2::from(Amount::new(rate.value().decimal())));
    if let Some((coefficient, value)) = calc.as_ref().and_then(|c| c.pricing.coefficient) {
        fill_coefficient(annex, coefficient, value)?;
    }
    if header.over_limit.is_some_and(|v| !v.is_zero()) {
        // р. 10.4: п'ятикратний розмір понад ліміт (пп. 255.11.13 ПКУ)
        let mult = norms::WATER_OVERLIMIT_MULT.get(ctx, doc.date)?.decimal();
        annex.R0104G3 = Some(Dec0::exact(mult).ok_or_else(|| {
            Error::business(format!(
                "Кратність рентної плати понад ліміт {mult} — не ціле число: виправте норму законодавства"
            ))
        })?);
    }
    // In р. 11, V is the unit of the rate (примітка 16 до додатка 5: 100; 1 for beverages;
    // 10 000 for fish farming).
    annex.R011G2 = calc.as_ref().map(|c| Dec0::from(c.pricing.divisor));
    Ok(())
}

/// A volume as the document keeps it, in м³ to the litre (`DGdecimal3`).
fn volume(volume: CubicMeters) -> Result<Fixed<3>> {
    let v = volume.value().decimal();
    Fixed::<3>::exact(v).ok_or_else(|| {
        Error::business(format!(
            "Обсяг води {v} м³ має більше 3 знаків після коми: додаток 5 приймає м³ з 3 знаками"
        ))
    })
}

/// Рядки 10.1–10.3: the one coefficient that applies (п. 255.6, 255.7, пп. 255.11.10 ПКУ).
fn fill_coefficient(
    annex: &mut J0810508,
    coefficient: WaterCoefficient,
    value: Exact,
) -> Result<()> {
    let value = value.decimal();
    match coefficient {
        WaterCoefficient::Thermal => annex.R0101G3 = Some(Fixed::<3>::round(value)),
        WaterCoefficient::Housing => {
            annex.R0102G3 = Some(Dec1::exact(value).ok_or_else(|| {
                Error::business(format!(
                    "Коефіцієнт житлово-комунальних підприємств {value} має більше одного знака після коми: виправте норму законодавства"
                ))
            })?);
        }
        WaterCoefficient::NoMeter => {
            annex.R0103G3 = Some(Dec0::exact(value).ok_or_else(|| {
                Error::business(format!(
                    "Кратність рентної плати без засобів вимірювальної техніки {value} — не ціле число: виправте норму законодавства"
                ))
            })?);
        }
    }
    Ok(())
}

/// Рядки 11–13: the rent since the start of the year, for the periods before and for the quarter.
/// A blank amount and a zero are not written.
fn fill_rent(annex: &mut J0810508, header: &WaterRentHeaderDraft) {
    annex.R011G3 = header.cumulative_amount.and_then(nonzero);
    annex.R012G3 = header.previous_amount.and_then(nonzero);
    annex.R013G3 = header.amount.and_then(nonzero);
}
