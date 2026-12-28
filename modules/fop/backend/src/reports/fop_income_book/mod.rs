//! «Книга обліку доходів» `fop.income_book`: the free form of пп. 296.1.1 ПКУ with the columns of
//! the former form of наказ № 579, by day, month or document, with monthly, quarterly and annual
//! totals and the limit of the group; on the screen also by counterparty (`by_counterparty`).

mod by_counterparty;

pub mod print {
    pub mod fop_income_book_form;
}

use std::collections::BTreeMap;

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, ReportRow as TypedRow, ReportRowValues};

use super::params::{BookMode, IncomeBookParams, YearParams, value_of};
use super::{in_order, nz, payer_line, read_year, year_range};
use crate::calculators::agent_money::CorrectedPayment;
use crate::model::rates::YearRates;
use crate::model::status::{RateClass, Timeline, org_kind};
use crate::model::visibility::for_single_tax;
use crate::queries::opening::Opening;
use crate::queries::{income, limit};
use crate::registers::fop_income::IncomeKind;

/// Registers the report and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.report(IncomeBook);
    m.menu(Menu::place(
        ItemRef::report(IncomeBook::CODE),
        Placement::new("reporting", "regulatory", 30)
            .label("Книга обліку доходів")
            // A legal entity keeps its income in the accounting, not in the book of a ФОП (абз. 5
            // п. 296.1 ПКУ).
            .label_when(
                crate::model::visibility::for_legal_single(),
                "Облік доходів платника єдиного податку",
            )
            .visible(for_single_tax()),
    ));
    print::fop_income_book_form::register(m);
}

/// «Книга обліку доходів»: the free form of пп. 296.1.1 ПКУ with the columns of
/// the former form of наказ № 579.
pub struct IncomeBook;

impl IncomeBook {
    /// Report code.
    pub const CODE: &'static str = "fop.income_book";
}

/// A row of the book: the columns of the former form of наказ № 579.
#[derive(TypedRow, Debug, Clone, Default, PartialEq)]
struct BookRow {
    #[column(label = "Дата")]
    date: Option<String>,
    #[column(label = "Сума доходу, грн")]
    income: Option<Amount>,
    #[column(label = "Повернення коштів (передоплати), грн")]
    refund: Option<Amount>,
    #[column(label = "Дохід за ставкою 15 %, грн")]
    excess: Option<Amount>,
    #[column(label = "Усього дохід, грн")]
    total: Option<Amount>,
    #[column(label = "Первинні документи", kind = "text")]
    documents: Option<String>,
    #[column(label = "Контрагент")]
    counterparty: Option<String>,
    #[column(label = "Довідково: пасивні доходи, грн")]
    passive: Option<Amount>,
}

impl BookRow {
    /// Labels the row with a date.
    fn dated(mut self, date: impl Into<String>) -> Self {
        self.date = Some(date.into());
        self
    }
}

/// A row of the book with its cells in the order of the book before the structures: the
/// amounts, then the date, the documents and the counterparty.
fn typed_row(level: u32, line: &BookRow) -> ReportRow {
    let f = BookRow::F;
    in_order(
        super::typed_row(level, line),
        &[
            f.income.name(),
            f.refund.name(),
            f.excess.name(),
            f.total.name(),
            f.passive.name(),
            f.date.name(),
            f.documents.name(),
            f.counterparty.name(),
        ],
    )
}

/// The column of the income over the limit: 15 % for a ФОП, the double rate for a legal entity
/// (п. 293.4, 293.5 ПКУ).
fn excess_label(legal: bool) -> &'static str {
    if legal {
        "Дохід за подвійною ставкою, грн"
    } else {
        "Дохід за ставкою 15 %, грн"
    }
}

/// The columns of the book of the payer.
fn columns_of(legal: bool) -> Vec<Column> {
    let mut columns = BookRow::columns();
    let excess = BookRow::F.excess.name();
    for column in columns.iter_mut().filter(|column| column.key == excess) {
        column.label = excess_label(legal).to_string();
    }
    columns
}

/// The cells of a row of the book that lead to its document; the documents cell is the one marked
/// as a link.
fn drill_columns() -> [&'static str; 5] {
    let f = BookRow::F;
    [
        f.income.name(),
        f.refund.name(),
        f.excess.name(),
        f.total.name(),
        f.documents.name(),
    ]
}

#[derive(Default, Clone)]
struct BookSums {
    income: Amount,
    refund: Amount,
    excess: Amount,
    passive: Amount,
}

impl BookSums {
    fn add(&mut self, m: &StoredMovement) -> Result<()> {
        let r = income::record(m)?;
        let a = r.amount;
        if r.kind == IncomeKind::Passive {
            self.passive += a;
        } else if r.kind == IncomeKind::Refund {
            // The returned advance is shown in its column without a sign and subtracted in
            // «Усього» (the book is a free form of п. 296.1 абз. 1 ПКУ; the returned
            // advance is no income, пп. 5 п. 292.11).
            self.refund += a;
        } else if r.kind.is_income() {
            if r.rate_class.is_some_and(RateClass::is_excess) {
                self.excess += a;
            } else {
                self.income += a;
            }
        }
        Ok(())
    }

