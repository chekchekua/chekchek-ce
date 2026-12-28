//! «Розрахунок екологічного податку» — the print form of `localtax.eco_tax_calc`: a primary
//! document with the mandatory details of ст. 9 Закону № 996-XIV (назва, дата, підприємство, зміст
//! і обсяг операції з одиницями виміру, посади й підписи відповідальних осіб) and the entries of
//! the document.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{FieldSet, Ref};

use crate::documents::eco_tax_calc::{ECO_DOC, EcoTaxHeader, EcoTaxTables, EcoTaxTotals};
use crate::model::catalogs::{EmissionSource, EmissionSourceData};
use crate::print::common::{CalcFormData, TEMPLATE, entries, quarter_text, signatures};

pub const ECO_FORM: &str = "localtax.eco_tax_calc_form";

pub struct EcoForm;

impl PrintForm for EcoForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ECO_FORM, "Розрахунок екологічного податку")
            .document(ECO_DOC)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal("розрахунок друкується з документа"));
        };
        let title = "Розрахунок екологічного податку";
        let org = ctx.organization(&doc.org, doc.date)?;
        let header = EcoTaxHeader::read_draft(&doc.header).strict()?;
        let source = match header.source.map(|r: Ref<EmissionSource>| r.id()) {
            Some(id) => ctx.catalog_item(&id)?,
            None => {
                return Err(Error::field(
                    EcoTaxHeader::F.source.name(),
                    "Не вказано стаціонарне джерело",
                ));
            }
        };
        let card = source.data_draft::<EmissionSourceData>().strict()?;

        let mut lines = Lines::new();
        lines.emissions(ctx, doc)?;
        lines.discharges(ctx, doc)?;
        lines.waste(ctx, doc)?;
        lines.radiation(doc)?;
        lines.table.fit_width(data::PORTRAIT_WIDTH_MM);

        let total = EcoTaxTotals::read_draft(&doc.totals)
            .strict()?
            .total
            // saturate: a draft without its total prints zero, as the form shows it
            .unwrap_or_default();
        let data = CalcFormData {
            frame: Frame::document(ctx, doc, title),
            org,
            title,
            number: doc.number.clone(),
            date: format::date_long(doc.date),
            subtitle: format!("{} (ПКУ ст. 243–249; форма J0320106)", quarter_text(doc)),
            info: vec![
                ["Стаціонарне джерело".into(), source.name.clone()],
                ["Дозвіл на викиди".into(), blank(card.permit, |p| p)],
                [
                    "Код АТО за КАТОТТГ".into(),
                    blank(card.katottg, |k| k.to_string()),
                ],
            ],
            lines: lines.table.to_json(),
            totals: vec![["Усього податку".into(), format::amount(total)]],
            words: words::words_uah(total),
            notes: lines.notes,
            entries: entries(ctx, doc)?,
            signatures: signatures(ctx, doc)?,
        };
        data::source(TEMPLATE, &data, data::document_file_name(title, doc))
    }
}

/// The rows of the form, numbered through all the tables of the document, and the notes under them.
/// A blank field of a draft prints blank.
struct Lines {
    table: Table,
    count: usize,
    notes: Vec<String>,
}

impl Lines {
    fn new() -> Self {
        let table = Table::new(vec![
            Col::center("№"),
            Col::center("Код речовини"),
            Col::text("Забруднююча речовина", 2),
            Col::number("Обсяг викидів, т"),
            Col::number("Ставка, грн/т"),
            Col::number("Сума податку, грн"),
        ])
        .numbers();
        Lines {
            table,
            count: 0,
            notes: Vec::new(),
        }
    }

    /// Adds a row: the code, the name, the volume, the rate and the amount.
    fn row(&mut self, [code, name, volume, rate, amount]: [String; 5]) {
        self.count += 1;
        self.table.row(vec![
            self.count.to_string(),
            code,
            name,
            volume,
            rate,
            amount,
        ]);
    }

    fn emissions(&mut self, ctx: &PrintCtx<'_>, doc: &Document) -> Result<()> {
        for line in doc.table_draft(EcoTaxTables::F.emissions).strict()? {
            let (code, name) = item_of(ctx, line.pollutant.map(|p| p.id()))?;
            // saturate: a row of a draft not calculated yet prints zeros, as the form shows it
            let volume = line.volume.unwrap_or_default();
            // saturate: the amount of such a row is zero too
            let amount = line.amount.unwrap_or_default();
            self.row([
                code,
                name.clone(),
                format::decimal(volume.value().decimal(), 0, 6),
                blank(line.rate, |r| format::decimal(r.value().decimal(), 2, 2)),
                format::amount(amount),
            ]);
            if amount.is_zero() {
                self.notes.push(format!(
                    "Рядок {}: «{name}» — не оподатковується (викиди двоокису вуглецю не більше 500 т за рік, п. 240.7, 242.4 ПКУ)",
                    self.count
                ));
            }
        }
        Ok(())
    }

    fn discharges(&mut self, ctx: &PrintCtx<'_>, doc: &Document) -> Result<()> {
        for line in doc.table_draft(EcoTaxTables::F.discharges).strict()? {
            let (code, name) = item_of(ctx, line.pollutant.map(|p| p.id()))?;
            let coefficient = blank(line.pond_coefficient, |k| {
                format::decimal(k.decimal(), 0, 2)
            });
            self.row([
                code,
                format!("Скид: {name} (Кос {coefficient})"),
                blank(line.volume, |v| format::decimal(v.value().decimal(), 0, 6)),
                blank(line.rate, |r| format::decimal(r.value().decimal(), 2, 3)),
                blank(line.amount, format::amount),
            ]);
        }
        Ok(())
    }

    fn waste(&mut self, ctx: &PrintCtx<'_>, doc: &Document) -> Result<()> {
        for line in doc.table_draft(EcoTaxTables::F.waste_placement).strict()? {
            let (code, name) = item_of(ctx, line.waste_kind.map(|k| k.id()))?;
            let coefficient = blank(line.place_coefficient, |k| {
                format::decimal(k.decimal(), 0, 2)
            });
            self.row([
                code,
                format!("Відходи: {name} (Кт × Ко {coefficient})"),
                blank(line.quantity, |q| format::decimal(q.decimal(), 0, 6)),
                blank(line.rate, |r| format::decimal(r.decimal(), 2, 2)),
                blank(line.amount, format::amount),
            ]);
        }
        Ok(())
    }

    fn radiation(&mut self, doc: &Document) -> Result<()> {
        for line in doc
            .table_draft(EcoTaxTables::F.radiation_sources)
            .strict()?
        {
            self.row([
                String::new(),
                format!(
                    "Джерело іонізуючого випромінювання: {}, придбано {} (п. 249.7 ПКУ)",
                    blank(line.name, |n| n),
                    blank(line.acquired_on, format::date)
                ),
                blank(line.cost_without_vat, format::amount),
                String::new(),
                blank(line.amount, format::amount),
            ]);
        }
        Ok(())
    }
}

/// A field of a draft row as text: blank when it is not filled.
fn blank<T>(v: Option<T>, show: impl FnOnce(T) -> String) -> String {
    match v {
        Some(x) => show(x),
        None => String::new(),
    }
}

/// The code and the name of a catalog item of a row (blank without one).
fn item_of(ctx: &PrintCtx<'_>, id: Option<Id>) -> Result<(String, String)> {
    Ok(match id {
        Some(id) => {
            let item = ctx.catalog_item(&id)?;
            (item.code, item.name)
        }
        None => (String::new(), String::new()),
    })
}
