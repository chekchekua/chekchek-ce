//! «Бухгалтерська довідка про залишки необоротних активів», the print form of `assets.opening`: the
//! assets in use when the accounting in the program starts, each with its cost and depreciation in
//! the accounting and in the tax accounting, and the entries with account 00. It is a sheet with the
//! details of ст. 9 Закону № 996-XIV, like «Бухгалтерська довідка» of «Введення залишків».

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Align, Col, Signature, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::sheet::Sheet;

use crate::documents::OPENING;
use crate::documents::asset_opening::OpeningTables;
use crate::print::common::{Obj, expect_document, printed};

/// Code of the form.
pub const OPENING_NOTE: &str = "assets.opening_note";
const TITLE: &str = "Бухгалтерська довідка про залишки необоротних активів";

/// «Бухгалтерська довідка про залишки необоротних активів».
pub struct OpeningNote;

/// The assets with their amounts, and the totals `[cost, accumulated depreciation]`.
fn objects(ctx: &PrintCtx<'_>, doc: &Document) -> Result<(Table, [Amount; 2])> {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::fixed("Інвентарний номер", 20, Align::Center),
        Col::fixed("Рахунок, субрахунок", 19, Align::Center),
        Col::fixed("Введено в експлуатацію", 21, Align::Center),
        Col::number("Первісна вартість, грн"),
        Col::number("Знос, грн"),
        Col::number("Податкова вартість, грн"),
        Col::number("Податковий знос, грн"),
    ])
    .size(70);
    let mut totals = [Amount::ZERO; 2];
    let rows = doc.table_draft(OpeningTables::F.assets).strict()?;
    for (i, row) in rows.into_iter().enumerate() {
        let Some(asset) = row.asset else {
            continue;
        };
        let obj = Obj::load(ctx, &asset.id())?;
        let (cost, accumulated) = (printed(row.cost), printed(row.accumulated));
        let [all_cost, all_accumulated] = &mut totals;
        *all_cost += cost;
        *all_accumulated += accumulated;
        // A blank tax depreciation prints blank: the posting plans it and says so.
        let tax = |amount: Option<Amount>| format::blank_or(amount, format::amount);
        table.row(vec![
            (i + 1).to_string(),
            obj.name,
            obj.inventory,
            obj.account,
            format::blank_or(row.commissioned_on, format::date),
            format::amount(cost),
            format::amount(accumulated),
            // A blank tax cost is the accounting cost, as in the posting.
            tax(row.tax_cost.or(row.cost)),
            tax(row.tax_accumulated),
        ]);
    }
    Ok((table, totals))
}

impl PrintForm for OpeningNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(OPENING_NOTE, TITLE)
            .document(OPENING)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let (table, [cost, accumulated]) = objects(ctx, doc)?;
        let mut sheet = Sheet::of(ctx, doc, TITLE)?;
        sheet
            .info(
                "Зміст операції",
                "введення залишків необоротних активів на початок обліку в програмі",
            )
            .lines(table)
            .total("Первісна вартість, грн", format::amount(cost))
            .total("Знос, грн", format::amount(accumulated))
            .total(
                "Залишкова вартість, грн",
                format::amount(cost - accumulated),
            )
            .entries(ctx, doc)?
            .sign(Signature::new("Склав", "Бухгалтер", &SignatoryName::BLANK))
            .accountant("Перевірив");
        sheet.source(doc)
    }
}