    fn plus(&mut self, o: &BookSums) {
        self.income += o.income;
        self.refund += o.refund;
        self.excess += o.excess;
        self.passive += o.passive;
    }

    fn total(&self) -> Amount {
        self.income - self.refund + self.excess
    }

    fn line(&self) -> BookRow {
        BookRow {
            income: nz(self.income),
            refund: nz(self.refund),
            excess: nz(self.excess),
            total: nz(self.total()),
            passive: nz(self.passive),
            ..Default::default()
        }
    }

    fn row(&self, level: u32) -> ReportRow {
        typed_row(level, &self.line())
    }
}

impl Report for IncomeBook {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(Self::CODE, "Книга обліку доходів")
            .keywords(&[
                "дохід за контрагентами",
                "доходи за замовниками",
                "дохід за договорами",
                "дохід від покупця",
            ])
            .params(IncomeBookParams::field_metas())
            // Chronological entries of the book (пп. 296.1.1 ПКУ): rows are not sorted.
            .sortable(false)
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let (org, year) = read_year(params)?;
        // A blank or unknown mode means by day.
        let mode = match module_sdk_ledger::report::params_object(params) {
            Ok(p) => IncomeBookParams::read_draft(&p).strict()?.mode,
            // saturate: params that are not an object choose no mode, so by day
            Err(_) => None,
        }
        // saturate: a blank mode is by day (the comment above)
        .unwrap_or(BookMode::Daily);
        let t = Timeline::load(ctx, &org)?;
        let (from, to) = year_range(year);
        let movements = income::income_rows(ctx, &org, from, to)?;
        let opening = crate::queries::opening::of_year(ctx, &org, year)?;
        let columns = columns_of(org_kind(ctx, &org)? == OrgKind::Legal);
        let payer = payer_line(ctx, &org, &t, year)?;
        let notices = crate::queries::commission_twice::notices(ctx, &org, from, to)?;

        if mode == BookMode::Counterparties {
            let view = by_counterparty::view(ctx, org, year, &movements, opening.as_ref())?;
            let columns = by_counterparty::columns(columns);
            let mut r = ReportResult::new("Книга обліку доходів", payer, columns);
            r.notices(notices);
            r.totals = view.year.row(0).cells;
            r.rows = view.rows;
            return Ok(r);
        }

        let mut book = Book {
            ctx,
            names: ctx.names(),
            mode,
            movements,
            opening,
            rows: Vec::new(),
            quarter: BookSums::default(),
            year: BookSums::default(),
        };
        for period in year.first_period().through(year.last_period()) {
            book.month(period)?;
            book.before_start(period);
            if period.is_quarter_end() {
                book.quarter_totals(period);
            }
        }
        let line = book.year.line().dated("Разом за рік");
        book.rows.push(typed_row(0, &line).style(RowStyle::Total));

        let mut r = ReportResult::new("Книга обліку доходів", payer, columns);
        r.notices(notices);
        r.totals = book.year.row(0).cells;
        r.rows = book.rows;
        r.rows.extend(limit_row(ctx, org, &t, year)?);
        Ok(r)
    }
}

/// The book of a year while its rows are written, month by month.
struct Book<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    names: module_sdk_ledger::Names<'a>,
    mode: BookMode,
    movements: Vec<StoredMovement>,
    /// The income before the start of accounting in the program (document «Вступні дані ФОП»): one
    /// line in the quarter it belongs to.
    opening: Option<Opening>,
    rows: Vec<ReportRow>,
    quarter: BookSums,
    year: BookSums,
}

impl Book<'_, '_> {
    /// The entries of a month grouped by the mode, and the total of the month.
    fn month(&mut self, period: Period) -> Result<()> {
        let mut entries: BTreeMap<(Date, i64, String), Vec<&StoredMovement>> = BTreeMap::new();
        for m in &self.movements {
            if !period.contains(m.moment.date) {
                continue;
            }
            let key = match self.mode {
                BookMode::Documents => (m.moment.date, m.moment.seq, m.recorder_id.to_string()),
                BookMode::Monthly => (period.first_day(), 0, String::new()),
                // By counterparty the book has no months (`by_counterparty`).
                BookMode::Daily | BookMode::Counterparties => (m.moment.date, 0, String::new()),
            };
            entries.entry(key).or_default().push(m);
        }
        if entries.is_empty() {
            return Ok(());
        }

        let mut month = BookSums::default();
        let mut rows = Vec::new();
        for ((date, _, _), movements) in &entries {
            let label = if self.mode == BookMode::Monthly {
                period.label_ua()
            } else {
                module_sdk_ledger::kernel::format_date_ua(*date)
            };
            let (row, sums) = self.entry(label, movements)?;
            rows.push(row);
            month.plus(&sums);
        }
        let line = month
            .line()
            .dated(format!("Разом за {}", period.label_ua()));
        rows.push(typed_row(0, &line).style(RowStyle::Total));
        self.rows.extend(rows);
        self.quarter.plus(&month);
        self.year.plus(&month);
        Ok(())
    }

