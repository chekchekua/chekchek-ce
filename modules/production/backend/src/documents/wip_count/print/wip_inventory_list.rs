//! «Інвентаризаційний опис незавершеного виробництва» is the default form of `production.wip_count`
//! (Положення про інвентаризацію активів та зобов'язань, наказ Мінфіну від 02.09.2014 № 879,
//! розд. III п. 4.6: the name of the item (part, unit), the stage of processing, the degree of
//! completion, the quantity; the list ends with the number of its lines and the total in words;
//! signatures of the chair and the members of the commission and of the materially responsible
//! person).
//!
//! The form also carries the basis (the head's order that set up the commission, розд. II п. 1) and
//! the dates of the count. It has the two receipts of the materially responsible person: before the
//! count, that every document on the assets has been handed to the accounts department (розд. II
//! п. 6 абз. 2); after it, that the count was made in their presence and they have no claims to the
//! commission (п. 18); when the person changes, one signs for the handover and the other for the
//! receipt. It also shows the quantity according to the records, the difference and the
//! results of the count: the shortage and the surplus at the planned cost.
//!
//! The list names the valuation that the division's WIP method made ([`Valuation`]): a sum entered
//! by hand is not a sum at planned prices, and the column of the planned price is there only when
//! some sum of the list comes from it (ст. 9 ч. 2 Закону № 996-XIV: the content of the operation).

use std::collections::BTreeSet;

