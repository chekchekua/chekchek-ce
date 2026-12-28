//! «Довідка про виробіток необоротних активів», the print form of `assets.output`: the output of the
//! assets depreciated by the production method, a factor of the depreciation of the month (НП(С)БО 7
//! п. 26 пп. 5). No blank is approved for it, so it is a sheet with the details of ст. 9 Закону
//! № 996-XIV, signed by the one who answers for the use of the assets.

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Align, Col, Signature, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::sheet::Sheet;

use crate::documents::OUTPUT;
use crate::documents::asset_output::OutputTables;
use crate::print::common::{Obj, expect_document};
use crate::queries::state;

/// Code of the form.
pub const OUTPUT_NOTE: &str = "assets.output_note";
const TITLE: &str = "Довідка про виробіток необоротних активів";

/// «Довідка про виробіток необоротних активів».
pub struct OutputNote;

impl PrintForm for OutputNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(OUTPUT_NOTE, TITLE)
            .document(OUTPUT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let mut table = Table::new(vec![
            Col::fixed("№ з/п", 10, Align::Center),
            Col::text("Найменування об'єкта", 1),
            Col::fixed("Інвентарний номер", 24, Align::Center),
            Col::fixed("Одиниця виміру", 22, Align::Center),
            Col::number("Обсяг за місяць"),
            Col::number("Обсяг з початку експлуатації"),
            Col::number("Очікуваний обсяг за строк"),
        ])
        .size(80);

        let before = MomentBound::Before(doc.moment());
        let rows = doc.table_draft(OutputTables::F.assets).strict()?;
        for (i, row) in rows.into_iter().enumerate() {
            let Some(asset) = row.asset else {
                continue;
            };
            let obj = Obj::load(ctx, &asset.id())?;
            let earlier = state::cumulative_output(ctx, &doc.org, asset, before)?;
            let expected = obj.card.map(|card| card.expected_output);
            table.row(vec![
                (i + 1).to_string(),
                obj.name,
                obj.inventory,
                format::blank_or(row.unit, |unit| unit),
                format::blank_or(row.qty, format::qty),
                format::blank_or(row.qty, |qty| format::qty(earlier + qty)),
                // The card gives no output over the life for the method of the tax accounting only.
                format::blank_or(expected.filter(|qty| qty.is_positive()), format::qty),
            ]);
        }

        let mut sheet = Sheet::of(ctx, doc, TITLE)?;
        sheet
            .info("Місяць", format::period(Period::of(doc.date)))
            .lines(table)
            .note("За обсягом нараховується амортизація виробничим методом (НП(С)БО 7 «Основні засоби», п. 26).")
            .sign(Signature::new("Відповідальний за експлуатацію об'єктів", "", &SignatoryName::BLANK))
            .accountant("Перевірив");
        sheet.source(doc)
    }
}