    /// An entry of the book: it leads to its document, or opens the documents it is made of.
    fn entry(&self, label: String, movements: &[&StoredMovement]) -> Result<(ReportRow, BookSums)> {
        let mut sums = BookSums::default();
        let mut documents: Vec<(Id, String)> = Vec::new();
        let mut parties: Vec<String> = Vec::new();
        for m in movements {
            sums.add(m)?;
            if !documents.iter().any(|(id, _)| *id == m.recorder_id) {
                // saturate: a document without a title (deleted) shows blank
                let title = self.ctx.document_title(&m.recorder_id)?.unwrap_or_default();
                let title = match m.attr::<CorrectedPayment>()? {
                    Some(of) => format!(
                        "{title} (уточнює оплату від {})",
                        module_sdk_ledger::kernel::format_date_ua(of.paid)
                    ),
                    None => title,
                };
                documents.push((m.recorder_id, title));
            }
            if let Some(party) = self.party(m)?
                && !parties.contains(&party)
            {
                parties.push(party);
            }
        }
        let titles: Vec<&str> = documents.iter().map(|(_, title)| title.as_str()).collect();
        let line = BookRow {
            documents: Some(titles.join("; ")),
            counterparty: Some(parties.join("; ")),
            ..sums.line().dated(label)
        };
        let row = typed_row(0, &line);
        if let [(only, _)] = documents.as_slice() {
            return Ok((to_document(row, *only), sums));
        }
        let mut row = row;
        for (id, title) in &documents {
            row = row.child(self.document(*id, title, movements)?);
        }
        Ok((row, sums))
    }

    /// The part of an entry that one document makes.
    fn document(&self, id: Id, title: &str, movements: &[&StoredMovement]) -> Result<ReportRow> {
        let mut sums = BookSums::default();
        let mut party = String::new();
        for m in movements.iter().filter(|m| m.recorder_id == id) {
            sums.add(m)?;
            if let Some(name) = self.party(m)? {
                party = name;
            }
        }
        let line = BookRow {
            documents: Some(title.to_string()),
            counterparty: Some(party),
            ..sums.line()
        };
        Ok(to_document(typed_row(1, &line), id))
    }

    fn party(&self, m: &StoredMovement) -> Result<Option<String>> {
        let counterparty = income::record(m)?.counterparty;
        Ok(counterparty.map(|c| self.names.get(&c.id().to_string())))
    }

    /// The income of a quarter before the start of accounting, in the month of its last day.
    fn before_start(&mut self, period: Period) {
        let Some(opening) = &self.opening else {
            return;
        };
        for q in opening.quarters.iter().filter(|q| period.contains(q.as_of)) {
            let sums = BookSums {
                income: q.income,
                excess: q.excess,
                ..Default::default()
            };
            let line = BookRow {
                documents: Some(format!(
                    "Вступні дані єдиного податку {} від {}",
                    opening.number,
                    module_sdk_ledger::kernel::format_date_ua(opening.start)
                )),
                ..sums.line().dated(format!(
                    "Дохід {} кварталу до початку обліку в програмі",
                    q.quarter
                ))
            };
            let f = BookRow::F;
            self.rows.push(typed_row(0, &line).drill_row(
                f.documents.name(),
                &[f.income.name(), f.excess.name(), f.total.name()],
                &Drill::document(opening.doc),
            ));
            self.quarter.plus(&sums);
            self.year.plus(&sums);
        }
    }

    /// The totals of the quarter and from the start of the year, once there is income.
    fn quarter_totals(&mut self, period: Period) {
        let quarter = std::mem::take(&mut self.quarter);
        if self.year.total().is_zero() {
            return;
        }
        for line in [
            quarter
                .line()
                .dated(format!("Разом за {} квартал", period.quarter())),
            self.year
                .line()
                .dated("Наростаючим підсумком з початку року"),
        ] {
            self.rows.push(typed_row(0, &line).style(RowStyle::Total));
        }
    }
}

fn to_document(row: ReportRow, id: Id) -> ReportRow {
    row.drill_row(
        BookRow::F.documents.name(),
        &drill_columns(),
        &Drill::document(id),
    )
}

/// The limit of the group and what is left of it.
fn limit_row(
    ctx: &ReadCtx<'_>,
    org: Id,
    t: &Timeline,
    year: module_sdk_ledger::kernel::Year,
) -> Result<Option<ReportRow>> {
    let (_, to) = year_range(year);
    let rates = YearRates::load(ctx, year)?;
    let state = limit::limit_state(ctx, &org, t, &rates, year, to)?;
    let (Some(limit), Some(group)) = (state.limit, state.group) else {
        return Ok(None);
    };
    let line = BookRow {
        income: nz(limit),
        total: nz(limit - state.income),
        ..BookRow::default().dated(format!("Ліміт групи {group} / залишок ліміту"))
    };
    let row = in_order(super::typed_row(0, &line), &[BookRow::F.date.name()])
        .style(RowStyle::Total)
        .drill(
            BookRow::F.income.name(),
            Drill::report(
                super::LimitMonitor::CODE,
                value_of(&YearParams::of(org, year)),
            ),
        );
    Ok(Some(row))
}
