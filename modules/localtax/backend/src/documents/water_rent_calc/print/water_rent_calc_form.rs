//! «Розрахунок рентної плати за спеціальне використання води» — the print form of
//! `localtax.water_rent_calc`: a primary document with the mandatory details of ст. 9 Закону
//! № 996-XIV and the lines of додаток 5 до J0800108 with the entries of the document.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{FieldSet, Ref};

use crate::documents::water_rent_calc::calc::{water_calc, water_pricing};
use crate::documents::water_rent_calc::{WATER_DOC, WaterRentHeader};
use crate::domain::units::CubicMeters;
use crate::domain::water::{WaterCalc, WaterCoefficient};
use crate::model::catalogs::water_source::PermitKind;
use crate::model::catalogs::{WaterSource, WaterSourceData, WaterSourceDataDraft};
use crate::print::common::{CalcFormData, TEMPLATE, entries, quarter_text, signatures};

pub const WATER_FORM: &str = "localtax.water_rent_calc_form";

pub struct WaterForm;

impl PrintForm for WaterForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(WATER_FORM, "Розрахунок рентної плати за воду")
            .document(WATER_DOC)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal("розрахунок друкується з документа"));
        };
        let title = "Розрахунок рентної плати за спеціальне використання води";
        let org = ctx.organization(&doc.org, doc.date)?;
        let header = WaterRentHeader::read_draft(&doc.header).strict()?;
        let source = match header.water_source.map(|r: Ref<WaterSource>| r.id()) {
            Some(id) => ctx.catalog_item(&id)?,
            None => {
                return Err(Error::field(
                    WaterRentHeader::F.water_source.name(),
                    "Не вказано водний об'єкт",
                ));
            }
        };
        let card = source.data_draft::<WaterSourceData>().strict()?;
        let Some(calc) = water_calc(ctx, doc)? else {
            let reason = match water_pricing(ctx, &source, doc.date)? {
                Err(reason) => reason,
                Ok(_) => "немає даних для розрахунку".to_string(),
            };
            return Err(Error::business(format!(
                "Розрахунок не надрукувати: {reason}"
            )));
        };

        let data = CalcFormData {
            frame: Frame::document(ctx, doc, title),
            org,
            title,
            number: doc.number.clone(),
            date: format::date_long(doc.date),
            subtitle: format!(
                "{} (ПКУ ст. 255; додаток 5 до декларації J0800108)",
                quarter_text(doc)
            ),
            info: vec![
                ["Водний об'єкт".into(), source.name.clone()],
                permit(&card),
                [
                    "Забрано води за квартал".into(),
                    // saturate: a draft without its volume prints zero, as the form shows it
                    cubic_meters(header.volume.unwrap_or_default()),
                ],
            ],
            lines: lines(&card, &calc).to_json(),
            totals: vec![
                [
                    "У межах ліміту (витрати)".into(),
                    format::amount(calc.within_amount),
                ],
                ["Понад ліміт".into(), format::amount(calc.over_amount)],
                ["Усього за квартал".into(), format::amount(calc.amount)],
            ],
            words: words::words_uah(calc.amount),
            notes: vec![
                "Рентна плата в межах ліміту — у складі витрат, понад ліміт — з прибутку, що залишається в розпорядженні (пп. 255.11.20 ПКУ)".into(),
            ],
            entries: entries(ctx, doc)?,
            signatures: signatures(ctx, doc)?,
        };
        data::source(TEMPLATE, &data, data::document_file_name(title, doc))
    }
}

fn cubic_meters(v: CubicMeters) -> String {
    format!("{} м³", format::decimal(v.value().decimal(), 0, 3))
}

/// The kind, the number and the date of the permit.
fn permit(card: &WaterSourceDataDraft) -> [String; 2] {
    let kind = match card.permit_kind {
        Some(PermitKind::IntegratedEnvironmental) => "Інтегрований довкіллєвий дозвіл",
        Some(PermitKind::SpecialWaterUse) | None => "Дозвіл на спеціальне водокористування",
    };
    // saturate: a card without the number or the date of the permit prints them blank, to be
    // filled in by hand
    let number = card.permit_number.as_deref().unwrap_or_default();
    // saturate: as the number above
    let date = card.permit_date.map(format::date).unwrap_or_default();
    [kind.into(), format!("№ {number} від {date}")]
}

/// The lines of додаток 5: рядки 6–13.
fn lines(card: &WaterSourceDataDraft, calc: &WaterCalc) -> Table {
    let limit = match calc.limit {
        Some(limit) => cubic_meters(limit),
        None => "не встановлено".into(),
    };
    let coefficient = |which: WaterCoefficient| match calc.pricing.coefficient {
        Some((applied, value)) if applied == which => format::decimal(value.decimal(), 0, 3),
        Some(_) | None => String::new(),
    };
    let over_limit = if calc.over.is_zero() {
        String::new()
    } else {
        format::decimal(calc.multiplier.decimal(), 0, 2)
    };

    let mut table = Table::new(vec![
        Col::center("Рядок"),
        Col::text("Показник", 3),
        Col::number("Значення"),
    ])
    .numbers();
    let mut line = |number: &str, label: &str, value: String| {
        table.row(vec![number.to_string(), label.to_string(), value]);
    };
    // saturate: a card without the code prints it blank, to be filled in by hand
    let water_body = card.water_body_code.clone().unwrap_or_default();
    line("6", "Код водного об'єкта (додаток 16)", water_body);
    line("7", "Установлений річний ліміт використання води", limit);
    line("8", "Обсяг з початку року", cubic_meters(calc.cumulative));
    line("8.1", "у межах ліміту", cubic_meters(calc.within));
    line("8.2", "понад ліміт", cubic_meters(calc.over));
    line(
        "9",
        "Ставка рентної плати, грн (ст. 255 ПКУ)",
        format::decimal(calc.pricing.rate.value().decimal(), 2, 4),
    );
    line(
        "10.1",
        "Коефіцієнт для ТЕС з прямоточною системою (п. 255.6 ПКУ)",
        coefficient(WaterCoefficient::Thermal),
    );
    line(
        "10.2",
        "Коефіцієнт для житлово-комунальних підприємств (п. 255.7 ПКУ)",
        coefficient(WaterCoefficient::Housing),
    );
    line(
        "10.3",
        "Без засобів вимірювальної техніки (пп. 255.11.10 ПКУ)",
        coefficient(WaterCoefficient::NoMeter),
    );
    line(
        "10.4",
        "Коефіцієнт понад ліміт (пп. 255.11.13 ПКУ)",
        over_limit,
    );
    line(
        "V",
        "Одиниця ставки, м³ (примітка 16 до додатка 5)",
        calc.pricing.divisor.to_string(),
    );
    line(
        "11",
        "Рентна плата з початку року",
        format::amount(calc.cumulative_amount),
    );
    line(
        "12",
        "Рентна плата за попередній період",
        format::amount(calc.previous_amount),
    );
    line("13", "Рентна плата за квартал", format::amount(calc.amount));

    table.fit_width(data::PORTRAIT_WIDTH_MM);
    table
}
