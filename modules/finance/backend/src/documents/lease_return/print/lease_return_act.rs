//! «Акт приймання-передачі (повернення) об'єкта оренди», the print form of `finance.lease_return`: the lessee
//! hands the object of the contract back to the lessor. No blank is approved for it: a sheet with
//! the details of ст. 9 Закону № 996-XIV that both parties sign (ЦКУ ст. 795 ч. 2: the return of a
//! leased building is drawn up as a document the parties sign).

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAssetData;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Align, Col, Signature, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::sheet::Sheet;
use module_sdk_ledger::typed::{FieldSet, TypedRow};

use super::super::{RETURN, ReturnHeader};
use crate::documents::common::lease;
use crate::model::fin_kind::FinKind;
use crate::print::common::{contract_info, document};

/// Code of the form.
pub const LEASE_RETURN_ACT: &str = "finance.lease_return_act";
const TITLE: &str = "Акт приймання-передачі (повернення) об'єкта оренди";

/// «Акт приймання-передачі (повернення) об'єкта оренди».
pub struct LeaseReturnAct;

/// The object of the act as the accounting of the lessee values it.
struct Returned {
    name: String,
    inventory: String,
    /// The value of the contract's object, in hryvnias.
    value: Option<Amount>,
}

/// The table of an operating lease: the object at the value of the contract (account 01).
fn at_the_contract(object: Returned) -> Table {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::fixed("Інвентарний номер", 28, Align::Center),
        Col::fixed("Кількість, шт.", 20, Align::Right),
        Col::number("Вартість за договором, грн"),
    ]);
    table.row(vec![
        "1".into(),
        object.name,
        object.inventory,
        "1".into(),
        format::blank_or(object.value, format::amount),
    ]);
    table
}

/// The table of a finance lease: the cost, the depreciation and the residual value the entries of
/// the disposal write off (Дт 13x Кт 10x, Дт 976 Кт 10x), and the VAT charged on the return.
fn at_the_books(object: Returned, entries: &[PrintEntry]) -> (Table, Amount) {
    let [mut depreciation, mut residual, mut vat] = [Amount::ZERO; 3];
    for e in entries {
        if e.dr.starts_with(acc::DEPRECIATION.code()) {
            depreciation += e.amount;
        } else if acc::NONCURRENT_ASSET_WRITE_OFF.is(&e.dr) {
            residual += e.amount;
        }
        if e.cr.starts_with(acc::TAXES.code()) {
            vat += e.amount;
        }
    }
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::fixed("Інвентарний номер", 28, Align::Center),
        Col::fixed("Кількість, шт.", 20, Align::Right),
        Col::number("Первісна вартість, грн"),
        Col::number("Знос, грн"),
        Col::number("Залишкова вартість, грн"),
    ])
    .size(80);
    table.row(vec![
        "1".into(),
        object.name,
        object.inventory,
        "1".into(),
        format::amount(depreciation + residual),
        format::amount(depreciation),
        format::amount(residual),
    ]);
    (table, vat)
}

impl PrintForm for LeaseReturnAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(LEASE_RETURN_ACT, TITLE)
            .document(RETURN)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let h = ReturnHeader::read_draft(&doc.header).strict()?;
        let contract = lease(&ctx.read(), h.contract)?;
        let mut sheet = Sheet::of(ctx, doc, TITLE)?;

        let mut object = Returned {
            name: "об'єкт за договором оренди".to_string(),
            inventory: String::new(),
            value: h.amount,
        };
        if let Some(asset) = h.asset
            && let Some(item) = ctx.catalog_item_opt(&asset.id())?
        {
            let inventory = item
                .data
                .read_or_default(FixedAssetData::F.inventory_number)?;
            object.name = item.name;
            object.inventory = inventory;
        }
        let mut lessor = None;
        let mut finance = false;
        if let Some(c) = &contract {
            for (label, text) in contract_info(ctx, c) {
                sheet.info(&label, text);
            }
            lessor = Some(ctx.party(&c.counterparty, doc.date)?);
            finance = c.kind == FinKind::LeaseInFinance;
        }

        sheet.text("Орендар повернув, а орендодавець прийняв об'єкт оренди:");
        if finance {
            let (table, vat) = at_the_books(object, &ctx.document_entries(doc)?);
            sheet.lines(table);
            if h.write_off_liability == Some(true)
                && let Some(owed) = h.liability
            {
                sheet
                    .total("Залишок зобов'язання, що списується, грн", format::amount(owed))
                    .note("Орендодавець приймає об'єкт без подальших лізингових платежів за договором.");
            }
            if !vat.is_zero() {
                sheet.total("ПДВ, нарахований на повернення, грн", format::amount(vat));
            }
        } else {
            let value = object.value;
            sheet.lines(at_the_contract(object));
            if let Some(value) = value {
                sheet.in_words("Вартість повернутого об'єкта", CurAmount::uah(value));
            }
        }

        let lessee = Signature::head("Здав (орендар)", &sheet.org);
        sheet
            .note("Стан об'єкта на день повернення: ________________________________________")
            .sign(lessee)
            .sign(match &lessor {
                Some(party) => Signature::head("Прийняв (орендодавець)", party),
                None => Signature::of("Прийняв (орендодавець)", None),
            })
            .accountant("Бухгалтерія орендаря");
        sheet.source(doc)
    }
}
