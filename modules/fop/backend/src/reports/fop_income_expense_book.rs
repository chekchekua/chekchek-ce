//! «Облік доходів і витрат» `fop.income_expense_book`: income and paid expenses by date, with
//! monthly and annual totals.
//!
//! * A FOP of the 3rd group that is a VAT payer uses the typical form of наказ Мінфіну від
//!   30.11.2022 № 405 (п. 296.1 абз. 2 ПКУ, LAW): розділ I «Доходи» (графи 1–10) and розділ II
//!   «Витрати» (графи 1–8), records by day (Порядок, розд. I п. 6: «за підсумками робочого дня»),
//!   without VAT (розд. I п. 10); expenses are recorded when paid. The parameter `section` chooses
//!   the section.
//! * An entrepreneur on the general system uses Типова форма № 261 (наказ Мінфіну від 13.05.2021
//!   № 261): one list of income and expenses by the графи 1–11, without the VAT of a VAT payer
//!   (п. 177.3 ПКУ), of the days of the general system.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::params_object;
use module_sdk_ledger::typed::FieldSet;

use super::params::{IncomeExpenseParams, Section405};
use super::{payer_line, read_year, year_range};
use module_sdk_ledger::kinds::Tax;
use module_sdk_ledger::typed::{RegisterRecord, ReportRow as TypedRow, ReportRowValues};

use crate::calculators::goods_expense::Books;
use crate::calculators::supplier_expense::former_rule_through;
use crate::closing::LEASE_DEPRECIATION;
use crate::model::status::{Group, RateClass, Timeline};
use crate::model::visibility::for_fop;
use crate::queries::general::{ExpenseDays, esv_expense_months};
use crate::queries::income;
use crate::registers::EXPENSE;
use crate::registers::fop_expense::{ExpenseKind, ExpenseRecord};
use crate::registers::fop_income::IncomeKind;

/// A row of «Облік доходів і витрат»: the графи 1–11 of the form of Порядок № 261 (розд. II п. 1),
/// with the total of the expenses, the counterparty and the kind.
#[derive(TypedRow, Debug, Clone, Default, PartialEq)]
struct BookRow {
    #[column(label = "1. Дата")]
    date: Option<String>,
    #[column(label = "2. Дохід, грн")]
    income: Option<Amount>,
    #[column(
        label = "3. Повернуто, грн",
        hint = "Кошти, повернуті за товари, роботи, послуги, і повернута передплата"
    )]
    refund: Option<Amount>,
    #[column(label = "4. Дохід без повернень, грн", hint = "Графа 2 мінус графа 3")]
    income_net: Option<Amount>,
    #[column(label = "5. Документ", kind = "text")]
    documents: Option<String>,
    #[column(
        label = "6. Товари й матеріали, грн",
        hint = "Вартість придбаних товарів і матеріалів, оплачених і проданих чи використаних у діяльності"
    )]
    goods: Option<Amount>,
    #[column(label = "7. Оплата праці, грн")]
    labour: Option<Amount>,
    #[column(
        label = "8. Податки, внески, грн",
        hint = "Податки, збори, єдиний внесок і платежі за ліцензії та дозволи"
    )]
    taxes: Option<Amount>,
    #[column(label = "9. Інші витрати, грн")]
    other: Option<Amount>,
    #[column(label = "10. Амортизація, грн")]
    depreciation: Option<Amount>,
    #[column(label = "Витрати разом, грн", hint = "Сума граф 6–10")]
    expense: Option<Amount>,
    #[column(
        label = "11. Чистий дохід, грн",
        hint = "Графа 4 мінус витрати граф 6–10"
    )]
    net: Option<Amount>,
    #[column(label = "Контрагент")]
    counterparty: Option<String>,
    #[column(label = "Вид")]
    kind: Option<String>,
}

