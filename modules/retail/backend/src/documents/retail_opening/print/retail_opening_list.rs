//! «Відомість залишків товарів у магазині» `retail.opening_list` of `retail.opening`: the
//! opening balances of a store at sale prices (282) with the cost and the trade markup (285).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::print::{format, words};

use crate::documents::codes::RETAIL_OPENING;
use crate::documents::retail_opening::RetailOpeningTables;
use crate::print::common::{
    DOC_TEMPLATE, Form, document, info, item_text, line, section, shown, source, store_mvo,
    store_of, store_text,
};
use module_sdk_ledger::print::data::PersonLine;

/// Code of «Відомість залишків товарів у магазині».
pub const OPENING_LIST: &str = "retail.opening_list";

/// «Відомість залишків товарів у магазині» (`retail.opening`).
pub struct OpeningList;

impl PrintForm for OpeningList {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(OPENING_LIST, "Відомість залишків товарів у магазині")
            .document(RETAIL_OPENING)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let title = "Відомість залишків товарів у магазині";
        let doc = document(input, title)?;
        let store = store_of(ctx, doc)?;
        let mut form = Form::document(ctx, doc, title)?;
        let org = form.org.clone();
        let mut t = Table::new(vec![
            Col::center("№"),
            Col::text("Найменування", 2),
            Col::center("Од."),
            Col::number("Кількість"),
            Col::number("Роздрібна ціна"),
            Col::number("Сума в цінах продажу"),
            Col::number("Собівартість"),
            Col::number("Торгова націнка"),
        ]);
        let (mut sale, mut cost) = (Amount::ZERO, Amount::ZERO);
        for (i, row) in doc
            .table_draft(RetailOpeningTables::F.goods)
            .strict()?
            .into_iter()
            .enumerate()
        {
            let item = item_text(ctx, row.item.filter(|_| store.item_accounting))?;
            let s = shown(row.sale);
            let c = shown(row.cost);
            sale += s;
            cost += c;
            t.row(vec![
                (i + 1).to_string(),
                item.name,
                item.unit,
                // saturate: a blank quantity of a draft prints blank (qty_or_blank)
                format::qty_or_blank(row.qty.unwrap_or_default()),
                if store.item_accounting {
                    format::price(shown(row.price))
                } else {
                    String::new()
                },
                format::amount(s),
                format::amount(c),
                format::amount(s - c),
            ]);
        }
        t.fit_width(data::PORTRAIT_WIDTH_MM);
        let mvo = store_mvo(ctx, &store, doc.date)?;
        form.info = info(&[
            ("Магазин", store_text(&store)),
            (
                "Матеріально відповідальна особа",
                PersonLine::of(mvo.as_ref()).to_string(),
            ),
        ]);
        form.statement = Some("Залишки товарів магазину в цінах продажу (рахунок 282 «Товари в торгівлі») і торгова націнка (рахунок 285) на дату введення залишків.".into());
        form.sections = vec![section(
            None,
            &t,
            vec![
                line("Разом у цінах продажу", format::amount(sale)),
                line("Собівартість", format::amount(cost)),
                line("Торгова націнка", format::amount(sale - cost)),
            ],
        )];
        form.words = Some(words::words_uah(sale));
        form.words_label = Some("Усього в цінах продажу".into());
        form.signatures = vec![
            data::signatory_signature("Матеріально відповідальна особа", mvo.as_ref()),
            data::accountant_signature("", &org),
        ];
        source(DOC_TEMPLATE, &form, data::document_file_name(title, doc))
    }
}
