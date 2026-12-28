//! «Облік товарних запасів» `fop.goods_stock`: the form of the додаток to the Порядок ведення обліку
//! товарних запасів для ФОП (наказ Мінфіну від 03.09.2021 № 496) from the documents of the program,
//! for the whole business or for one place of sale (розд. II п. 1: «також за кожним окремим місцем
//! продажу»).

pub mod print {
    pub mod fop_goods_stock_form;
}

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{PeriodParams, period_subtitle};
use module_sdk_ledger::typed::{
    FieldSet, Ref, ReportParams, ReportRow as TypedRow, ReportRowValues,
};

use super::typed_row;
use crate::model::visibility::for_fop;
use crate::queries::goods_stock::{GoodsRecord, party_text, records};
use crate::queries::goods_stock_sheet::{self, Covers};

/// Registers the report and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.report(GoodsStock);
    m.menu(Menu::place(
        ItemRef::report(GoodsStock::CODE),
        Placement::new("reporting", "regulatory", 31)
            .label("Облік товарних запасів")
            .visible(for_fop()),
    ));
    print::fop_goods_stock_form::register(m);
}

/// The parameters: the period and the place of sale (blank means the whole business).
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct GoodsStockParams {
    #[field(flatten)]
    pub period: PeriodParams,
    #[field(
        label = "Склад",
        hint = "Місце продажу чи зберігання товару. Порожнє — уся діяльність підприємця. Форму ведуть також за кожним місцем продажу окремо"
    )]
    pub warehouse: Option<Ref<Warehouse>>,
}

/// A row of the form: графи 1–9.
#[derive(TypedRow, Debug, Clone, Default, PartialEq)]
struct GoodsStockRow {
    #[column(label = "1. № з/п")]
    number: Option<String>,
    #[column(label = "2. Дата запису")]
    date: Option<String>,
    #[column(label = "3. Вид первинного документа", kind = "text")]
    paper_kind: Option<String>,
    #[column(label = "4. Дата первинного документа")]
    paper_date: Option<String>,
    #[column(label = "5. Номер первинного документа")]
    paper_number: Option<String>,
    #[column(label = "6. Постачальник або отримувач, код", kind = "text")]
    party: Option<String>,
    #[column(label = "7. Вартість товару, що надійшов, грн")]
    received: Option<Amount>,
    #[column(label = "8. Вартість товару, що вибув, грн")]
    issued: Option<Amount>,
    #[column(label = "9. Примітки", kind = "text")]
    note: Option<String>,
}

/// «Облік товарних запасів» of an entrepreneur.
pub struct GoodsStock;

impl GoodsStock {
    /// Report code.
    pub const CODE: &'static str = "fop.goods_stock";
}

/// The title of the form (додаток до Порядку № 496).
pub const TITLE: &str = "Форма ведення обліку товарних запасів";

impl Report for GoodsStock {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(Self::CODE, "Облік товарних запасів")
            .params(GoodsStockParams::field_metas())
            // The records are in the order of the receipts and disposals (розд. II п. 4).
            .sortable(false)
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = GoodsStockParams::from_params(params)?;
        let (from, to) = p.period.range()?;
        let mut subtitle = period_subtitle(from, to);
        if let Some(w) = p.warehouse {
            subtitle.push_str(", ");
            subtitle.push_str(&ctx.names().get(&w.id().to_string()));
        }
        let mut r = ReportResult::new(TITLE, subtitle, GoodsStockRow::columns());
        let (mut received, mut issued) = (Amount::ZERO, Amount::ZERO);
        for record in records(ctx, &p.period.org(), p.warehouse, (from, to))? {
            if let Some(value) = record.received {
                received += value;
            }
            if let Some(value) = record.issued {
                issued += value;
            }
            r.rows.push(row(ctx, &record)?);
        }
        r.totals = totals(received, issued);
        // The form formed for the same period and place keeps its records: a difference asks for a
        // new version.
        let covers = Covers {
            from,
            to,
            place: p.warehouse,
        };
        if let Some(notice) = goods_stock_sheet::changed(ctx, &p.period.org(), &covers)? {
            r.notice(notice);
        }
        Ok(r)
    }
}

fn totals(received: Amount, issued: Amount) -> Row {
    let line = GoodsStockRow {
        received: Some(received),
        issued: Some(issued),
        ..Default::default()
    };
    typed_row(0, &line).cells
}

fn row(ctx: &ReadCtx<'_>, r: &GoodsRecord) -> Result<ReportRow> {
    let f = GoodsStockRow::F;
    let line = GoodsStockRow {
        number: Some(r.number.to_string()),
        date: Some(module_sdk_ledger::kernel::format_date_ua(r.date)),
        paper_kind: Some(r.paper_kind.clone()),
        paper_date: Some(module_sdk_ledger::kernel::format_date_ua(r.paper_date)),
        paper_number: Some(r.paper_number.clone()),
        party: r.party.map(|id| party_text(ctx, &id)).transpose()?,
        received: r.received,
        issued: r.issued,
        note: None,
    };
    Ok(typed_row(0, &line).drill_row(
        f.paper_kind.name(),
        &[f.received.name(), f.issued.name()],
        &Drill::document(r.document),
    ))
}