/// A row of розділ I «Доходи» of the form of наказ Мінфіну № 405: the графи 1–10.
#[derive(TypedRow, Debug, Clone, Default, PartialEq)]
struct Form405IncomeRow {
    #[column(label = "1. Дата запису")]
    date: Option<String>,
    #[column(label = "2. Сума без ПДВ за продані товари (роботи, послуги), грн")]
    i2: Option<Amount>,
    #[column(label = "3. Сума повернутих коштів і передплати без ПДВ, грн")]
    i3: Option<Amount>,
    #[column(label = "4. Скоригована сума доходу (гр. 2 − гр. 3), грн")]
    i4: Option<Amount>,
    #[column(label = "5. Вартість безоплатно отриманих товарів (робіт, послуг) без ПДВ, грн")]
    i5: Option<Amount>,
    #[column(
        label = "6. Кредиторська заборгованість, за якою минув строк позовної давності, без ПДВ, грн"
    )]
    i6: Option<Amount>,
    #[column(label = "7. Сума від реалізації власної сільськогосподарської продукції, грн")]
    i7: Option<Amount>,
    #[column(label = "8. Всього (гр. 4 + гр. 5 + гр. 6 + гр. 7), грн")]
    i8: Option<Amount>,
    #[column(
        label = "9. Вид доходу, що оподатковується за ставкою 15 %",
        kind = "text"
    )]
    i9: Option<String>,
    #[column(label = "10. Сума доходу, що оподатковується за ставкою 15 %, грн")]
    i10: Option<Amount>,
}

/// A row of розділ II «Витрати» of the form of наказ Мінфіну № 405: the графи 1–8.
#[derive(TypedRow, Debug, Clone, Default, PartialEq)]
struct Form405ExpenseRow {
    #[column(label = "1. Дата запису")]
    date: Option<String>,
    #[column(
        label = "2. Види витрат на придбання товарів (робіт, послуг)",
        kind = "text"
    )]
    e2: Option<String>,
    #[column(label = "3. Сума витрат на придбання товарів (робіт, послуг) без ПДВ, грн")]
    e3: Option<Amount>,
    #[column(label = "4. Витрати на оплату праці найманих працівників, грн")]
    e4: Option<Amount>,
    #[column(label = "5. Сума сплаченого єдиного внеску, грн")]
    e5: Option<Amount>,
    #[column(label = "6. Витрати від виробництва власної сільськогосподарської продукції, грн")]
    e6: Option<Amount>,
    #[column(label = "7. Інші витрати, пов'язані з провадженням господарської діяльності, грн")]
    e7: Option<Amount>,
    #[column(label = "8. Всього (гр. 3 + гр. 4 + гр. 5 + гр. 6 + гр. 7), грн")]
    e8: Option<Amount>,
}

/// «Облік доходів і витрат» for VAT payers of the 3rd group (п. 296.1 абз. 2 ПКУ, наказ Мінфіну
/// № 405) and entrepreneurs on the general system (Типова форма № 261, наказ Мінфіну від 13.05.2021
/// № 261).
pub struct IncomeExpenseBook;

/// The title of the typical form of наказ Мінфіну № 405.
pub const FORM_405_TITLE: &str = "Типова форма, за якою здійснюється облік доходів і витрат фізичними особами — підприємцями — платниками єдиного податку третьої групи, які є платниками податку на додану вартість";

impl Report for IncomeExpenseBook {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of("fop.income_expense_book", "Облік доходів і витрат")
            .params(IncomeExpenseParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let (org, year) = read_year(params)?;
        let section = match params_object(params) {
            Ok(p) => IncomeExpenseParams::read_draft(&p).strict()?.section,
            // saturate: params that are not an object choose no section, so the report takes the
            // first one
            Err(_) => None,
        };
        let t = Timeline::load(ctx, &org)?;
        let (from, to) = year_range(year);
        if t.periods(from, to)
            .last()
            .is_some_and(|(_, _, s)| s.group == Some(Group::G3) && s.vat_payer)
        {
            let header = payer_line(ctx, &org, &t, year)?;
            return if section == Some(Section405::Expense) {
                form_405_expenses(ctx, &org, year, header)
            } else {
                form_405_income(ctx, &org, year, header)
            };
        }
        form_261(ctx, &org, &t, year)
    }
}

// --- the typical form № 261 --------------------------------------------------------

/// A line of the form № 261: a receipt or a paid expense, with the amounts the totals add up.
struct Line {
    moment: Moment,
    row: ReportRow,
    sums: Sums,
}

/// The amounts of the графи of the form № 261.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    income: Amount,
    refund: Amount,
    goods: Amount,
    labour: Amount,
    taxes: Amount,
    other: Amount,
    depreciation: Amount,
}

