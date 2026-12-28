//! «Форма ведення обліку товарних запасів» `fop.goods_stock_form` (додаток до Порядку № 496): prints
//! the report `fop.goods_stock` with the data of the entrepreneur and of the place of sale
//! (розд. II п. 2).

use module_sdk_ledger::core_catalogs::address_text;
use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
    format,
};
use module_sdk_ledger::typed::{Kind, Ref, ReportParams};
use serde::Serialize;

use super::super::{GoodsStock, GoodsStockParams, TITLE};
use crate::print::common::payer;

pub(crate) const TEMPLATE: &str = include_str!("../../../../templates/goods_stock.typ");

/// Code of the form.
pub const GOODS_STOCK_FORM: &str = "fop.goods_stock_form";

/// The data for the template.
#[derive(Serialize)]
pub(crate) struct FormPrint {
    pub(crate) frame: Value,
    pub(crate) title: &'static str,
    pub(crate) subtitle: String,
    pub(crate) info: Vec<Value>,
    pub(crate) lines: Value,
    pub(crate) signatures: Vec<Value>,
}

/// Registers the form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.print_form(GoodsStockForm);
}

/// «Форма ведення обліку товарних запасів».
pub struct GoodsStockForm;

impl PrintForm for GoodsStockForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(GOODS_STOCK_FORM, TITLE)
            .report(GoodsStock::CODE)
            .default_form()
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Report { params, result, .. } = input else {
            return Err(Error::internal(
                "«Форма ведення обліку товарних запасів» друкується зі звіту",
            ));
        };
        let p = GoodsStockParams::from_params(params)?;
        let (_, to) = p.period.range()?;
        let (name, info) = details(ctx, &p.period.org(), to, p.warehouse)?;

        let subtitle = result.subtitle.clone();
        let mut frame = data::report_frame(TITLE, &subtitle, true);
        frame["landscape"] = json!(true);
        let data = serde_json::to_value(FormPrint {
            frame,
            title: TITLE,
            subtitle,
            info,
            lines: table(result).to_json(),
            signatures: vec![data::signature("Фізична особа — підприємець", "", &name)],
        })?;
        Ok(PrintSource::new(TEMPLATE, data, TITLE.to_string()))
    }
}

/// The signatory and the data of the entrepreneur and of the place of sale (розд. II п. 2).
pub(crate) fn details(
    ctx: &PrintCtx<'_>,
    org: &Id,
    on: Date,
    warehouse: Option<Ref<Warehouse>>,
) -> Result<(SignatoryName, Vec<Value>)> {
    let (name, mut info) = payer(ctx, org, on)?;
    // The tax office is not a requisite of this form.
    info.truncate(3);
    info.push(json!([
        "Місце продажу (господарський об'єкт), місце зберігання",
        match warehouse {
            Some(w) => place(ctx, &w.id())?,
            None => "усі місця продажу і зберігання".to_string(),
        }
    ]));
    Ok((name, info))
}

/// The name and the address of a place of sale.
fn place(ctx: &PrintCtx<'_>, id: &Id) -> Result<String> {
    let card = ctx.catalog_item_of(Warehouse::CODE, id)?;
    let address = address_text(&card.data, "address");
    Ok(if address.is_empty() {
        card.name
    } else {
        format!("{}, {address}", card.name)
    })
}

/// Графи 1–9 (додаток до Порядку № 496).
pub(crate) fn columns() -> Table {
    Table::new(vec![
        Col::short("№ з/п"),
        Col::short("Дата запису"),
        Col::text("Вид первинного документа", 2),
        Col::short("Дата первинного документа"),
        Col::short("Номер первинного документа"),
        Col::text(
            // form-text: графа 6 of the додаток до Порядку № 496 names either code
            "Найменування постачальника або отримувача, РНОКПП або код за ЄДРПОУ",
            2,
        ),
        Col::number("Загальна вартість товару, що надійшов, грн"),
        Col::number("Загальна вартість товару, що вибув, грн"),
        Col::text("Примітки", 1),
    ])
    .numbers()
}

fn table(result: &ReportResult) -> Table {
    let mut t = columns();
    for row in &result.rows {
        t.row(result.columns.iter().map(|c| cell(row, &c.key)).collect());
    }
    t.fit_width(data::LANDSCAPE_WIDTH_MM);
    t
}

fn cell(row: &ReportRow, key: &str) -> String {
    match row.cells.get(key) {
        Some(Value::String(s)) if matches!(key, "received" | "issued") => s
            .parse::<Amount>()
            .map(format::amount_or_blank)
            .unwrap_or_else(|_| s.clone()),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    }
}
