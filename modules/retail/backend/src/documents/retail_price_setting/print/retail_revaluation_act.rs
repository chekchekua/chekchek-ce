//! «Акт переоцінки товарів» `retail.revaluation_act` of `retail.price_setting`.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};

use crate::documents::codes::RETAIL_PRICE_SETTING;
use crate::documents::retail_price_setting::{PriceSettingTables, Revaluation, revaluations};
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;
use crate::print::common::{
    DOC_TEMPLATE, Form, Line, Summary, amount_cell, approval, document, entry_line, info,
    item_text, section, source, store_mvo, store_of, store_text,
};
use module_sdk_ledger::print::data::PersonLine;

/// Code of «Акт переоцінки товарів».
pub const REVALUATION_ACT: &str = "retail.revaluation_act";

/// «Акт переоцінки товарів» (`retail.price_setting`): the commission (three people) and the
/// materially responsible person sign it. Prices of goods that the store does not have yet print as
/// «Реєстр роздрібних цін» ([`price_list`]).
pub struct RevaluationAct;

/// The goods at the former and the new prices.
fn goods_table(ctx: &PrintCtx<'_>, store: &Store, lines: &[Revaluation]) -> Result<Table> {
    let mut t = Table::new(vec![
        Col::center("№"),
        Col::text("Товар", 2),
        Col::center("Од."),
        Col::number("Кількість"),
        Col::number("Стара ціна"),
        Col::number("Нова ціна"),
        Col::number("Сума за старими цінами"),
        Col::number("Сума за новими цінами"),
        Col::number("Дооцінка"),
        Col::number("Уцінка"),
    ]);
    t.numbers = true;
    let (mut up, mut down, mut old, mut new) =
        (Amount::ZERO, Amount::ZERO, Amount::ZERO, Amount::ZERO);
    for (i, l) in lines.iter().enumerate() {
        let item = item_text(ctx, l.item)?;
        old += l.old_sale;
        new += l.new_sale;
        let (u, d) = if l.diff.is_positive() {
            (l.diff, Amount::ZERO)
        } else {
            (Amount::ZERO, -l.diff)
        };
        up += u;
        down += d;
        t.row(vec![
            (i + 1).to_string(),
            item.name,
            item.unit,
            format::qty_or_blank(l.qty),
            if store.item_accounting {
                format::price(l.old_price)
            } else {
                String::new()
            },
            if store.item_accounting {
                format::price(l.new_price)
            } else {
                String::new()
            },
            format::amount(l.old_sale),
            format::amount(l.new_sale),
            amount_cell(u),
            amount_cell(d),
        ]);
    }
    t.bold_row(vec![
        String::new(),
        "Разом".into(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        format::amount(old),
        format::amount(new),
        amount_cell(up),
        amount_cell(down),
    ]);
    t.fit_width(data::LANDSCAPE_WIDTH_MM);
    Ok(t)
}

/// The entries of the act; the write-down below the cost only if there is one.
fn entries_of(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Vec<Line>> {
    let entries = Correspondence::document(ctx, doc)?;
    let (goods, markup) = (
        module_sdk_ledger::acc::GOODS_IN_RETAIL.code(),
        module_sdk_ledger::acc::TRADE_MARKUP.code(),
    );
    let impairment = module_sdk_ledger::acc::INVENTORY_IMPAIRMENT.code();
    let mut summary = vec![
        entry_line(&entries, "Дооцінка", goods, markup),
        entry_line(
            &entries,
            "Уцінка за рахунок торгової націнки",
            markup,
            goods,
        ),
    ];
    if entries.pairs().iter().any(|p| p.is(impairment, goods)) {
        summary.push(entry_line(
            &entries,
            "Уцінка нижче собівартості, НП(С)БО 9 п. 25",
            impairment,
            goods,
        ));
    }
    Ok(summary)
}

/// The first prices of a store: nothing on hand, so nothing is revalued.
fn sets_prices_only(lines: &[Revaluation]) -> bool {
    !lines.is_empty()
        && lines
            .iter()
            .all(|line| line.qty.is_zero() && line.old_sale.is_zero())
}

/// «Реєстр роздрібних цін»: the goods and the prices that the head approves. There is no commission
/// and no result of a revaluation: nothing was counted (Закон № 996-XIV ст. 9 ч. 2, «зміст та обсяг
/// господарської операції»).
fn price_list(ctx: &PrintCtx<'_>, doc: &Document, lines: &[Revaluation]) -> Result<PrintSource> {
    let title = "Реєстр роздрібних цін";
    let store = store_of(ctx, doc)?;
    let mut form = Form::document(ctx, doc, title)?;
    let replaced = lines.iter().any(|line| !line.old_price.is_zero());

    let mut cols = vec![Col::center("№"), Col::text("Товар", 2), Col::center("Од.")];
    if replaced {
        cols.push(Col::number("Попередня ціна"));
    }
    cols.push(Col::number("Роздрібна ціна"));
    cols.push(Col::center("Діє з"));
    let mut table = Table::new(cols);
    table.numbers = true;
    for (i, line) in lines.iter().enumerate() {
        let item = item_text(ctx, line.item)?;
        let mut row = vec![(i + 1).to_string(), item.name, item.unit];
        if replaced {
            row.push(format::price(line.old_price));
        }
        row.push(format::price(line.new_price));
        row.push(format::date(doc.date));
        table.row(row);
    }
    table.fit_width(data::LANDSCAPE_WIDTH_MM);

    let mvo = store_mvo(ctx, &store, doc.date)?;
    form.approval = Some(approval(&form.org));
    form.info = info(&[("Магазин", store_text(&store))]);
    form.sections = vec![section(None, &table, vec![])];
    form.signatures = vec![data::signatory_signature(
        "З цінами ознайомлено (матеріально відповідальна особа)",
        mvo.as_ref(),
    )];
    source(
        DOC_TEMPLATE,
        &form.landscape(),
        data::document_file_name(title, doc),
    )
}

impl PrintForm for RevaluationAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(REVALUATION_ACT, "Акт переоцінки товарів")
            .document(RETAIL_PRICE_SETTING)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let title = "Акт переоцінки товарів";
        let doc = document(input, title)?;
        let store = store_of(ctx, doc)?;
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let lines = revaluations(ctx, doc, &store, &policy)?;
        if sets_prices_only(&lines) {
            return price_list(ctx, doc, &lines);
        }
        let mut form = Form::document(ctx, doc, title)?;
        let org = form.org.clone();
        let goods = goods_table(ctx, &store, &lines)?;
        let mvo = store_mvo(ctx, &store, doc.date)?;
        let commission = doc.table(PriceSettingTables::F.commission)?;
        let members = module_sdk_ledger::print::commission::members_of(ctx, &commission, doc.date)?;
        let mut signatures = module_sdk_ledger::print::commission::signatures(&members);
        signatures.push(data::signatory_signature(
            "Матеріально відповідальна особа",
            mvo.as_ref(),
        ));
        form.approval = Some(approval(&org));
        form.info = info(&[
            ("Магазин", store_text(&store)),
            (
                "Матеріально відповідальна особа",
                PersonLine::of(mvo.as_ref()).to_string(),
            ),
        ]);
        form.statement = Some(format!(
            "{} склала цей акт про переоцінку товарів з {}.",
            module_sdk_ledger::print::commission::opening(&members, mvo.as_ref(), ""),
            format::date(doc.date)
        ));
        form.sections = vec![section(None, &goods, vec![])];
        form.summaries = Some(vec![Summary::new(
            "Результат переоцінки",
            entries_of(ctx, doc)?,
        )]);
        form.signatures = signatures;
        source(
            DOC_TEMPLATE,
            &form.landscape(),
            data::document_file_name(title, doc),
        )
    }
}
