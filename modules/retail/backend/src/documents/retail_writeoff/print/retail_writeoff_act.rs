//! «Акт про списання товарів (нестача, природний убуток)» `retail.writeoff_act` of
//! `retail.writeoff` with the calculation of the natural loss by the norms.

use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::print::{format, words};

use crate::documents::codes::RETAIL_WRITEOFF;
use crate::documents::retail_inventory::{CountCommission, count_commission};
use crate::documents::retail_writeoff::{
    LossKind, OffLine, WriteoffHeader, WriteoffTables, off_lines,
};
use crate::model::policy::RetailPolicy;
use crate::print::common::{
    DOC_TEMPLATE, Form, Line, Section, Summary, approval, document, entry_line, info, item_text,
    line, section, shown, source, store_mvo, store_of, store_text,
};
use crate::registers::RetailExciseRecord;
use module_sdk_ledger::print::data::PersonLine;
use module_sdk_ledger::registers::vat_events::VatEventRecord;
use module_sdk_ledger::typed::FieldSet;

/// Code of «Акт про списання товарів».
pub const WRITEOFF_ACT: &str = "retail.writeoff_act";

/// «Акт про списання товарів (нестача, природний убуток)» (`retail.writeoff`)
/// with the calculation of the natural loss by the norms.
pub struct WriteoffAct;

fn goods_table(ctx: &PrintCtx<'_>, lines: &[OffLine]) -> Result<Table> {
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Товар", 2),
        Col::center("Од."),
        Col::number("Кількість"),
        Col::number("Сума в цінах продажу"),
        Col::number("Торгова націнка"),
        Col::number("Собівартість"),
        Col::text("Вид списання", 1),
    ]);
    table.numbers = true;
    for (i, line) in lines.iter().enumerate() {
        let item = item_text(ctx, line.item)?;
        table.row(vec![
            (i + 1).to_string(),
            item.name,
            item.unit,
            format::qty_or_blank(line.qty),
            format::amount(line.sale),
            format::amount(line.markup),
            format::amount(line.cost),
            line.kind.label().to_string(),
        ]);
    }
    table.bold_row(vec![
        String::new(),
        "Разом".into(),
        String::new(),
        String::new(),
        format::amount(lines.iter().map(|line| line.sale).sum()),
        format::amount(lines.iter().map(|line| line.markup).sum()),
        format::amount(lines.iter().map(|line| line.cost).sum()),
        String::new(),
    ]);
    table.fit_width(data::LANDSCAPE_WIDTH_MM);
    Ok(table)
}

