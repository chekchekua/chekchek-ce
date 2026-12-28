//! «Акт інвентаризації готівки та інших цінностей у касі», the print form of `closing.cash_count`:
//! the money in fact, on the books and the result, for a currency with the NBU rate and the
//! hryvnias (Положення № 879, розд. III п. 6.1), the receipts of the materially responsible person
//! (розд. II п. 5, 18), the explanation of the difference and the decision of the head (Положення
//! НБУ № 148, розд. IV п. 46). The details of ст. 9 Закону № 996-XIV are the sheet's.

use module_sdk_ledger::cash::desk_cashier;
use module_sdk_ledger::fx::fx_rate_on;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::people::{Signatory, signatory_of};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::count_receipt::{money_after, money_before};
use module_sdk_ledger::print::data::{Align, Col, Signature, Table};
use module_sdk_ledger::print::sheet::Sheet;
use module_sdk_ledger::print::{commission, format};
use module_sdk_ledger::typed::{Currencies, FieldSet};

use crate::documents::cash_count::{CASH_COUNT, CashCountHeader, CashCountTables};
use crate::documents::count_common::{in_hryvnias, order_text};
use crate::domain::format::cur;

/// Code of the form.
pub const CASH_COUNT_ACT: &str = "closing.cash_count_act";
const TITLE: &str = "Акт інвентаризації готівки та інших цінностей у касі";
const MVO: &str = "Матеріально відповідальна особа";

/// «Акт інвентаризації готівки та інших цінностей у касі».
pub struct CashCountAct;

type Header = <CashCountHeader as FieldSet>::Draft;

/// The person who answers for the desk: the one of the act, otherwise the cashier of the card.
fn responsible(ctx: &PrintCtx<'_>, doc: &Document, h: &Header) -> Result<Option<Signatory>> {
    if h.responsible.is_some() {
        return signatory_of(ctx, h.responsible, doc.date);
    }
    match h.cash_desk {
        Some(desk) => match ctx.catalog_item_opt(&desk.id())? {
            Some(card) => desk_cashier(ctx, &card, doc.date),
            None => Ok(None),
        },
        None => Ok(None),
    }
}

/// The money of the desk: the actual balance, the balance on the books and the result; a desk in a
/// currency prints the hryvnias too.
fn money(ctx: &PrintCtx<'_>, doc: &Document, h: &Header) -> Result<Table> {
    let foreign = h.actual_amount.is_some_and(|a| !a.currency().is_uah());
    let mut columns = vec![Col::text("Показник", 3), Col::number("Сума")];
    if foreign {
        columns.push(Col::number("Еквівалент, грн"));
    }
    let mut table = Table::new(columns);
    let rows = [
        ("Фактична наявність", h.actual_amount),
        ("Залишок за даними обліку", h.book_balance),
        ("Лишок", h.surplus),
        ("Нестача", h.shortage),
    ];
    for (label, sum) in rows {
        let mut cells = vec![label.to_string(), format::blank_or(sum, cur)];
        if foreign {
            let uah = match sum {
                Some(sum) => in_hryvnias(ctx, sum, doc.date)?,
                None => None,
            };
            cells.push(format::blank_or(uah, format::amount));
        }
        table.row(cells);
    }
    Ok(table)
}

/// The valuables other than money; `None` when the desk keeps none.
fn valuables(doc: &Document) -> Result<Option<Table>> {
    let rows = doc.table_draft(CashCountTables::F.valuables).strict()?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Найменування", 3),
        Col::text("Серія, номери", 2),
        Col::number("Кількість"),
        Col::number("Номінальна вартість, грн"),
    ]);
    for (i, row) in rows.into_iter().enumerate() {
        table.row(vec![
            (i + 1).to_string(),
            format::blank_or(row.name, |name| name),
            format::blank_or(row.series_number, |number| number),
            format::blank_or(row.actual_qty, format::qty),
            format::blank_or(row.nominal_amount, format::amount),
        ]);
    }
    Ok(Some(table))
}

/// The rate of the currency of the desk; blank for the hryvnia.
fn rate(ctx: &PrintCtx<'_>, doc: &Document, sum: CurAmount) -> Result<String> {
    if sum.currency().is_uah() {
        return Ok(String::new());
    }
    let rate = fx_rate_on(ctx, sum.currency(), doc.date)?;
    Ok(format::blank_or(rate, |r| {
        format!(
            "{} грн за 1 {} на {}",
            format::rate(r.rate()),
            sum.currency(),
            format::date(doc.date)
        )
    }))
}

impl PrintForm for CashCountAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(CASH_COUNT_ACT, TITLE)
            .document(CASH_COUNT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "акт друкується з документа «Інвентаризація каси»",
            ));
        };
        let h = CashCountHeader::read_draft_in(&doc.header, &Currencies::of(ctx)).strict()?;
        let person = responsible(ctx, doc, &h)?;
        let members =
            commission::members_of(ctx, &doc.table(CashCountTables::F.commission)?, doc.date)?;
        let names = ctx.names();

        let mut sheet = Sheet::of(ctx, doc, TITLE)?;
        sheet
            .approved()
            .info("Каса", names.opt(h.cash_desk.map(|d| d.id().to_string()).as_deref()))
            .text(format!(
                "{}, провела інвентаризацію готівки та інших цінностей, що зберігаються в касі, станом на {}.",
                commission::opening(&members, person.as_ref(), &order_text(&h.order)),
                format::date(doc.date)
            ))
            .lines(money(ctx, doc, &h)?);
        if let Some(actual) = h.actual_amount {
            sheet
                .info("Курс НБУ", rate(ctx, doc, actual)?)
                .in_words("Фактична наявність", actual);
        }
        if let Some(table) = valuables(doc)? {
            sheet.appendix("Інші цінності в касі", table);
        }
        sheet.note(format!(
            "Пояснення причин лишку чи нестачі: {}",
            // Without an explanation the line is filled in by hand.
            match h.explanation {
                Some(explanation) => explanation,
                None => "________________________".to_string(),
            }
        ));
        sheet.note("Акт складено у двох примірниках: для бухгалтерської служби й для матеріально відповідальної особи.");
        sheet
            .commission(&members)
            .sign(Signature::of(MVO, person.as_ref()))
            .accountant("Результат звірено з обліком")
            .count_receipts(
                money_before(person.as_ref()),
                // The reason of the act is its order: a change of the person shows by the dismissal.
                money_after(ctx, person.as_ref(), h.responsible, "", doc.date)?,
            );
        sheet.source(doc)
    }
}
