//! «Звіт про роздрібні продажі» (`retail.sales_report_form`) of `retail.sales_report`: the store's
//! own form with the details of the fiscal report (sales and returns, totals by forms of payment
//! and by VAT rates).

use std::collections::BTreeSet;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::vat::VatRate;

use crate::documents::codes::RETAIL_SALES_REPORT;
use crate::documents::retail_sales_report::validate::parse_datetime;
use crate::documents::retail_sales_report::{
    LineKind, Payments, ZLine, ZReportHeader, compute, day_payments, is_split, tax_groups,
};
use crate::model::catalogs::Store;
use crate::print::common::{
    DOC_TEMPLATE, Form, Section, amount_cell, document, info, item_text, section, shown, source,
    store_mvo, store_text,
};
use module_sdk_ledger::typed::FieldSet;

/// Code of «Звіт про роздрібні продажі».
pub const SALES_REPORT_FORM: &str = "retail.sales_report_form";

/// «Звіт про роздрібні продажі».
pub struct SalesReportForm;

/// The part of a Z-report a table shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Sales,
    Returns,
}

/// The columns of a table of sales or returns.
#[derive(Debug, Clone, Copy)]
struct Layout {
    part: Part,
    /// «Облікова вартість» and «Відхилення (знижки)»: a store at sale prices (the goods' sale price
    /// against the check amount). A store at cost has no sale price for its goods.
    at_sale_prices: bool,
    /// A seller who does not pay VAT has no column for it, and the amount is not «з ПДВ».
    payer: bool,
    /// The retail excise, when the goods of the table bear it: it is in the amount.
    excise: bool,
}

impl Layout {
    fn returns(self) -> bool {
        self.part == Part::Returns
    }

    fn table(self) -> Table {
        let mut cols = vec![
            Col::center("№"),
            Col::text("Товар", 2),
            Col::center("УКТЗЕД"),
            Col::number("Кількість"),
            Col::number(if self.payer {
                "Сума з ПДВ"
            } else {
                "Сума"
            }),
        ];
        if self.excise {
            cols.push(Col::number("Акцизний податок"));
        }
        cols.push(Col::center("Ставка"));
        if self.payer {
            cols.push(Col::number("ПДВ"));
        }
        if self.at_sale_prices {
            cols.push(Col::number("Облікова вартість"));
        }
        if self.returns() {
            cols.push(Col::center("Дата продажу"));
        } else if self.at_sale_prices {
            cols.push(Col::number("Відхилення (знижки)"));
        }
        let mut table = Table::new(cols);
        table.numbers = true;
        table
    }

    fn row(self, number: usize, name: String, line: &ZLine) -> Vec<String> {
        let mut row = vec![
            number.to_string(),
            name,
            line.uktzed.clone(),
            format::qty_or_blank(line.qty),
            format::amount(line.amount.amount()),
        ];
        if self.excise {
            row.push(amount_cell(excise_of([line])));
        }
        row.push(line.rate.label().to_string());
        if self.payer {
            row.push(amount_cell(line.vat));
        }
        if self.at_sale_prices {
            row.push(amount_cell(line.sale));
        }
        if self.returns() {
            // saturate: a return without the sale date prints blank
            row.push(line.sale_date.map(format::date).unwrap_or_default());
        } else if self.at_sale_prices {
            // A service has no sale price, so its whole amount is not a discount.
            row.push(if line.service {
                String::new()
            } else {
                amount_cell(line.sale - line.amount.amount())
            });
        }
        row
    }

    fn total(self, lines: &[&ZLine]) -> Vec<String> {
        let mut total = vec![
            String::new(),
            "Разом".into(),
            String::new(),
            String::new(),
            format::amount(lines.iter().map(|line| line.amount.amount()).sum()),
        ];
        if self.excise {
            total.push(amount_cell(excise_of(lines.iter().copied())));
        }
        total.push(String::new());
        if self.payer {
            total.push(amount_cell(lines.iter().map(|line| line.vat).sum()));
        }
        if self.at_sale_prices {
            total.push(amount_cell(lines.iter().map(|line| line.sale).sum()));
        }
        if self.returns() || self.at_sale_prices {
            total.push(String::new());
        }
        total
    }
}

/// The retail excise in the amounts of the lines (ПКУ пп. 213.1.9).
fn excise_of<'a>(lines: impl IntoIterator<Item = &'a ZLine>) -> Amount {
    lines
        .into_iter()
        .filter_map(|line| line.excise)
        .map(|excise| excise.amount)
        .sum()
}

