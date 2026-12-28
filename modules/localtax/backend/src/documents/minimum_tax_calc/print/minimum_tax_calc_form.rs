//! «Розрахунок мінімального податкового зобов'язання» — the print form of
//! `localtax.minimum_tax_calc`: an accounting record with the mandatory details of ст. 9 Закону
//! № 996-XIV, the plots by the графи of the annex МПЗ-З and the taxes that reduce the liability.

use module_sdk_ledger::ports::PlotTenure;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::TypedRow;
use serde::Serialize;

use crate::documents::minimum_tax_calc::{
    MINIMUM_TAX_DOC, MinimumTaxHeader, MinimumTaxPlotLine, MinimumTaxTables, year_of,
};
use crate::print::common::signatures;

pub const MINIMUM_TAX_FORM: &str = "localtax.minimum_tax_calc_form";

const TEMPLATE: &str = include_str!("../../../../templates/minimum_tax_calc.typ");

const TITLE: &str = "Розрахунок мінімального податкового зобов'язання";

#[derive(Serialize)]
struct FormData {
    frame: Frame,
    org: module_sdk_ledger::Party,
    title: &'static str,
    number: String,
    date: String,
    subtitle: String,
    info: Vec<[String; 2]>,
    plots: Value,
    paid: Value,
    totals: Vec<[String; 2]>,
    words: String,
    notes: Vec<String>,
    signatures: Vec<module_sdk_ledger::print::data::Signature>,
}

pub struct MinimumTaxForm;

impl PrintForm for MinimumTaxForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(MINIMUM_TAX_FORM, TITLE)
            .document(MINIMUM_TAX_DOC)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal("розрахунок друкується з документа"));
        };

        let h = MinimumTaxHeader::F;
        let share = doc.header.read(h.agricultural_share)?;
        let difference = doc.header.read(h.mpz_difference)?;
        let amount = |v: Option<Amount>| match v {
            Some(v) => format::amount(v),
            None => "не визначено".to_string(),
        };
        let increase = difference.map(|d| d.max_of(Amount::ZERO));

        let data = FormData {
            frame: Frame::document(ctx, doc, TITLE).landscape(true),
            org: ctx.organization(&doc.org, doc.date)?,
            title: TITLE,
            number: doc.number.clone(),
            date: format::date_long(doc.date),
            subtitle: format!("за {} рік (ПКУ ст. 38-1, п. 141.9, ст. 297-1)", year_of(doc)?),
            info: share
                .map(|share| {
                    [
                        "Частка сільськогосподарського товаровиробництва".to_string(),
                        share.format_ua(),
                    ]
                })
                .into_iter()
                .collect(),
            plots: plots(ctx, doc)?,
            paid: paid(doc)?,
            totals: vec![
                [
                    "Загальне мінімальне податкове зобов'язання".into(),
                    amount(doc.header.read(h.mpz_total)?),
                ],
                [
                    "Враховано сплачених податків".into(),
                    amount(doc.header.read(h.counted_taxes)?),
                ],
                ["Різниця".into(), amount(difference)],
                ["Збільшення податку в річній декларації".into(), amount(increase)],
            ],
            // A draft without the share has no difference to spell out.
            words: match increase {
                Some(sum) => words::words_uah(sum),
                None => String::new(),
            },
            notes: vec![
                "Додатна різниця збільшує податок на прибуток або єдиний податок у річній декларації (пп. 141.9.5, п. 297-1.7 ПКУ)".into(),
            ],
            signatures: signatures(ctx, doc)?,
        };
        data::source(TEMPLATE, &data, data::document_file_name(TITLE, doc))
    }
}

/// An amount, blank when there is none.
fn amount_cell(sum: Option<Amount>) -> String {
    match sum {
        Some(sum) => format::amount(sum),
        None => String::new(),
    }
}

/// The plots by the графи of the annex МПЗ-З.
fn plots(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Value> {
    let mut t = Table::new(vec![
        Col::text("Ділянка", 3),
        Col::text("Кадастровий номер", 2),
        Col::center("Право"),
        Col::number("Площа, га"),
        Col::number("Рілля, га"),
        Col::number("НГО, грн"),
        Col::number("К"),
        Col::number("Міс."),
        Col::number("За формулою"),
        Col::number("Мінімум"),
        Col::number("МПЗ, грн"),
    ])
    .numbers();
    for line in doc.table(MinimumTaxTables::F.plots)? {
        let MinimumTaxPlotLine {
            plot,
            cadastral_number,
            plot_tenure,
            area_ha,
            arable_ha,
            ngo,
            arable_ngo_per_ha,
            mpz_coefficient,
            months,
            by_formula,
            floor_arable,
            floor_other,
            mpz,
        } = line;
        let valuation = match (ngo, arable_ngo_per_ha) {
            (Some(ngo), _) => format::amount(ngo),
            (None, Some(per_ha)) => {
                format!(
                    "{} за 1 га",
                    format::decimal(per_ha.value().decimal(), 2, 2)
                )
            }
            (None, None) => String::new(),
        };
        t.row(vec![
            ctx.catalog_item(&plot.id())?.name,
            // Blank for a plot without a cadastral number.
            cadastral_number.into_iter().collect(),
            match plot_tenure {
                PlotTenure::Owned | PlotTenure::Leased => plot_tenure.label().to_lowercase(),
            },
            format::decimal(area_ha.value().decimal(), 4, 4),
            format::decimal(arable_ha.value().decimal(), 4, 4),
            valuation,
            format::decimal(mpz_coefficient.decimal(), 2, 3),
            months.to_string(),
            format::amount(by_formula),
            // Blank when the formula gives no less than the floor.
            amount_cell(floor_arable.or(floor_other)),
            format::amount(mpz),
        ]);
    }
    t.fit_width(data::LANDSCAPE_WIDTH_MM);
    Ok(t.to_json())
}

/// The taxes of the year.
fn paid(doc: &Document) -> Result<Value> {
    let mut t = Table::new(vec![
        Col::text("Сплачені податки", 4),
        Col::number("Сплачено за рік, грн"),
        Col::number("Враховано, грн"),
    ])
    .numbers();
    for line in doc.table(MinimumTaxTables::F.paid_taxes)? {
        let tax = match line.paid_in_second_group.filter(|part| !part.is_zero()) {
            Some(part) => format!(
                "{} (у т. ч. за групою 2 — {})",
                line.tax.label(),
                format::amount(part)
            ),
            None => line.tax.label().to_string(),
        };
        t.row(vec![
            tax,
            format::amount(line.paid),
            // Blank in a draft without the share.
            amount_cell(line.counted),
        ]);
    }
    t.fit_width(data::LANDSCAPE_WIDTH_MM);
    Ok(t.to_json())
}