use module_sdk_ledger::kinds::{Division, ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::count_receipt::{self, CountReceipt};
use module_sdk_ledger::print::{commission, format};
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::print::{words, words::Gender};

use module_sdk_ledger::print::data::Frame;
use module_sdk_ledger::typed::{FieldSet, Ref};
use serde::Serialize;

use crate::documents::WIP_COUNT;
use crate::documents::wip_count::{Completion, ITEMS, MANUAL, WipCountHeader, WipCountTables};
use crate::model::divisions::{self, WipMethod};
use crate::print::common::{cell, document, item_text, name, shown};
use module_sdk_ledger::print::data::{PersonLine, Signature};

/// The data of the form (`templates/wip_list.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WipListData<'a> {
    frame: Frame,
    title: &'a str,
    number: &'a str,
    date: String,
    org: &'a Party,
    info: Vec<(&'a str, String)>,
    receipt_before: &'a str,
    receipts_after: Vec<CountReceipt>,
    responsible_signature: Vec<Value>,
    lines: Table,
    summary: String,
    results: String,
    note: String,
    signatures: Vec<Value>,
}

pub const WIP_INVENTORY_LIST: &str = "production.wip_inventory_list";
const TITLE: &str = "Інвентаризаційний опис незавершеного виробництва";
const TEMPLATE: &str = include_str!("../../../../templates/wip_list.typ");

pub struct WipInventoryList;

/// A quantity with its amount.
#[derive(Clone, Copy, Default)]
struct Sum {
    qty: Qty,
    amount: Amount,
}

impl Sum {
    fn add(&mut self, qty: Qty, amount: Amount) {
        self.qty += qty;
        self.amount += amount;
    }
}

/// How the sums of the list were made: the WIP method of the division on the date of the count.
struct Valuation {
    method: WipMethod,
    /// The sums of the table «Ручна оцінка за статтями» by article, for the manual method.
    articles: Vec<(String, Amount)>,
}

impl Valuation {
    fn of(
        ctx: &PrintCtx<'_>,
        doc: &Document,
        division: Option<Ref<Division>>,
    ) -> Result<Valuation> {
        let method = divisions::settings(&**ctx, &doc.org, division, doc.date)?.wip_method;
        let articles = if method == WipMethod::Manual {
            sums_by_article(ctx, doc)?
        } else {
            Vec::new()
        };
        Ok(Valuation { method, articles })
    }

    /// Whether the sums of the rows come from the planned cost.
    fn by_plan(&self) -> bool {
        match self.method {
            WipMethod::PlannedCost | WipMethod::DirectPlanned => true,
            WipMethod::Materials | WipMethod::Manual | WipMethod::None => false,
        }
    }

    /// The total of the list with the basis of its valuation; blank when the division values no WIP.
    fn total(&self, amount: Amount) -> String {
        let basis = match self.method {
            WipMethod::PlannedCost => "за плановими цінами",
            WipMethod::DirectPlanned => "за прямими статтями планової собівартості",
            WipMethod::Materials => "за вартістю сировини й матеріалів",
            WipMethod::Manual => "за оцінкою комісії (за статтями витрат)",
            WipMethod::None => return String::new(),
        };
        format!(
            ", на суму {basis} {} грн ({})",
            format::amount(amount),
            words::words_uah(amount),
        )
    }

    /// How the sums were made and what the closing does with them.
    fn note(&self, has_differences: bool) -> String {
        let how = match self.method {
            WipMethod::PlannedCost => {
                "Суму оцінено за плановою собівартістю: матеріальні статті — повністю, інші — за ступенем готовності."
                    .to_string()
            }
            WipMethod::DirectPlanned => {
                "Суму оцінено за прямими статтями планової собівартості: матеріальні — повністю, інші прямі — за ступенем готовності."
                    .to_string()
            }
            WipMethod::Materials => {
                "Суму оцінено за вартістю сировини й матеріалів в обробці; де її не вказано — за матеріальною статтею планової собівартості."
                    .to_string()
            }
            WipMethod::Manual => self.manual_note(),
            WipMethod::None => {
                "Незавершене виробництво підрозділу не оцінюють: витрати місяця йдуть на випуск."
                    .to_string()
            }
        };
        let mut note = vec![how];
        if has_differences && !self.by_plan() {
            note.push("Розбіжності оцінено за плановою собівартістю.".to_string());
        }
        if self.method != WipMethod::None {
            note.push(
                "Остаточну оцінку НЗВ визначає закриття місяця за методом підрозділу.".to_string(),
            );
        }
        note.join(" ")
    }

    fn manual_note(&self) -> String {
        if self.articles.is_empty() {
            return "Суму визначають вручну за статтями витрат.".to_string();
        }
        let articles: Vec<String> = self
            .articles
            .iter()
            .map(|(article, amount)| format!("{article} — {}", format::amount(*amount)))
            .collect();
        format!(
            "Суму визначено вручну за статтями витрат, грн: {}.",
            articles.join("; ")
        )
    }
}

/// The manual estimate of the counted products by article, in the order of the rows.
fn sums_by_article(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Vec<(String, Amount)>> {
    let counted: BTreeSet<Ref<Item>> = doc
        .table_draft(ITEMS)
        .strict()?
        .iter()
        .filter_map(|row| row.product)
        .collect();
    let mut sums: Vec<(Ref<ExpenseItem>, Amount)> = Vec::new();
    for row in doc.table_draft(MANUAL).strict()? {
        let (Some(product), Some(article)) = (row.product, row.expense_item) else {
            continue;
        };
        if !counted.contains(&product) {
            continue;
        }
        let amount = shown(row.amount);
        match sums.iter_mut().find(|(known, _)| *known == article) {
            Some((_, sum)) => *sum += amount,
            None => sums.push((article, amount)),
        }
    }

    sums.into_iter()
        .map(|(article, sum)| Ok((name(ctx, Some(article))?, sum)))
        .collect()
}

/// The rows of the count and their sums.
struct Counted {
    table: Table,
    lines: usize,
    fact: Sum,
    shortage: Sum,
    surplus: Sum,
}

impl Counted {
    /// The rows of the count; `by_plan` when their sums come from the planned cost. The planned
    /// price is a column then, and also when a difference is valued by it.
    fn of(ctx: &PrintCtx<'_>, doc: &Document, by_plan: bool) -> Result<Counted> {
        let rows = doc.table_draft(ITEMS).strict()?;
        let has_differences = rows
            .iter()
            .any(|row| row.deviation.is_some_and(|d| !d.is_zero()));
        let shows_price = by_plan || has_differences;
        let mut columns = vec![
            Col::center("№"),
            Col::text("Найменування виробу (деталі, вузла)", 2),
            Col::text("Стадія / операція", 1),
            Col::number("Ступінь готовності, %"),
            Col::center("Од. вим."),
            Col::number("За обліком"),
            Col::number("Фактично"),
        ];
        if shows_price {
            columns.push(Col::number("Планова ціна"));
        }
        columns.push(Col::number("Сума, грн"));
        columns.push(Col::number("Розбіжність (+ лишок, − нестача)"));
        let mut table = Table::new(columns).numbers();
        let (mut fact, mut shortage, mut surplus) =
            (Sum::default(), Sum::default(), Sum::default());
        for (i, row) in rows.iter().enumerate() {
            let item = item_text(ctx, row.product)?;
            let qty = shown(row.qty);
            let amount = shown(row.amount);
            fact.add(qty, amount);
            // The difference of a counted row against the quantity according to the records.
            let difference = row
                .deviation
                .filter(|deviation| !deviation.is_zero())
                .zip(row.difference_amount);
            if let Some((deviation, amount)) = difference {
                let sum = if deviation.is_negative() {
                    &mut shortage
                } else {
                    &mut surplus
                };
                sum.add(deviation.abs(), amount.abs());
            }
            let completion = Completion::of_row(row.completion).percent();
            let mut cells = vec![
                (i + 1).to_string(),
                item.name,
                shown(row.stage.clone()),
                format::decimal(completion.decimal(), 0, 2),
                item.unit,
                cell(row.book_qty, format::qty),
                format::qty(qty),
            ];
            if shows_price {
                // A product without a planned cost has no price: a zero would be a false one.
                let price = row.planned_price.filter(|price| !price.is_zero());
                cells.push(cell(price, format::price));
            }
            cells.push(format::amount(amount));
            cells.push(cell(difference, |(deviation, amount)| {
                format!("{} / {}", format::qty(deviation), format::amount(amount))
            }));
            table.row(cells);
        }
        table.fit_width(data::PORTRAIT_WIDTH_MM);
        Ok(Counted {
            table,
            lines: rows.len(),
            fact,
            shortage,
            surplus,
        })
    }

    fn has_differences(&self) -> bool {
        self.shortage.qty.is_positive() || self.surplus.qty.is_positive()
    }

    /// The shortage and the surplus in words; blank without differences.
    fn results(&self) -> String {
        let results: Vec<String> = [("нестача", self.shortage), ("лишок", self.surplus)]
            .into_iter()
            .filter(|(_, sum)| sum.qty.is_positive())
            .map(|(what, sum)| {
                format!(
                    "{what} {} од. на суму {} грн",
                    format::qty(sum.qty),
                    format::amount(sum.amount)
                )
            })
            .collect();
        if results.is_empty() {
            return String::new();
        }
        format!("Результати інвентаризації: {}.", results.join("; "))
    }
}

impl PrintForm for WipInventoryList {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(WIP_INVENTORY_LIST, TITLE)
            .document(WIP_COUNT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = WipCountHeader::read_draft(&doc.header).strict()?;
        let valuation = Valuation::of(ctx, doc, h.division)?;
        let counted = Counted::of(ctx, doc, valuation.by_plan())?;
        let lines = module_sdk_ledger::kernel::count::len_u64(counted.lines);
        // The materially responsible person signs separately, not as a commission member. The name
        // comes from the person card, and the position is the one on the date of the count.
        let responsible = module_sdk_ledger::people::signatory_of(ctx, h.responsible, doc.date)?;
        let members =
            commission::members_of(ctx, &doc.table(WipCountTables::F.commission)?, doc.date)?;
        let signatures = commission::signatures(&members);
        let mvo = Signature::of("Матеріально відповідальна особа", responsible.as_ref());
        let data = WipListData {
            frame: Frame::document(ctx, doc, TITLE),
            title: TITLE,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            info: vec![
                ("Підрозділ", name(ctx, h.division)?),
                (
                    "Матеріально відповідальна особа",
                    PersonLine::of(responsible.as_ref()).to_string(),
                ),
                (
                    "Підстава",
                    commission::order_basis(h.order_number.as_deref(), h.order_date),
                ),
                ("Дата інвентаризації", format::date(doc.date)),
                (
                    "Інвентаризацію розпочато / закінчено",
                    format!(
                        "{} / {}",
                        date_or_line(h.start_date),
                        date_or_line(h.end_date),
                    ),
                ),
            ],
            // Положення № 879, розд. II п. 6 абз. 2
            receipt_before: "До початку проведення інвентаризації всі видаткові та прибуткові \
                документи на незавершене виробництво здано в бухгалтерію, і всі цінності, що \
                надійшли під мою (нашу) відповідальність, оприбутковано, а ті, що вибули, — списано.",
            // Положення № 879, розд. II п. 18
            receipts_after: count_receipt::after_count(ctx, h.responsible, &doc.comment, doc.date)?,
            responsible_signature: vec![mvo.to_json()],
            results: counted.results(),
            summary: format!(
                "Усього за описом: кількість порядкових номерів — {} ({}), загальна кількість одиниць фактично — {}{}.",
                lines,
                words::number_in_words(lines, Gender::Masculine),
                format::qty(counted.fact.qty),
                valuation.total(counted.fact.amount),
            ),
            note: valuation.note(counted.has_differences()),
            lines: counted.table,
            signatures,
        };
        data::source(TEMPLATE, &data, data::document_file_name(TITLE, doc))
    }
}

/// A header date, or a line for writing it in by hand when it is blank.
fn date_or_line(date: Option<chrono::NaiveDate>) -> String {
    match date {
        Some(d) => format::date(d),
        None => "____________".to_string(),
    }
}