/// The table of sales or returns. The rate prints as its value's label («Без ПДВ — продавець не є
/// платником ПДВ», not the code).
fn lines_table(
    ctx: &PrintCtx<'_>,
    lines: &[&ZLine],
    part: Part,
    store: &Store,
    payer: bool,
) -> Result<Table> {
    let layout = Layout {
        part,
        at_sale_prices: store.at_sale_prices,
        payer,
        excise: lines.iter().any(|line| line.excise.is_some()),
    };
    let mut table = layout.table();
    for (i, line) in lines.iter().enumerate() {
        let name = if line.item.is_none() && !line.name.is_empty() {
            line.name.clone()
        } else {
            item_text(ctx, line.item)?.name
        };
        table.row(layout.row(i + 1, name, line));
    }
    table.bold_row(layout.total(lines));
    table.fit_width(data::LANDSCAPE_WIDTH_MM);
    Ok(table)
}

/// A moment of the shift as the Z-report prints it, however it was entered.
fn shift_time(entered: Option<&str>) -> String {
    // saturate: a blank field of a draft prints blank
    let entered = entered.unwrap_or_default();
    match parse_datetime(entered) {
        Some(time) => time.format("%d.%m.%Y %H:%M").to_string(),
        None => entered.to_string(),
    }
}

/// A row of the sales, the returns and the difference.
fn pay_row(label: &str, sales: Amount, returns: Amount) -> Vec<String> {
    vec![
        label.into(),
        format::amount(sales),
        format::amount(returns),
        format::amount(sales - returns),
    ]
}

/// The totals by forms of payment, with the rounding of the cash.
fn payments_table(pay: &Payments) -> Table {
    let mut table = Table::new(vec![
        Col::text("Форма оплати", 2),
        Col::number("Продажі"),
        Col::number("Повернення"),
        Col::number("Разом"),
    ]);
    table.row(pay_row("Готівка", pay.sales_cash, pay.returns_cash));
    table.row(pay_row("Платіжна картка", pay.sales_card, pay.returns_card));
    table.row(pay_row(
        "Інша форма оплати",
        pay.sales_other,
        pay.returns_other,
    ));
    table.bold_row(pay_row("Разом", pay.sales(), pay.returns()));
    if !pay.sales_rounding.is_zero() || !pay.returns_rounding.is_zero() {
        // Постанова НБУ № 25 п. 5: the sums before and after the rounding
        table.row(pay_row(
            "у тому числі заокруглення готівки",
            pay.sales_rounding,
            pay.returns_rounding,
        ));
        table.row(pay_row(
            "Сума чеків до заокруглення",
            pay.sales() - pay.sales_rounding,
            pay.returns() - pay.returns_rounding,
        ));
    }
    table.fit_width(data::LANDSCAPE_WIDTH_MM);
    table
}

/// A shift across the end of a day, booked by the days of its checks.
fn days_section(doc: &Document, lines: &[ZLine], payer: bool) -> Result<Section> {
    let mut cols = vec![
        Col::center("День чеків"),
        Col::number("Продажі: готівка"),
        Col::number("Продажі: картка"),
        Col::number("Продажі: інша форма"),
        Col::number("Повернення"),
        Col::number("Разом"),
    ];
    if payer {
        cols.push(Col::number("ПДВ"));
    }
    let mut days = Table::new(cols);

    for (day, pay) in day_payments(doc)? {
        let vat: Amount = lines
            .iter()
            .filter(|line| line.day == day)
            .map(|line| match line.kind {
                LineKind::Sale => line.vat,
                LineKind::SameDayReturn | LineKind::EarlierReturn => -line.vat,
            })
            .sum();
        let mut row = vec![
            format::date(day),
            format::amount(pay.sales_cash),
            format::amount(pay.sales_card),
            format::amount(pay.sales_other),
            format::amount(pay.returns()),
            format::amount(pay.sales() - pay.returns()),
        ];
        if payer {
            row.push(amount_cell(vat));
        }
        days.row(row);
    }

    days.fit_width(data::LANDSCAPE_WIDTH_MM);
    let note = if payer {
        "Виручка, ПДВ і вибуття товарів відображено датою чеків — податкові зобов'язання виникають у день продажу (п. 187.1 «б» ПКУ), ПН за щоденними підсумками складається на кожен день"
    } else {
        "Виручку й вибуття товарів відображено датою чеків"
    };
    Ok(section(Some("Розбивка за днями чеків"), &days, vec![]).note(note))
}