impl Sums {
    fn plus(&mut self, o: &Sums) {
        self.income += o.income;
        self.refund += o.refund;
        self.goods += o.goods;
        self.labour += o.labour;
        self.taxes += o.taxes;
        self.other += o.other;
        self.depreciation += o.depreciation;
    }

    fn expense(&self) -> Amount {
        self.goods + self.labour + self.taxes + self.other + self.depreciation
    }

    /// The expense of a record in its графа. A payment to a supplier by the former rule was for
    /// goods or services alike and stays in графа 6, where the goods taken out of it are.
    fn of_expense(rec: &ExpenseRecord, tax: &str, former: bool) -> Self {
        let mut sums = Sums::default();
        let of = match rec.kind {
            ExpenseKind::GoodsSold | ExpenseKind::GoodsCorrection => &mut sums.goods,
            ExpenseKind::Goods if former => &mut sums.goods,
            ExpenseKind::Salary => &mut sums.labour,
            ExpenseKind::Taxes if withheld(tax) => &mut sums.labour,
            ExpenseKind::Taxes => &mut sums.taxes,
            ExpenseKind::Depreciation => &mut sums.depreciation,
            ExpenseKind::Goods | ExpenseKind::Fees | ExpenseKind::Other => &mut sums.other,
        };
        *of += rec.amount;
        sums
    }

    fn row(&self, label: String) -> ReportRow {
        ReportRow::new(0)
            .cell("date", label)
            .amount("income", self.income)
            .amount("refund", self.refund)
            .amount("incomeNet", self.income - self.refund)
            .amount("goods", self.goods)
            .amount("labour", self.labour)
            .amount("taxes", self.taxes)
            .amount("other", self.other)
            .amount("depreciation", self.depreciation)
            .amount("expense", self.expense())
            .amount("net", self.income - self.refund - self.expense())
            .style(RowStyle::Total)
    }
}

/// Whether the tax is withheld from the pay of the employees: ПДФО and the military levy are a
/// part of the pay.
fn withheld(tax: &str) -> bool {
    [Tax::PDFO.code(), Tax::MILITARY_LEVY.code()].contains(&tax)
}

/// The code of the tax of a record; blank without one (or with a deleted card).
fn tax_code(ctx: &ReadCtx<'_>, rec: &ExpenseRecord) -> Result<String> {
    Ok(rec
        .tax
        .map(|id| ctx.catalog_item_opt(&id.id()))
        .transpose()?
        .flatten()
        .map(|i| i.code)
        // saturate: a record without the tax is of no tax
        .unwrap_or_default())
}

/// The income and the paid expenses in one list by time, with the totals of the months, the running
/// totals since 1 January (Порядок № 261, розд. II п. 4: «з наростаючим підсумком») and the total of
/// the year under the table.
fn form_261(ctx: &ReadCtx<'_>, org: &Id, t: &Timeline, year: Year) -> Result<ReportResult> {
    let (from, to) = year_range(year);
    let mut r = ReportResult::new(
        "Облік доходів і витрат",
        payer_line(ctx, org, t, year)?,
        BookRow::columns(),
    );
    r.notices(crate::queries::commission_twice::notices(
        ctx, org, from, to,
    )?);

    let names = ctx.names();
    let former = former_rule_through(ctx, org)?;
    let confirmed = Books::of(ctx, org, t)?.confirmed_by(ctx, to)?;
    // The book of the year in which the entrepreneur left or took the single tax holds the days of
    // the general system, as the tax does.
    let any_general = t
        .periods(from, to)
        .iter()
        .any(|(day, _, _)| t.general_on(*day));
    let days = ExpenseDays::of(ctx, org, to)?;
    let of_book = |day: Date| !any_general || days.hold(day);
    let mut lines = Vec::new();
    for m in income::income_rows(ctx, org, from, to)? {
        if of_book(income::effective_date(&m)?) {
            lines.extend(income_line(ctx, &names, &m)?);
        }
    }
    for m in expenses_of(ctx, org, from, to)? {
        if !of_book(m.moment.date) {
            continue;
        }
        // The closing step takes out of the expenses what the former rule put into them.
        let by_former_rule = former.is_some_and(|last| m.moment.date <= last)
            || m.source.as_str() == LEASE_DEPRECIATION;
        lines.push(expense_line(
            ctx,
            &names,
            &m,
            confirmed.of(&m)?,
            by_former_rule,
        )?);
    }
    let months = (year.first_period(), year.last_period());
    for (month, esv) in esv_expense_months(ctx, org, t, months)? {
        lines.push(own_esv_line(month, esv));
    }
    lines.sort_by_key(|line| line.moment);

    let mut of_year = Sums::default();
    for period in year.first_period().through(year.last_period()) {
        let mut of_month = Sums::default();
        let earlier = !r.rows.is_empty();
        let mut any = false;
        for line in lines.iter().filter(|l| period.contains(l.moment.date)) {
            any = true;
            of_month.plus(&line.sums);
            r.rows.push(line.row.clone());
        }
        of_year.plus(&of_month);
        if any {
            r.rows
                .push(of_month.row(format!("Разом за {}", period.label_ua())));
        }
        // The running total of the first month is the total of the month itself.
        if any && earlier {
            let last = module_sdk_ledger::kernel::format_date_ua(period.last_day());
            r.rows.push(of_year.row(format!("З 01.01 по {last}")));
        }
    }
    r.totals = of_year.row("Разом за рік".into()).cells;
    Ok(r)
}

