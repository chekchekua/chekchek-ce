//! «Акт оприбуткування лишків», the default print form of «Оприбуткування лишків»
//! (`inventory.stock_surplus`).
//!
//! Mandatory details (Art. 9 of Law 996-XIV): the title, number and date; the organization with the
//! «ЗАТВЕРДЖУЮ» of its director; the warehouse and its materially responsible person; the basis
//! (the inventory list of a count); the commission; the goods with item numbers, units, quantities,
//! the value per unit (the accounting price or the value of МР № 2 п. 2.14) and amounts; the total
//! in figures and words; the accounts, that is the correspondence of the entries the document books
//! (Dt 201 / 22 / 25 / 26 / 281 … by the kind of the item, Ct 719; the content of the operation,
//! ч. 2 ст. 9 Закону № 996-XIV); and the signatures of the commission and of the responsible person
//! who takes the goods into custody.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::commission;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::signers::ActSigners;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, PersonLine, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{FieldSet, Kind};
use serde::Serialize;

use crate::documents::stock_surplus::{StockSurplus, StockSurplusHeader, StockSurplusTables};
use crate::print::common::{
    Approval, act_approval, act_responsible, count_basis, document, item_text, source,
    warehouse_text,
};

/// Code of the form.
pub const SURPLUS_ACT: &str = "inventory.surplus_act";

const TITLE: &str = "Акт оприбуткування лишків";
const TEMPLATE: &str = include_str!("../../../../templates/surplus_act.typ");

/// «Акт оприбуткування лишків».
pub struct SurplusAct;

/// The data of the form (`templates/surplus_act.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SurplusActData<'a> {
    frame: Frame,
    title: &'static str,
    number: &'a str,
    date: String,
    org: &'a Party,
    approval: Option<Approval>,
    warehouse: String,
    responsible: PersonLine,
    basis: String,
    opening: String,
    lines: Table,
    count: usize,
    totals: Vec<(&'static str, String)>,
    words: String,
    /// The correspondence of the entries of the document (a surplus of materials books Dt 201, of
    /// products Dt 26, of goods Dt 281; ч. 2 ст. 9 Закону № 996-XIV). A draft that cannot be posted
    /// yet has none.
    accounts: Correspondence,
    income_item: String,
    comment: &'a str,
    signatures: Vec<Value>,
}

impl PrintForm for SurplusAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(SURPLUS_ACT, TITLE)
            .document(StockSurplus::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = StockSurplusHeader::read_draft(&doc.header).strict()?;
        let warehouse = warehouse_text(ctx, h.warehouse, doc.date)?;
        let basis = count_basis(ctx, doc)?;
        let responsible = act_responsible(ctx, &basis, &warehouse, doc.date)?;
        let members = commission::members_of(ctx, &basis.commission, doc.date)?;
        let signers = ActSigners::of(&org, members, responsible).appointed_by(basis.order.clone());

        let mut table = Table::new(vec![
            Col::center("№"),
            Col::text("Найменування", 1),
            Col::center("Номенкл. номер"),
            Col::center("Од. вим."),
            Col::number("Кількість"),
            Col::number("Ціна, грн"),
            Col::number("Сума, грн"),
        ]);
        let mut total = Amount::ZERO;
        let rows = doc.table_draft(StockSurplusTables::F.goods).strict()?;
        for (i, row) in rows.iter().enumerate() {
            let item = item_text(ctx, row.item)?;
            // saturate: a blank field of a draft prints as zero, as the form shows it
            let qty = row.qty.unwrap_or_default();
            // saturate: a blank price of a draft prints as zero, as the form shows it
            let price = row.price.unwrap_or_default();
            // Computes the same amount the posting books: price × qty rounded to kopecks.
            let amount = price * qty;
            total += amount;
            table.row(vec![
                (i + 1).to_string(),
                item.name,
                item.code,
                item.unit,
                format::qty(qty),
                format::price(price),
                format::amount(amount),
            ]);
        }
        table.fit_width(data::PORTRAIT_WIDTH_MM);

        let income_item = match h.income_item {
            Some(i) => ctx.repr(&i.id().to_string())?,
            None => String::new(),
        };
        let accounts = Correspondence::document(ctx, doc)?;
        let found = if basis.text.is_empty() {
            "виявлено лишки"
        } else {
            "під час інвентаризації виявлено лишки"
        };

        let data = SurplusActData {
            frame: Frame::document(ctx, doc, TITLE),
            title: TITLE,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            approval: act_approval(&org, &signers),
            warehouse: warehouse.with_address(),
            opening: signers.statement(&format!(
                "{found} наведених нижче запасів, які підлягають \
                 оприбуткуванню за обліковою ціною або оцінкою можливого використання на дату \
                 складання акта."
            )),
            responsible: PersonLine::of(signers.responsible()),
            basis: basis.text,
            lines: table,
            count: rows.len(),
            totals: vec![("Усього", format::amount(total))],
            words: words::words_uah(total),
            accounts,
            income_item,
            comment: &doc.comment,
            signatures: signers.signatures("Цінності прийняв на відповідальне зберігання"),
        };
        source(TEMPLATE, &data, data::document_file_name(TITLE, doc))
    }
}
