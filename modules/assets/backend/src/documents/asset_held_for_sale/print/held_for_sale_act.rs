//! «Акт переведення необоротних активів до утримуваних для продажу», the print form of
//! `assets.held_for_sale`. No blank is approved for the reclassification (НП(С)БО 27 розд. II), so it
//! is a sheet with the details of ст. 9 Закону № 996-XIV: the decision, the purpose, every asset
//! with its cost, depreciation and carrying amount on the date, the entries and the signatures of
//! the commission, with «ЗАТВЕРДЖУЮ» of the head.

use module_sdk_ledger::kernel::{CurAmount, SignatoryName};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Align, Col, Signature, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::sheet::Sheet;
use module_sdk_ledger::typed::FieldSet;

use crate::documents::HELD_FOR_SALE;
use crate::documents::asset_held_for_sale::{HeldForSaleHeader, HeldForSaleTables, HoldPurpose};
use crate::print::common::{Obj, expect_document, printed};

/// Code of the form.
pub const HELD_FOR_SALE_ACT: &str = "assets.held_for_sale_act";
const TITLE: &str = "Акт переведення необоротних активів до утримуваних для продажу";

/// «Акт переведення необоротних активів до утримуваних для продажу».
pub struct HeldForSaleAct;

/// The assets with their amounts, and the sum of the carrying amounts.
fn objects(ctx: &PrintCtx<'_>, doc: &Document) -> Result<(Table, Amount)> {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::fixed("Інвентарний номер", 22, Align::Center),
        Col::fixed("Рахунок, субрахунок", 20, Align::Center),
        Col::fixed("Первісна вартість, грн", 28, Align::Right),
        Col::fixed("Знос, грн", 26, Align::Right),
        Col::fixed("Залишкова вартість, грн", 28, Align::Right),
    ])
    .size(75);
    let mut residual = Amount::ZERO;
    let rows = doc.table_draft(HeldForSaleTables::F.assets).strict()?;
    for (i, row) in rows.into_iter().enumerate() {
        let Some(asset) = row.asset else {
            continue;
        };
        let obj = Obj::load(ctx, &asset.id())?;
        residual += printed(row.residual);
        table.row(vec![
            (i + 1).to_string(),
            obj.name,
            obj.inventory,
            obj.account,
            format::amount(printed(row.cost)),
            format::amount(printed(row.accumulated)),
            format::amount(printed(row.residual)),
        ]);
    }
    Ok((table, residual))
}

impl PrintForm for HeldForSaleAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(HELD_FOR_SALE_ACT, TITLE)
            .document(HELD_FOR_SALE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let h = HeldForSaleHeader::read_draft(&doc.header).strict()?;
        // Blank means the sale, as in the posting.
        let (purpose, conclusion) = match h.purpose {
            Some(HoldPurpose::Sale) | None => (
                HoldPurpose::Sale,
                "Висновок комісії: об'єкти готові до продажу в теперішньому стані, їх продаж очікується протягом року; далі їх обліковують на субрахунку 286 і не амортизують (НП(С)БО 27, розділ II).",
            ),
            Some(HoldPurpose::Distribution) => (
                HoldPurpose::Distribution,
                "Висновок комісії: об'єкти готові до розподілу між власниками в теперішньому стані, розподіл очікується протягом року; далі їх обліковують на субрахунку 286 і не амортизують (НП(С)БО 27, розділ II).",
            ),
        };

        let (table, residual) = objects(ctx, doc)?;
        let mut sheet = Sheet::of(ctx, doc, TITLE)?;
        sheet
            .approved()
            .info("Призначення", purpose.label())
            .info("Підстава", format::blank_or(h.reason, |reason| reason))
            .lines(table)
            .total("Разом залишкова вартість, грн", format::amount(residual))
            .in_words("Переведено на суму", CurAmount::uah(residual))
            .note(conclusion)
            .entries(ctx, doc)?
            .sign(Signature::new("Голова комісії", "", &SignatoryName::BLANK))
            .sign(Signature::new("Член комісії", "", &SignatoryName::BLANK))
            .sign(Signature::new("Член комісії", "", &SignatoryName::BLANK))
            .sign(Signature::new(
                "Матеріально відповідальна особа",
                "",
                &SignatoryName::BLANK,
            ))
            .accountant("Бухгалтерія");
        sheet.source(doc)
    }
}
