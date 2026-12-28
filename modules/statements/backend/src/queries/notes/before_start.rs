//! Form № 5 of a year whose books started after 1 January. The form shows the movements of the
//! calendar year (ч. 1 ст. 13 Закону № 996-XIV), and the ledger has only those since the start.
//! The months before it come from the document «Обороти до початку обліку»:
//! * section V, the row 960 and the tax through 98 (1241) from its turnovers of classes 7 and 9;
//! * the other movements and the state on 1 January from its tab «Примітки (форма № 5)».
//!
//! What the ledger knows (the state at the end of the year, the totals) is never taken from the
//! document, and the form says so.

use chrono::NaiveDate;
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::year_frame::{PreStartData, PreStartPart, YearFrame};

use super::{EXPENSE_ROWS, INCOME_ROWS, row_of};
use crate::domain::table::TableValues;
use crate::model::edition::{Edition, TableDef};
use crate::model::forms::notes::Section;
use crate::queries::run::StatementPeriod;
use crate::rules::notices::StatementsNotice as N;
use module_sdk_ledger::acc;
use module_sdk_ledger::format::money;

/// The year of the form, the start of its books and what is entered about the months before it.
pub(super) struct BeforeStart {
    first: NaiveDate,
    last: NaiveDate,
    start: NaiveDate,
    to: NaiveDate,
    data: PreStartData,
}

/// What a cell of form № 5 shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shows {
    /// The state on 1 January.
    Begin,
    /// A movement of the year.
    Movement,
    /// What the program has: the state at the end of the year, a movement of classes 7 and 9, the
    /// depreciation of sections I and II.
    Known,
}

/// The columns of a row of the assets that add up to the state at the end of the year: the sign and
/// the column (the cost, then the wear).
const ASSET_BALANCE: &[(&str, &[(i8, &str)])] = &[
    ("14", &[(1, "3"), (1, "5"), (1, "6"), (-1, "8"), (1, "12")]),
    (
        "15",
        &[
            (1, "4"),
            (1, "7"),
            (-1, "9"),
            (1, "10"),
            (1, "11"),
            (1, "13"),
        ],
    ),
];

/// The same for a row of the provisions.
const PROVISION_BALANCE: &[(&str, &[(i8, &str)])] =
    &[("9", &[(1, "3"), (1, "4"), (-1, "6"), (-1, "7")])];

fn shows(section: Section, row: &str, column: &str) -> Shows {
    match (section, row, column) {
        (Section::Intangible | Section::FixedAssets, _, "3" | "4")
        | (Section::Provisions, _, "3")
        | (Section::ProfitTax, "1220" | "1230", _) => Shows::Begin,
        (Section::Intangible | Section::FixedAssets, _, "14" | "15")
        | (Section::CapitalInvestments, _, "4")
        | (Section::IncomeAndExpenses | Section::Cash, _, _)
        | (Section::Provisions, _, "9")
        | (Section::Inventories, _, "3")
        | (Section::Receivables, "940" | "950" | "952", _)
        | (Section::Shortages, "960" | "980", _)
        | (Section::ProfitTax, "1225" | "1235" | "1241", _)
        | (Section::DepreciationUse, "1300", _) => Shows::Known,
        _ => Shows::Movement,
    }
}

/// Whether the edition has the cell and the accountant can enter it: not a total, not a computed
/// column.
fn has_cell(def: &TableDef, row: &str, column: &str) -> bool {
    def.rows
        .iter()
        .any(|r| r.code == row && r.has_value() && r.formula.is_none())
        && def
            .columns
            .iter()
            .any(|c| c.key == column && c.formula.is_none())
}

impl BeforeStart {
    /// `None` if the books cover the year.
    pub(super) fn of(ctx: &ReadCtx<'_>, org: &Id, period: StatementPeriod) -> Result<Option<Self>> {
        let frame = YearFrame::of_date(ctx, org, period.to)?;
        let Some((first, last)) = frame.pre_start_range() else {
            return Ok(None);
        };
        if period.from != first || period.to <= last {
            return Ok(None);
        }
        Ok(Some(BeforeStart {
            first,
            last,
            start: frame.books_from(),
            to: period.to,
            data: frame.pre_start(ctx)?,
        }))
    }

    /// Adds the months before the start to the cells of a section.
    pub(super) fn add_to(
        &self,
        section: Section,
        ed: &Edition,
        def: &TableDef,
        t: &mut TableValues,
    ) {
        self.add_turnovers(section, t);
        if section == Section::DepreciationUse {
            t.add("1300", "3", self.depreciation(ed));
        }
        for n in &self.data.notes {
            if !has_cell(def, &n.row, &n.column) {
                continue;
            }
            match shows(section, &n.row, &n.column) {
                Shows::Begin => t.set(&n.row, &n.column, n.amount),
                Shows::Movement => t.add(&n.row, &n.column, n.amount),
                Shows::Known => {}
            }
            // The deferred tax is a part of the turnover of 98, which 1241 has whole.
            if section == Section::ProfitTax && matches!(n.row.as_str(), "1242" | "1243") {
                t.add("1241", "3", -n.amount);
            }
        }
    }