/// The paid expenses of a period in time. The records of one moment go by their document and line:
/// the storage order changes when a document is posted again, and the book must not.
fn expenses_of(ctx: &ReadCtx<'_>, org: &Id, from: Date, to: Date) -> Result<Vec<StoredMovement>> {
    let mut movements = ctx.movements(
        &MovementQuery::new(EXPENSE, *org)
            .after(MomentBound::start_of_day(from))
            .through(MomentBound::end_of_day(to)),
    )?;
    movements.sort_by_key(|m| (m.moment, m.recorder_id, m.line_no));

    Ok(movements)
}

/// ЄСВ за себе in the expenses of the month (графа 8; пп. 177.4.3 ПКУ), by the same rule as in the
/// advance payment of ПДФО. One line a month: a payment may cover months of two years.
fn own_esv_line(month: Period, amount: Amount) -> Line {
    let last = month.last_day();
    let sums = Sums {
        taxes: amount,
        ..Sums::default()
    };
    let row = ReportRow::new(0)
        .cell("date", module_sdk_ledger::kernel::format_date_ua(last))
        .amount("taxes", amount)
        .amount("expense", amount)
        .cell(
            "documents",
            format!("Єдиний внесок за себе у витратах за {}", month.label_ua()),
        )
        .cell("kind", "Єдиний внесок за себе");
    Line {
        moment: Moment::end_of(last),
        sums,
        row,
    }
}

/// A receipt or a refund; passive income is not in the form.
fn income_line(
    ctx: &ReadCtx<'_>,
    names: &module_sdk_ledger::Names<'_>,
    m: &StoredMovement,
) -> Result<Option<Line>> {
    let rec = income::record(m)?;
    if rec.kind == IncomeKind::Passive {
        return Ok(None);
    }
    let amount = income::signed(&rec);
    let sums = if rec.kind == IncomeKind::Refund {
        Sums {
            refund: -amount,
            ..Sums::default()
        }
    } else {
        Sums {
            income: amount,
            ..Sums::default()
        }
    };

    // saturate: a document without a title (deleted) shows blank
    let title = ctx.document_title(&m.recorder_id)?.unwrap_or_default();
    let party = rec.counterparty.map(|c| names.get(&c.id().to_string()));
    let row = ReportRow::new(0)
        .cell(
            "date",
            module_sdk_ledger::kernel::format_date_ua(m.moment.date),
        )
        .amount("income", sums.income)
        .amount("refund", sums.refund)
        .amount("incomeNet", sums.income - sums.refund)
        .cell("documents", title)
        // saturate: a receipt without a counterparty has an empty cell
        .cell("counterparty", party.unwrap_or_default())
        .cell("kind", rec.kind.label())
        .drill_row(
            "documents",
            &["income", "refund"],
            &Drill::document(m.recorder_id),
        );
    Ok(Some(Line {
        moment: m.moment,
        row,
        sums,
    }))
}

