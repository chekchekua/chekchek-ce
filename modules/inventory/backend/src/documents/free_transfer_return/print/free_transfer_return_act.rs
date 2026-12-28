//! «Акт повернення безоплатно переданих запасів», the default print form of «Повернення безоплатно
//! переданих запасів» (`inventory.free_transfer_return`).
//!
//! Mandatory details (ст. 9 Закону № 996-XIV; МР № 2 п. 3.5, the act of the receipt of stock): the
//! title, number and date; the organization with the «ЗАТВЕРДЖУЮ» of its director; the warehouse
//! and its materially responsible person; the recipient who returns the goods, the transfer and the
//! supporting document; the goods with item numbers, units, quantities, the cost of the transfer
//! per unit and amounts; the total in figures and words; the correspondence of the entries the
//! document books; and the signatures «Передав» (the recipient) and «Прийняв» (the responsible
//! person).

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, PersonLine, Signature, Table},
};
use module_sdk_ledger::print::{format, signers, words};
use module_sdk_ledger::typed::{FieldSet, Kind};
use serde::Serialize;

use crate::documents::free_transfer_return::{
    FreeTransferReturn, FreeTransferReturnHeader, FreeTransferReturnTables,
};
use crate::print::common::{
    Approval, approval, document, item_text, source, unit_price, warehouse_text,
};

/// Code of the form.
pub const FREE_TRANSFER_RETURN_ACT: &str = "inventory.free_transfer_return_act";

const TITLE: &str = "Акт повернення безоплатно переданих запасів";
const TEMPLATE: &str = include_str!("../../../../templates/free_return_act.typ");

/// «Акт повернення безоплатно переданих запасів».
pub struct FreeTransferReturnAct;

/// The data of the form (`templates/free_return_act.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FreeTransferReturnActData<'a> {
    frame: Frame,
    title: &'static str,
    number: &'a str,
    date: String,
    org: &'a Party,
    approval: Approval,
    warehouse: String,
    responsible: PersonLine,
    party: (&'static str, String),
    base: String,
    basis: String,
    opening: String,
    lines: Table,
    count: usize,
    totals: Vec<(&'static str, String)>,
    words: String,
    accounts: Correspondence,
    comment: &'a str,
    signatures: Vec<Value>,
}

impl PrintForm for FreeTransferReturnAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(FREE_TRANSFER_RETURN_ACT, TITLE)
            .document(FreeTransferReturn::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = FreeTransferReturnHeader::read_draft(&doc.header).strict()?;
        let warehouse = warehouse_text(ctx, h.warehouse, doc.date)?;
        let party = match h.recipient {
            Some(r) => Some(ctx.party(&r.id(), doc.date)?),
            None => None,
        };
        let mut table = Table::new(vec![
            Col::center("№"),
            Col::text("Найменування", 2),
            Col::center("Номенкл. номер"),
            Col::center("Од. вим."),
            Col::number("Кількість"),
            Col::number("Собівартість одиниці, грн"),
            Col::number("Сума, грн"),
        ]);
        let mut total = Amount::ZERO;
        let rows = doc
            .table_draft(FreeTransferReturnTables::F.goods)
            .strict()?;
        for (i, row) in rows.iter().enumerate() {
            let item = item_text(ctx, row.item)?;
            // A blank quantity or estimate of a draft prints as zero, as the form shows it.
            let qty: Qty = row.qty.into_iter().sum();
            let amount: Amount = row.amount.into_iter().sum();
            total += amount;
            table.row(vec![
                (i + 1).to_string(),
                item.name,
                item.code,
                item.unit,
                format::qty(qty),
                format::price(unit_price(amount, qty)),
                format::amount(amount),
            ]);
        }
        table.fit_width(data::PORTRAIT_WIDTH_MM);

        let accounts = Correspondence::document(ctx, doc)?;
        let responsible = signers::responsible(&org, warehouse.responsible.clone());
        let signatures = vec![
            match &party {
                Some(p) => Signature::head("Передав", p).to_json(),
                None => data::signature("Передав", "", &SignatoryName::BLANK),
            },
            data::signatory_signature("Прийняв", responsible.as_ref()),
        ];
        let data = FreeTransferReturnActData {
            frame: Frame::document(ctx, doc, TITLE),
            title: TITLE,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            approval: approval(&org),
            warehouse: warehouse.with_address(),
            responsible: PersonLine::of(responsible.as_ref()),
            party: (
                "Повертає",
                party
                    .as_ref()
                    // a draft without a party prints a blank line to fill in by hand
                    .map_or_else(String::new, |p| p.full_name.clone()),
            ),
            base: match h.transfer {
                Some(base) => ctx.repr(&base.id().to_string())?,
                None => String::new(),
            },
            basis: h
                .supporting_document
                .as_deref()
                .map_or_else(String::new, str::to_string),
            opening: "Цим актом отримувач повертає, а організація приймає на склад безоплатно передані раніше запаси, наведені нижче, за собівартістю, з якою їх було передано.".to_string(),
            lines: table,
            count: rows.len(),
            totals: vec![("Усього", format::amount(total))],
            words: words::words_uah(total),
            accounts,
            comment: &doc.comment,
            signatures,
        };
        source(TEMPLATE, &data, data::document_file_name(TITLE, doc))
    }
}