    /// The depreciation accrued before the start: column 10 of sections I and II.
    fn depreciation(&self, ed: &Edition) -> Amount {
        let assets = [Section::Intangible, Section::FixedAssets].map(|s| ed.table(s.code()));
        self.data
            .notes
            .iter()
            .filter(|n| n.column == "10")
            .filter(|n| {
                assets
                    .iter()
                    .flatten()
                    .any(|def| has_cell(def, &n.row, &n.column))
            })
            .map(|n| n.amount)
            .sum()
    }

    fn add_turnovers(&self, section: Section, t: &mut TableValues) {
        for r in &self.data.turnovers {
            let (account, income) = (r.account.as_str(), r.cr - r.dr);
            let on = |code: &str| account.starts_with(code);
            if section == Section::IncomeAndExpenses {
                add_income_or_expense(t, account, income);
            } else if section == Section::Shortages && on(acc::SHORTAGES_AND_SPOILAGE.code()) {
                t.add("960", "3", -income);
            } else if section == Section::ProfitTax && on(acc::INCOME_TAX.code()) {
                t.add("1241", "3", -income);
            }
        }
    }

    /// The rows of the document whose state on 1 January with the movements of the year is not the
    /// state at the end.
    pub(super) fn unbalanced_rows(&self, section: Section, t: &TableValues) -> Vec<Diagnostic> {
        let balances = if matches!(section, Section::Intangible | Section::FixedAssets) {
            ASSET_BALANCE
        } else if section == Section::Provisions {
            PROVISION_BALANCE
        } else {
            return Vec::new();
        };
        let mut rows: Vec<&str> = self.data.notes.iter().map(|n| n.row.as_str()).collect();
        rows.sort_unstable();
        rows.dedup();

        let mut out = Vec::new();
        for row in rows.into_iter().filter(|r| t.cells.contains_key(*r)) {
            for (end, parts) in balances {
                let sum: Amount = parts
                    .iter()
                    .map(|(sign, column)| {
                        let v = t.get(row, column);
                        if *sign < 0 { -v } else { v }
                    })
                    .sum();
                if sum != t.get(row, end) {
                    out.push(not_balanced(row, end, sum, t.get(row, end)));
                }
            }
        }
        out
    }

    /// The warning that the form has only the movements of the books.
    pub(super) fn missing(&self) -> Option<Diagnostic> {
        if self.data.has(&PreStartPart::Notes) {
            return None;
        }
        Some(
            Notice::new(
                N::NotesBeforeStartMissing,
                format!(
                    "Облік у програмі ведеться з {start}: рух за рік у розділах I, II, III, VII, VIII, XIII форми № 5 — лише за {start}–{to}, а графи «на початок року» — вступні залишки на {last}",
                    start = format_date_ua(self.start),
                    to = format_date_ua(self.to),
                    last = format_date_ua(self.last),
                ),
            )
            .cause(format!(
                "Якщо підприємство працювало до {}, внесіть на вкладці «Примітки (форма № 5)» документа «Обороти до початку обліку» рух з {} і залишки на цю дату за даними попередньої програми",
                format_date_ua(self.start),
                format_date_ua(self.first),
            ))
            .into(),
        )
    }

    /// The cells of the document that the form did not take.
    pub(super) fn not_taken(&self, ed: &Edition) -> Vec<Diagnostic> {
        self.data
            .notes
            .iter()
            .filter(|n| {
                !Section::ALL.iter().any(|s| {
                    ed.table(s.code())
                        .is_some_and(|def| has_cell(def, &n.row, &n.column))
                        && shows(*s, &n.row, &n.column) != Shows::Known
                })
            })
            .map(|n| {
                Notice::new(
                    N::NotesBeforeStartNotTaken,
                    format!(
                        "Рядок {} графу {} форми № 5 до початку обліку ({}) не враховано: такої клітинки у формі немає, це підсумок чи залишок на кінець року або програма бере її з обліку чи з вкладки «Доходи й витрати»",
                        n.row,
                        n.column,
                        money(n.amount)
                    ),
                )
                .into()
            })
            .collect()
    }
}

/// Section V: the income of 71–76 and the expenses of 94–97.
fn add_income_or_expense(t: &mut TableValues, account: &str, income: Amount) {
    if let Some(row) = row_of(INCOME_ROWS, account) {
        t.add(row, "3", income);
    }
    if let Some(row) = row_of(EXPENSE_ROWS, account) {
        t.add(row, "4", -income);
    }
    for (part, row) in [
        (acc::BAD_DEBTS, "491"),
        (acc::SHORTAGES_AND_SPOILAGE, "492"),
    ] {
        if account.starts_with(part.code()) {
            t.add(row, "4", -income);
        }
    }
}

fn not_balanced(row: &str, column: &str, sum: Amount, end: Amount) -> Diagnostic {
    Notice::new(
        N::NotesRowNotBalanced,
        format!(
            "Рядок {row} форми № 5: залишок на початок року з рухом за рік — {}, а на кінець року (графа {column}) — {}",
            money(sum),
            money(end)
        ),
    )
    .into()
}