fn expense_line(
    ctx: &ReadCtx<'_>,
    names: &module_sdk_ledger::Names<'_>,
    m: &StoredMovement,
    payments: &[Id],
    by_former_rule: bool,
) -> Result<Line> {
    let rec = ExpenseRecord::from_movement(m)?;
    let sums = Sums::of_expense(&rec, &tax_code(ctx, &rec)?, by_former_rule);

    // Goods sold: the document «що засвідчує факт оплати» is the payment to the supplier, not the
    // buyer's money that made them an expense.
    let documents = match payments {
        [] => std::slice::from_ref(&m.recorder_id),
        payments => payments,
    };
    let mut titles = Vec::new();
    for document in documents {
        titles.extend(ctx.document_title(document)?);
    }
    // The payee: the counterparty, or the employee paid wages.
    let payee = rec
        .counterparty
        .map(|c| c.id())
        .or(rec.employee.map(|e| e.id()))
        .map(|id| names.get(&id.to_string()));
    let kind = if rec.kind == ExpenseKind::Goods && m.source.as_str() == LEASE_DEPRECIATION {
        let of = if rec.gross.is_zero() {
            "ПДВ у ціні постачальника"
        } else if rec.gross.is_positive() {
            "послуги, оплачені на єдиному податку"
        } else {
            "оплата основного засобу"
        };
        format!("Виправлення: {of}")
    } else if rec.kind == ExpenseKind::GoodsCorrection && rec.amount.is_positive() {
        // The label of the kind is of the usual correction, which takes the unsold goods out.
        "Виправлення: вартість проданого товару".to_string()
    } else if rec.kind == ExpenseKind::Taxes && m.source.as_str() == LEASE_DEPRECIATION {
        "Виправлення: сплачений податок, який не є витратою".to_string()
    } else {
        expense_label(&rec, names)
    };
    // The sums lead to the document of the expense, the document cell to the one it names.
    let (main, named) = match payments.first() {
        Some(payment) => ("goods", *payment),
        None => ("documents", m.recorder_id),
    };
    let row = ReportRow::new(0)
        .cell(
            "date",
            module_sdk_ledger::kernel::format_date_ua(m.moment.date),
        )
        .amount("goods", sums.goods)
        .amount("labour", sums.labour)
        .amount("taxes", sums.taxes)
        .amount("other", sums.other)
        .amount("depreciation", sums.depreciation)
        .amount("expense", sums.expense())
        .cell("documents", titles.join("; "))
        // saturate: a payment without a payee (a bank fee) has an empty cell
        .cell("counterparty", payee.unwrap_or_default())
        .cell("kind", kind)
        .drill_row(
            main,
            &[
                "goods",
                "labour",
                "taxes",
                "other",
                "depreciation",
                "expense",
            ],
            &Drill::document(m.recorder_id),
        )
        .drill_cells(&["documents"], &Drill::document(named));
    Ok(Line {
        moment: m.moment,
        row,
        sums,
    })
}

// --- the typical form of наказ Мінфіну № 405 ---------------------------------------

/// The columns of розділ I «Доходи»: графа → key (the amounts of графи 2–8, 10).
const INCOME_COLS: [&str; 8] = ["i2", "i3", "i4", "i5", "i6", "i7", "i8", "i10"];

/// The columns of розділ II «Витрати» (the amounts of графи 3–8).
const EXPENSE_COLS: [&str; 6] = ["e3", "e4", "e5", "e6", "e7", "e8"];

/// The amounts of one day of a section and the drill-down documents.
#[derive(Default, Clone)]
struct Day {
    v: BTreeMap<&'static str, Amount>,
    kinds: Vec<String>,
    docs: Vec<Id>,
}

impl Day {
    fn add(&mut self, key: &'static str, a: Amount) {
        *self.v.entry(key).or_default() += a;
    }
    fn get(&self, key: &str) -> Amount {
        // saturate: a column without a value shows zero
        self.v.get(key).copied().unwrap_or_default()
    }
    fn label(&mut self, kind: &str) {
        if !kind.is_empty() && !self.kinds.iter().any(|k| k == kind) {
            self.kinds.push(kind.to_string());
        }
    }
    fn doc(&mut self, id: Id) {
        if !self.docs.contains(&id) {
            self.docs.push(id);
        }
    }
    fn merge(&mut self, o: &Day) {
        for (k, a) in &o.v {
            self.add(k, *a);
        }
    }
}