/// The calculation of the natural loss, when the act has one.
fn natural_loss_section(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Option<Section>> {
    let calculation = doc.table_draft(WriteoffTables::F.natural_loss).strict()?;
    if calculation.is_empty() {
        return Ok(None);
    }
    let mut table = Table::new(vec![
        Col::text("Група товарів (норма)", 2),
        Col::number("Норма, %"),
        Col::number("Товарооборот"),
        Col::number("Природний убуток за нормою"),
        Col::number("Фактична нестача"),
        Col::number("Списано раніше за цією інвентаризацією"),
        Col::number("Списано в межах норми"),
        Col::number("Понад норму"),
    ]);
    for row in calculation {
        let shortage = shown(row.shortage_of_group);
        let applied = shown(row.applied);
        let norm = match row.norm {
            Some(id) => ctx.repr(&id.to_string())?,
            None => String::new(),
        };
        table.row(vec![
            norm,
            format::decimal(shown(row.percent).value(), 2, 4),
            format::amount(shown(row.turnover)),
            format::amount(shown(row.allowed)),
            format::amount(shortage),
            format::amount_or_blank(shown(row.used_elsewhere)),
            format::amount(applied),
            format::amount(shortage - applied),
        ]);
    }
    table.fit_width(data::LANDSCAPE_WIDTH_MM);
    // A section without the key of the totals.
    Ok(Some(Section {
        title: Some(Some(
            "Розрахунок природного убутку (наказ Мінторгу СРСР від 02.04.1987 № 88)".into(),
        )),
        table: table.to_json(),
        totals: None,
        note: Some("Норму застосовано до товарообороту між двома інвентаризаціями; природний убуток списано за собівартістю, різницю з роздрібною ціною — за рахунок торгової націнки (п. 5, 6 Інструкції).".into()),
    }))
}

/// The taxes a posted write-off charges, each with its base: the VAT liabilities of a conditional
/// supply (п. 198.5 ПКУ) and the retail excise of the goods that count as sold (пп. 14.1.212). Both
/// are entries of the same accounts, so the amounts come from the registers of the taxes.
fn tax_lines(ctx: &PrintCtx<'_>, doc: &Document, entries: &Correspondence) -> Result<Vec<Line>> {
    if doc.status != DocStatus::Posted {
        return Ok(Vec::new());
    }
    let (vat_event, excise) = (VatEventRecord::F, RetailExciseRecord::F);
    let mut vat = Tax::default();
    let mut retail_excise = Tax::default();
    for movement in ctx.recorder_movements(&doc.id)? {
        let row = &movement.row;
        if movement.register == VatEventRecord::CODE {
            let of_row = row.amount(vat_event.vat_amount.name())?;
            vat.base += row.amount(vat_event.amount_with_vat.name())? - of_row;
            vat.amount += of_row;
        } else if movement.register == RetailExciseRecord::CODE {
            retail_excise.base += row.amount(excise.base.name())?;
            retail_excise.amount += row.amount(excise.excise.name())?;
        }
    }

    let pair = entries
        .select(|pair| pair.is(acc::OTHER_OPERATING_EXPENSE_ITEMS.code(), acc::TAXES.code()));
    let lines = [
        ("ПДВ за п. 198.5 ПКУ", vat),
        ("Акцизний податок за пп. 14.1.212 ПКУ", retail_excise),
    ];
    Ok(lines
        .into_iter()
        .filter(|(_, tax)| !tax.amount.is_zero())
        .map(|(label, tax)| {
            let label = format!("{label}, база {} грн", format::amount(tax.base));
            line(&pair.labelled(&label), format::amount(tax.amount))
        })
        .collect())
}

/// A tax of the act and its base.
#[derive(Debug, Clone, Copy, Default)]
struct Tax {
    base: Amount,
    amount: Amount,
}

/// The entries of the act, and what the culpable persons compensate.
fn summaries(ctx: &PrintCtx<'_>, doc: &Document, lines: &[OffLine]) -> Result<Vec<Summary>> {
    let entries = Correspondence::document(ctx, doc)?;
    let goods = acc::GOODS_IN_RETAIL.code();
    let mut booked = vec![
        entry_line(
            &entries,
            "Собівартість",
            acc::SHORTAGES_AND_SPOILAGE.code(),
            goods,
        ),
        entry_line(&entries, "Торгова націнка", acc::TRADE_MARKUP.code(), goods),
    ];
    booked.extend(tax_lines(ctx, doc, &entries)?);
    let mut summaries = vec![Summary::new("Відображення в обліку", booked)];

    let mut recovery: Vec<Line> = Vec::new();
    for line in lines.iter().filter(|line| line.kind == LossKind::Culpable) {
        let Some(person) = line.person else { continue };
        recovery.push((
            ctx.repr(&person.to_string())?,
            format!(
                "{} грн ({})",
                format::amount(line.recovery),
                words::words_uah(line.recovery)
            ),
        ));
    }
    if !recovery.is_empty() {
        recovery.push(entry_line(
            &entries,
            "Відображення в обліку",
            acc::DAMAGES_RECEIVABLE.code(),
            acc::WRITTEN_OFF_ASSETS_RECOVERED.code(),
        ));
        summaries.push(Summary::new(
            "Відшкодування збитку винною особою (постанова КМУ від 22.01.1996 № 116)",
            recovery,
        ));
    }
    Ok(summaries)
}

/// The commission of the act and the order that appointed it. An act without a commission of its
/// own takes the one of the count `inventory`. The order of the count appointed only the commission
/// of the count: for another one the place of the order is left blank.
fn drew_up(ctx: &PrintCtx<'_>, doc: &Document, inventory: Option<Id>) -> Result<CountCommission> {
    let counted = count_commission(ctx, inventory)?;
    let own = doc.table(WriteoffTables::F.commission)?;
    Ok(if own.is_empty() || own == counted.members {
        counted
    } else {
        CountCommission {
            members: own,
            order: String::new(),
        }
    })
}

impl PrintForm for WriteoffAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            WRITEOFF_ACT,
            "Акт про списання товарів (нестача, природний убуток)",
        )
        .document(RETAIL_WRITEOFF)
        .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let title = "Акт про списання товарів";
        let doc = document(input, title)?;
        let store = store_of(ctx, doc)?;
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let mut form = Form::document(ctx, doc, title)?;
        let org = form.org.clone();
        let lines = off_lines(ctx, doc, &store, &policy)?;
        let mut sections = vec![section(
            Some("Товари, що списуються"),
            &goods_table(ctx, &lines)?,
            vec![],
        )];
        sections.extend(natural_loss_section(ctx, doc)?);
        let h = WriteoffHeader::read_draft(&doc.header).strict()?;
        let inventory = match h.inventory {
            // saturate: a count that has no title (deleted) prints blank
            Some(id) => ctx.document_title(&id.id())?.unwrap_or_default(),
            None => String::new(),
        };
        let mvo = store_mvo(ctx, &store, doc.date)?;
        let appointed = drew_up(ctx, doc, h.inventory.map(|l| l.id()))?;
        let members =
            module_sdk_ledger::print::commission::members_of(ctx, &appointed.members, doc.date)?;
        let mut signatures = module_sdk_ledger::print::commission::signatures(&members);
        signatures.push(data::signatory_signature(
            "Матеріально відповідальна особа",
            mvo.as_ref(),
        ));
        // saturate: a draft without a reason prints blank
        let reason = h.reason.map_or("", |r| r.label());
        form.approval = Some(approval(&org));
        form.info = info(&[
            ("Магазин", store_text(&store)),
            (
                "Матеріально відповідальна особа",
                PersonLine::of(mvo.as_ref()).to_string(),
            ),
            ("Причина", reason.to_string()),
            ("Підстава", inventory),
        ]);
        form.statement = Some(format!(
            "{} склала цей акт про те, що наведені нижче товари підлягають списанню.",
            module_sdk_ledger::print::commission::opening(&members, mvo.as_ref(), &appointed.order)
        ));
        form.sections = sections;
        form.words = Some(words::words_uah(lines.iter().map(|line| line.sale).sum()));
        form.words_label = Some("Усього списано в цінах продажу".into());
        form.summaries = Some(summaries(ctx, doc, &lines)?);
        form.conclusion = Some(doc.comment.clone());
        form.signatures = signatures;
        source(
            DOC_TEMPLATE,
            &form.landscape(),
            data::document_file_name(title, doc),
        )
    }
}