/// The totals by VAT rates.
fn taxes_section(doc: &Document, lines: &[ZLine]) -> Result<Section> {
    let with_excise = lines.iter().any(|line| line.excise.is_some());
    let mut cols = vec![
        Col::text("Ставка ПДВ", 2),
        Col::number("Продажі з ПДВ"),
        Col::number("ПДВ продажів"),
        Col::number("Повернення з ПДВ"),
        Col::number("ПДВ повернень"),
    ];
    if with_excise {
        cols.push(Col::number("Акцизний податок продажів"));
        cols.push(Col::number("Акцизний податок повернень"));
    }
    let mut taxes = Table::new(cols);
    let rates: BTreeSet<VatRate> = lines.iter().map(|line| line.rate).collect();
    for rate in rates {
        let (sales, returns): (Vec<&ZLine>, Vec<&ZLine>) = lines
            .iter()
            .filter(|line| line.rate == rate)
            .partition(|line| line.kind == LineKind::Sale);
        let gross = |lines: &[&ZLine]| -> Amount { lines.iter().map(|l| l.amount.amount()).sum() };
        let vat = |lines: &[&ZLine]| -> Amount { lines.iter().map(|l| l.vat).sum() };
        let mut row = vec![
            rate.label().to_string(),
            format::amount(gross(&sales)),
            amount_cell(vat(&sales)),
            amount_cell(gross(&returns)),
            amount_cell(vat(&returns)),
        ];
        if with_excise {
            row.push(amount_cell(excise_of(sales.iter().copied())));
            row.push(amount_cell(excise_of(returns.iter().copied())));
        }
        taxes.row(row);
    }
    taxes.fit_width(data::LANDSCAPE_WIDTH_MM);
    let note = if tax_groups(doc)?.is_empty() {
        "ПДВ розраховано від суми за ставкою (у Z-звіті не вказано фіскальних підсумків за податковими групами)"
    } else {
        "ПДВ — фіскальні підсумки Z-звіту за податковими групами, розподілені між рядками пропорційно сумі"
    };
    Ok(section(Some("Підсумки за ставками ПДВ"), &taxes, vec![]).note(note))
}

impl PrintForm for SalesReportForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(SALES_REPORT_FORM, "Звіт про роздрібні продажі")
            .document(RETAIL_SALES_REPORT)
            .default_form()
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let title = "Звіт про роздрібні продажі";
        let doc = document(input, title)?;
        let store = crate::print::common::store_of(ctx, doc)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let payer = ctx.is_vat_payer(&doc.org, doc.date)?;
        let lines = compute(ctx, doc, Some(&store), payer)?;
        let sales: Vec<&ZLine> = lines.iter().filter(|l| l.kind == LineKind::Sale).collect();
        let returns: Vec<&ZLine> = lines.iter().filter(|l| l.kind != LineKind::Sale).collect();
        let mut sections = vec![section(
            Some("Продажі"),
            &lines_table(ctx, &sales, Part::Sales, &store, payer)?,
            vec![],
        )];
        if !returns.is_empty() {
            let table = lines_table(ctx, &returns, Part::Returns, &store, payer)?;
            sections.push(section(Some("Повернення"), &table, vec![]));
        }
        let pay = Payments::of(doc)?;
        sections.push(section(
            Some("Підсумки за формами оплати"),
            &payments_table(&pay),
            vec![],
        ));
        if is_split(doc) {
            sections.push(days_section(doc, &lines, payer)?);
        }
        if payer {
            sections.push(taxes_section(doc, &lines)?);
        }
        let mvo = store_mvo(ctx, &store, doc.date)?;
        let h = ZReportHeader::read_draft(&doc.header).strict()?;
        let opened = shift_time(h.shift_opened_at.as_deref());
        let closed = shift_time(h.shift_closed_at.as_deref());
        let mut form = Form::new(data::document_frame(ctx, doc, title), org.clone(), title);
        form.number = Some(doc.number.clone());
        form.date = Some(format::date_long(doc.date));
        form.info = info(&[
            ("Магазин", store_text(&store)),
            ("Фіскальний номер ПРРО", shown(h.prro_fiscal_number.clone())),
            ("Фіскальний номер Z-звіту", shown(h.z_fiscal_number.clone())),
            (
                "Зміна",
                // saturate: a draft without the shift prints blank
                h.shift_number.map(|n| n.to_string()).unwrap_or_default(),
            ),
            (
                "Зміну відкрито / закрито",
                if opened.is_empty() && closed.is_empty() {
                    String::new()
                } else {
                    format!("{opened} — {closed}")
                },
            ),
            (
                "Службове внесення / видача",
                format!(
                    "{} / {}",
                    // saturate: a blank service deposit prints zero, as the Z-report prints it
                    format::amount(h.service_in.unwrap_or_default()),
                    // saturate: a blank service payout prints zero, as the Z-report prints it
                    format::amount(h.service_out.unwrap_or_default())
                ),
            ),
        ]);
        form.sections = sections;
        form.words = Some(words::words_uah(pay.sales() - pay.returns()));
        form.words_label = Some("Виручка за мінусом повернень".into());
        form.signatures = vec![
            data::signatory_signature("Матеріально відповідальна особа (касир)", mvo.as_ref()),
            data::signature(
                "Перевірив",
                "Бухгалтер",
                &module_sdk_ledger::kernel::SignatoryName::BLANK,
            ),
        ];
        source(
            DOC_TEMPLATE,
            &form.landscape(),
            data::document_file_name(title, doc),
        )
    }
}