/// Графа 9 «вид доходу, що оподатковується за ставкою 15 %» (пп. 1, 3, 4 п. 293.4 ПКУ).
fn excess_kind(kind: IncomeKind) -> &'static str {
    match kind {
        IncomeKind::NonMonetary => "інший спосіб розрахунків (пп. 3 п. 293.4 ПКУ)",
        IncomeKind::Violation => {
            "діяльність, що не дає права на спрощену систему (пп. 4 п. 293.4 ПКУ)"
        }
        IncomeKind::Manual => "перевищення обсягу доходу або порушення умов (п. 293.4 ПКУ)",
        // A receipt over the limit.
        IncomeKind::Sale
        | IncomeKind::Other
        | IncomeKind::FreeGoods
        | IncomeKind::Refund
        | IncomeKind::Passive
        | IncomeKind::AgentFee
        | IncomeKind::Correction
        | IncomeKind::Committent
        | IncomeKind::EarlierAdvance
        | IncomeKind::OtherTaxes => "перевищення обсягу доходу (пп. 1 п. 293.4 ПКУ)",
    }
}

/// A year's rows by day, with monthly and annual totals.
fn day_rows(
    r: &mut ReportResult,
    year: Year,
    days: &BTreeMap<Date, Day>,
    row: impl Fn(String, &Day, RowStyle) -> ReportRow,
) {
    let mut total = Day::default();
    for period in year.first_period().through(year.last_period()) {
        let mut sum = Day::default();
        let mut any = false;
        for (d, day) in days.range(period.first_day()..=period.last_day()) {
            any = true;
            sum.merge(day);
            let mut out = row(d.format("%d.%m.%Y").to_string(), day, RowStyle::Normal);
            if let [one] = day.docs.as_slice() {
                out = out.drill_cells(&["date"], &Drill::document(*one));
            }
            r.rows.push(out);
        }
        if any {
            r.rows.push(row(
                format!("Разом за {}", period.label_ua()),
                &sum,
                RowStyle::Total,
            ));
        }
        total.merge(&sum);
    }
    let last = row("Разом за рік".into(), &total, RowStyle::Total);
    r.totals = row(String::new(), &total, RowStyle::Total).cells;
    r.rows.push(last);
}

/// Розділ I «Доходи» of the form № 405: гр. 2 is the income from the goods (works, services) sold,
/// without VAT; гр. 3 the refunds and returned prepayments, without VAT; гр. 4 = гр. 2 − гр. 3;
/// гр. 5 free goods; гр. 6 written-off payables (the book has no kind for them yet); гр. 7 own
/// agricultural produce (chekchek has no kind for it); гр. 8 = гр. 4 + 5 + 6 + 7; гр. 9–10 the kind
/// and the amount of the income at 15 % (пп. 1, 3, 4 п. 293.4 ПКУ), which is not in гр. 2–8.
fn form_405_income(
    ctx: &ReadCtx<'_>,
    org: &Id,
    year: Year,
    header: String,
) -> Result<ReportResult> {
    let mut r = ReportResult::new(
        FORM_405_TITLE,
        format!("Розділ I. Доходи — {header}"),
        Form405IncomeRow::columns(),
    );
    let (from, to) = year_range(year);
    r.notices(crate::queries::commission_twice::notices(
        ctx, org, from, to,
    )?);
    let mut days: BTreeMap<Date, Day> = BTreeMap::new();
    for m in income::income_rows(ctx, org, from, to)? {
        let rec = income::record(&m)?;
        if rec.kind == IncomeKind::Passive {
            continue;
        }
        let amount = rec.amount;
        let excess = rec.rate_class.is_some_and(RateClass::is_excess);
        let day = days.entry(m.moment.date).or_default();
        day.doc(m.recorder_id);
        match (rec.kind, excess) {
            (IncomeKind::Refund, true) => day.add("i10", -amount),
            (IncomeKind::Refund, false) => day.add("i3", amount),
            (k, true) => {
                day.add("i10", amount);
                day.label(excess_kind(k));
            }
            (IncomeKind::FreeGoods, false) => day.add("i5", amount),
            // The other income at the rate of the group.
            (
                IncomeKind::Sale
                | IncomeKind::Other
                | IncomeKind::Manual
                | IncomeKind::NonMonetary
                | IncomeKind::Violation
                | IncomeKind::Passive
                | IncomeKind::AgentFee
                | IncomeKind::Correction
                | IncomeKind::Committent
                | IncomeKind::EarlierAdvance
                | IncomeKind::OtherTaxes,
                false,
            ) => day.add("i2", amount),
        }
    }
    day_rows(&mut r, year, &days, |date, d, style| {
        let i4 = d.get("i2") - d.get("i3");
        let mut row = ReportRow::new(0).cell("date", date).style(style);
        for k in INCOME_COLS {
            let v = match k {
                "i4" => i4,
                "i8" => i4 + d.get("i5") + d.get("i6") + d.get("i7"),
                k => d.get(k),
            };
            row = row.amount(k, v);
        }
        row.cell("i9", d.kinds.join("; "))
    });
    Ok(r)
}

/// The kind of an expense in the book; the depreciation names its object (пп. 177.4.8 ПКУ).
fn expense_label(rec: &ExpenseRecord, names: &module_sdk_ledger::Names) -> String {
    match rec.asset {
        Some(asset) => format!(
            "{}: {}",
            rec.kind.label(),
            names.get(&asset.id().to_string())
        ),
        None => rec.kind.label().to_string(),
    }
}

/// Розділ II «Витрати» of the form № 405, by the date of the payment: гр. 2–3 are the kinds and the
/// amount of the purchased goods (works, services) without VAT; гр. 4 the employees' pay: the wages
/// paid, and the ПДФО and military levy withheld from them and paid to the budget (the accepted
/// reading: the withheld taxes are part of the wages); гр. 5 the ЄСВ paid; гр. 6 own agricultural
/// produce (none in chekchek); гр. 7 other expenses (bank services, other taxes, other); гр. 8 =
/// гр. 3 + … + гр. 7. The entrepreneur's own taxes (ЄП, ВЗ, ЄСВ за себе) are not expenses of the
/// book.
fn form_405_expenses(
    ctx: &ReadCtx<'_>,
    org: &Id,
    year: Year,
    header: String,
) -> Result<ReportResult> {
    let mut r = ReportResult::new(
        FORM_405_TITLE,
        format!("Розділ II. Витрати — {header}"),
        Form405ExpenseRow::columns(),
    );
    let (from, to) = year_range(year);
    let mut days: BTreeMap<Date, Day> = BTreeMap::new();
    for m in expenses_of(ctx, org, from, to)? {
        let rec = ExpenseRecord::from_reg_row(&m.row)?;
        let amount = rec.amount;
        let day = days.entry(m.moment.date).or_default();
        day.doc(m.recorder_id);
        let tax = tax_code(ctx, &rec)?;
        match rec.kind {
            ExpenseKind::Goods | ExpenseKind::GoodsSold | ExpenseKind::GoodsCorrection => {
                day.add("e3", amount);
                day.label(rec.kind.label());
            }
            ExpenseKind::Salary => day.add("e4", amount),
            // The withheld ПДФО and military levy go to the pay of the employees, ЄСВ to its column
            // (форма наказу Мінфіну № 405).
            ExpenseKind::Taxes if withheld(&tax) => day.add("e4", amount),
            ExpenseKind::Taxes if tax == Tax::ESV.code() => day.add("e5", amount),
            ExpenseKind::Taxes
            | ExpenseKind::Fees
            | ExpenseKind::Depreciation
            | ExpenseKind::Other => day.add("e7", amount),
        }
    }
    day_rows(&mut r, year, &days, |date, d, style| {
        let mut row = ReportRow::new(0)
            .cell("date", date)
            .cell("e2", d.kinds.join("; "))
            .style(style);
        for k in EXPENSE_COLS {
            let v = match k {
                "e8" => d.get("e3") + d.get("e4") + d.get("e5") + d.get("e6") + d.get("e7"),
                k => d.get(k),
            };
            row = row.amount(k, v);
        }
        row
    });
    Ok(r)
}

/// Where the report appears in the menu, in order. Registered with the report as `Menu::place`: the
/// metadata do not place the type.
pub(crate) fn placements() -> [Placement; 1] {
    [Placement::new("reporting", "regulatory", 31)
        .label("Облік доходів і витрат")
        .visible(for_fop())]
}
