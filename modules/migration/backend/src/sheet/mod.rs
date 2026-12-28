//! Sheets of known kinds: the header row, the table kind, the columns mapped to fields (by the
//! dictionary or by the accountant) and the rows. An «ОСВ по рахунку» of 1С is turned into flat
//! balance rows ([`osv`]).

pub mod fields;
pub mod osv;

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::{Amount, Qty};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::dict::{dict, normalize_value};
use crate::model::{BalanceSide, FileCurAmount, Level};
use crate::read::{Cell, RawSheet, values};
use crate::report::{Issue, MigrationNotice, Noticed, Place};
use fields::{SheetField, SheetKind, balances as bf};

/// The accountant's choice for a sheet (`sheets[]` of the input).
#[derive(Debug, Clone, Default)]
pub struct SheetOverride {
    pub file: usize,
    pub sheet: usize,
    pub kind: Option<SheetKind>,
    /// field → header text or column number (from 1)
    pub columns: Map<String, Value>,
    /// The levels of an ОСВ as the accountant specified them (`None` at a position means a code
    /// that is not a level).
    pub levels: Option<Vec<Option<Level>>>,
    pub account: Option<String>,
}

/// A column of the header.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MigrationColumn")]
pub struct Column {
    /// From 1, as in Excel.
    pub index: usize,
    pub header: String,
    pub field: Option<String>,
    pub field_label: Option<String>,
}

/// A data row: field → cell.
#[derive(Debug, Clone)]
pub struct DataRow {
    pub num: usize,
    pub cells: BTreeMap<String, Cell>,
}

impl DataRow {
    pub fn cell(&self, field: SheetField) -> &Cell {
        // Reads a column of the file by the key of its field (`columns.yaml`), not a field of a
        // card.
        let key = field.name();
        // saturate: a column the row does not have is an empty cell
        self.cells.get(key).unwrap_or(&Cell::Empty)
    }

    /// Trimmed non-empty text of a field.
    pub fn text(&self, field: SheetField) -> Option<String> {
        let t = self.cell(field).text();
        (!t.is_empty()).then_some(t)
    }

    pub fn has(&self, field: SheetField) -> bool {
        self.cells.contains_key(field.name())
    }
}

/// The «ОСВ по рахунку» details of a sheet.
#[derive(Debug, Clone, Default)]
pub struct OsvInfo {
    pub account: Option<String>,
    pub period: Option<OsvPeriod>,
    pub org_name: Option<String>,
    /// Our subconto kinds of the levels 1, 2, 3 (`drop`, `currency`, `batch`, or `None` when
    /// unknown).
    pub levels: Vec<Option<Level>>,
    /// Names of the levels in the file.
    pub level_names: Vec<String>,
    pub indicators: Vec<crate::model::Indicator>,
}

/// The period of an «ОСВ по рахунку».
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, schemars::JsonSchema)]
#[schemars(rename = "MigrationOsvPeriod")]
pub struct OsvPeriod {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

/// A balance on an account of the file, with subconto values (from a flat table or a leaf
/// row of an ОСВ).
#[derive(Debug, Clone)]
pub struct BalanceRow {
    pub file: String,
    pub sheet: usize,
    pub row: usize,
    pub account: String,
    pub account_name: Option<String>,
    pub subs: Vec<Option<String>>,
    /// Our subconto kinds for `subs` (from «Вид субконто N» or the levels of an ОСВ); `None` means
    /// that they follow the positions of our account.
    pub kinds: Option<Vec<Option<Level>>>,
    pub dr: Amount,
    pub cr: Amount,
    /// The balance of a table with one column of amounts that does not name the side: the run puts
    /// it on the side of the account (`run/balances.rs`), and `dr` and `cr` are zero until then.
    pub unsided: Option<Amount>,
    pub qty: Option<Qty>,
    /// The currency as the file names it (a code, a number or a name: the run finds it).
    pub currency: Option<String>,
    pub cur_amount: Option<FileCurAmount>,
}

impl BalanceRow {
    pub fn place(&self) -> Place {
        Place {
            file: self.file.clone(),
            sheet: self.sheet,
            row: self.row,
        }
    }
}

/// A recognized sheet.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub file: usize,
    pub file_name: String,
    pub sheet: usize,
    pub title: String,
    pub kind: Option<SheetKind>,
    /// 0–100: the share of the kind's fields found among the columns.
    pub confidence: u32,
    pub header_row: usize,
    pub columns: Vec<Column>,
    pub rows: Vec<DataRow>,
    pub osv: Option<OsvInfo>,
    /// Balance rows of `balances` / `trial_balance` sheets; the turnover rows of a `turnovers`
    /// sheet (its `dr` / `cr` are the turnovers of the period, [`SheetKind::Turnovers`]).
    pub balances: Vec<BalanceRow>,
    pub errors: Vec<Issue>,
    pub warnings: Vec<Noticed>,
    /// The first rows as text (for the wizard).
    pub sample: Vec<Vec<String>>,
}

impl Sheet {
    fn has_column(&self, field: SheetField) -> bool {
        self.columns
            .iter()
            .any(|c| c.field.as_deref() == Some(field.name()))
    }

    pub fn is_balances(&self) -> bool {
        self.kind.is_some_and(SheetKind::is_balances)
    }

    /// Nothing of the sheet was read, not even its columns: there is nothing to choose for it.
    pub fn is_unread(&self) -> bool {
        self.rows.is_empty() && self.balances.is_empty() && self.columns.is_empty()
    }

    /// The warning `code` of the sheet ([`Sheet::issue`]).
    fn notice(&self, code: MigrationNotice, row: Option<usize>, message: String) -> Noticed {
        Noticed::of(code, self.issue("", row, message))
    }

    fn issue(&self, code: &str, row: Option<usize>, message: String) -> Issue {
        Issue {
            code: code.to_string(),
            file: Some(self.file_name.clone()),
            sheet: Some(self.sheet),
            row,
            message,
            ..Default::default()
        }
    }

    /// The error of a sheet that cannot be read at all, with the text of the file error `code`.
    fn unreadable(&mut self, code: &'static str) {
        let message = crate::read::FileError::new(code, &self.file_name).message;
        let issue = self.issue(code, None, message);
        self.errors.push(issue);
    }

    /// The question what the table is: its columns fit the lists of `kinds` alike, or a list and the
    /// balances.
    fn ask_kind(&mut self, kinds: &[SheetKind], headers: &[String]) {
        let label = |kind: &SheetKind| dict().kinds.get(kind.code()).map(|d| quoted(&d.label));
        let kinds: Vec<String> = kinds.iter().filter_map(label).collect();
        let named: Vec<String> = headers
            .iter()
            .filter(|h| !h.is_empty())
            .map(quoted)
            .collect();
        let mut message = format!(
            "Файл «{}»: за колонками {} не видно, що це за таблиця (можливо, {} або залишки) — виберіть вид таблиці на кроці «Розпізнавання»",
            self.file_name,
            named.join(", "),
            kinds.join(", "),
        );
        // A stock list of quantities and prices is not balances yet: the account says what it is of.
        let of_balances = header_fields(SheetKind::Balances, headers);
        if !required_ok(SheetKind::Balances, &of_balances)
            && let Some(required) = required_columns(SheetKind::Balances)
        {
            message.push_str(&format!(
                ". Щоб перенести її як залишки, потрібні колонки {required}"
            ));
        }
        self.errors
            .push(self.issue("sheet_kind_unsure", None, message));
        self.columns = unmapped_columns(headers);
    }

    /// The error of a table of balances or turnovers without the columns it cannot do without: its
    /// rows would be read as empty.
    fn columns_missing(&mut self, kind: SheetKind) {
        let Some(def) = dict().kinds.get(kind.code()) else {
            return;
        };
        let Some(required) = required_columns(kind) else {
            return;
        };
        let message = format!(
            "Файл «{}»: для виду «{}» потрібні колонки {} — укажіть їх на кроці «Розпізнавання»",
            self.file_name, def.label, required
        );
        self.errors
            .push(self.issue("columns_missing", None, message));
    }

    /// The error of a cell of the flat table: `what` («некоректна сума») and the header of its column.
    fn bad_value(&self, code: &str, what: &str, r: &DataRow, field: SheetField) -> Issue {
        let column = self
            .columns
            .iter()
            .find(|c| c.field.as_deref() == Some(field.name()))
            .map_or_else(|| field.to_string(), |c| c.header.clone());
        let mut issue = self.issue(
            code,
            Some(r.num),
            format!(
                "{}, рядок {}: «{}» — {what} (колонка «{column}»)",
                self.file_name,
                r.num,
                r.cell(field).text()
            ),
        );
        issue.column = Some(column);
        issue.field = Some(field.to_string());
        issue
    }
}

fn quoted(text: impl AsRef<str>) -> String {
    format!("«{}»", text.as_ref())
}

/// Maps the headers of a header row to the fields of `kind`.
fn header_fields(kind: SheetKind, headers: &[String]) -> Vec<Option<String>> {
    let d = dict();
    let mut seen = Vec::new();
    headers
        .iter()
        .map(|h| {
            let f = d.field_of(kind.code(), h).map(str::to_string);
            match f {
                // The first column of a field wins.
                Some(f) if seen.contains(&f) => None,
                Some(f) => {
                    seen.push(f.clone());
                    Some(f)
                }
                None => None,
            }
        })
        .collect()
}

/// The columns a table of `kind` cannot do without, in words: «Рахунок» і «Сальдо Дт» або
/// «Сальдо Кт».
fn required_columns(kind: SheetKind) -> Option<String> {
    let label = |field: &str| dict().field_label(kind.code(), field).map(quoted);
    let def = dict().kinds.get(kind.code())?;
    let required: Vec<String> = def
        .required
        .iter()
        .map(|r| {
            r.split('|')
                .filter_map(label)
                .collect::<Vec<_>>()
                .join(" або ")
        })
        .collect();
    Some(required.join(" і "))
}

fn required_ok(kind: SheetKind, fields: &[Option<String>]) -> bool {
    let Some(def) = dict().kinds.get(kind.code()) else {
        return false;
    };
    def.required.iter().all(|r| {
        r.split('|')
            .any(|alt| fields.iter().any(|f| f.as_deref() == Some(alt)))
    })
}

/// What the headers say of the kind of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Detected {
    /// The kind and its confidence.
    Kind(SheetKind, u32),
    /// The headers fit these kinds but do not tell which one it is: the accountant says.
    Unsure(Vec<SheetKind>),
    Unknown,
}

/// A kind whose required fields are among the headers.
struct Candidate {
    kind: SheetKind,
    /// How many of its fields the headers have.
    found: usize,
    confidence: u32,
}

impl Candidate {
    fn all(headers: &[String]) -> Vec<Candidate> {
        // The kinds of `columns.yaml` are kinds of the code (`crate::check::columns`).
        let kinds = dict()
            .kinds
            .iter()
            .filter_map(|(code, def)| Some((SheetKind::parse(code)?, def)));
        kinds
            .filter_map(|(kind, def)| {
                let fields = header_fields(kind, headers);
                let found = fields.iter().flatten().count();
                let total = def.fields.len().max(1);
                required_ok(kind, &fields).then_some(Candidate {
                    kind,
                    found,
                    // saturate: the share of the recognised cells is at most 100 %
                    confidence: u32::try_from(found * 100 / total).unwrap_or(100),
                })
            })
            .collect()
    }

    /// A list that only one column tells: any table that names something has a column like it.
    fn is_loose(&self) -> bool {
        let required = dict().kinds.get(self.kind.code()).map(|d| d.required.len());
        !holds_amounts(self.kind) && required == Some(1)
    }
}

/// Whether the rows of the kind are amounts, not cards of a catalog.
fn holds_amounts(kind: SheetKind) -> bool {
    kind.is_balances()
        || [
            SheetKind::Turnovers,
            SheetKind::CashFlows,
            SheetKind::Equity,
        ]
        .contains(&kind)
}

/// The kind of a table by its headers: the one with the most fields found. An account with amounts is
/// not a list, whatever names stand beside it. A list is taken only if its columns say which one it
/// is; a wrong guess would fill a catalog with cards that are not its own.
fn detect_kind(headers: &[String]) -> Detected {
    let mut fit = Candidate::all(headers);
    if fit.iter().any(|c| holds_amounts(c.kind)) {
        fit.retain(|c| !c.is_loose() && c.kind != SheetKind::Contracts);
    }
    let Some(most) = fit.iter().map(|c| c.found).max() else {
        return Detected::Unknown;
    };
    let mut best = fit.iter().filter(|c| c.found == most);
    let Some(first) = best.next() else {
        return Detected::Unknown;
    };

    // A row of either is a person: the list of persons is the narrower one.
    let same_rows = |kind| first.kind == SheetKind::Persons && kind == SheetKind::Employees;
    let tie = best.any(|c| c.is_loose() && !same_rows(c.kind));
    let only_name = most == 1;
    if first.is_loose() && (tie || only_name || has_unread_amounts(first.kind, headers)) {
        return Detected::Unsure(fit.iter().map(|c| c.kind).collect());
    }
    Detected::Kind(first.kind, first.confidence)
}

/// Whether a list has a column of amounts or quantities that its kind does not read: then it is more
/// likely the balances than the cards.
fn has_unread_amounts(kind: SheetKind, headers: &[String]) -> bool {
    const AMOUNTS: [SheetField; 5] = [bf::DR, bf::CR, bf::AMOUNT, bf::QTY, bf::CUR_AMOUNT];
    headers.iter().any(|header| {
        let of_balances = dict().field_of(SheetKind::Balances.code(), header);
        AMOUNTS.iter().any(|f| of_balances == Some(f.name()))
            && dict().field_of(kind.code(), header).is_none()
    })
}

/// Recognizes a sheet. `over` is the accountant's choice for it.
pub fn recognize(
    file: usize,
    file_name: &str,
    index: usize,
    raw: &RawSheet,
    over: Option<&SheetOverride>,
) -> Sheet {
    let mut s = Sheet {
        file,
        file_name: file_name.to_string(),
        sheet: index,
        title: raw.title.clone(),
        kind: None,
        confidence: 0,
        header_row: 0,
        columns: Vec::new(),
        rows: Vec::new(),
        osv: None,
        balances: Vec::new(),
        errors: Vec::new(),
        warnings: Vec::new(),
        sample: raw
            .rows
            .iter()
            .take(20)
            .map(|r| r.cells.iter().map(Cell::text).collect())
            .collect(),
    };
    let forced = over.and_then(|o| o.kind);
    if forced == Some(SheetKind::Skip) {
        s.kind = Some(SheetKind::Skip);
        return s;
    }
    if forced == Some(SheetKind::TrialBalance) || (forced.is_none() && osv::looks_like_osv(raw)) {
        s.kind = Some(SheetKind::TrialBalance);
        s.confidence = 100;
        osv::parse(&mut s, raw, over);
        return s;
    }
    let Some(h) = header_row(raw) else {
        s.unreadable("header_not_found");
        return s;
    };
    let header = &raw.rows[h];
    s.header_row = header.num;
    let headers: Vec<String> = header.cells.iter().map(Cell::text).collect();
    let detected = match forced {
        Some(kind) => Detected::Kind(kind, 100),
        None => detect_kind(&headers),
    };
    let (kind, confidence) = match detected {
        Detected::Kind(kind, confidence) => (kind, confidence),
        Detected::Unsure(kinds) => {
            s.ask_kind(&kinds, &headers);
            return s;
        }
        Detected::Unknown => {
            s.unreadable("sheet_kind_unknown");
            s.columns = unmapped_columns(&headers);
            return s;
        }
    };

    let mut fields = header_fields(kind, &headers);
    if let Some(over) = over {
        assign_columns(&mut fields, &over.columns, &headers);
    }
    s.kind = Some(kind);
    s.confidence = confidence;
    s.columns = mapped_columns(kind, &headers, &fields);
    s.rows = data_rows(&raw.rows[h + 1..], &fields);
    // The turnovers share the names of the balance fields (`fields::turnovers`): one reader.
    if matches!(kind, SheetKind::Balances | SheetKind::Turnovers) {
        if !required_ok(kind, &fields) {
            s.columns_missing(kind);
        }
        flat_balances(&mut s);
    }
    s
}

/// The header row: the first of 30 with at least two known columns.
fn header_row(raw: &RawSheet) -> Option<usize> {
    raw.rows.iter().take(30).position(|r| {
        let known = r.cells.iter().filter(|c| dict().is_known_header(&c.text()));
        known.count() >= 2
    })
}

/// The columns of a header whose fields are not known.
fn unmapped_columns(headers: &[String]) -> Vec<Column> {
    let columns = headers.iter().enumerate();
    columns
        .map(|(i, header)| Column {
            index: i + 1,
            header: header.clone(),
            field: None,
            field_label: None,
        })
        .collect()
}

/// The columns of a header with the fields of `kind` they give.
fn mapped_columns(kind: SheetKind, headers: &[String], fields: &[Option<String>]) -> Vec<Column> {
    let mut columns = unmapped_columns(headers);
    for (column, field) in columns.iter_mut().zip(fields) {
        column.field_label = field
            .as_deref()
            .and_then(|f| dict().field_label(kind.code(), f))
            .map(str::to_string);
        column.field.clone_from(field);
    }
    columns
}

/// Puts the columns that the accountant chose over the ones found by the headers. A choice that names
/// no column takes the field off the sheet.
fn assign_columns(
    fields: &mut Vec<Option<String>>,
    chosen: &Map<String, Value>,
    headers: &[String],
) {
    for (field, column) in chosen {
        let position = match column {
            Value::Number(n) => n
                .as_u64()
                // saturate: a column number that is not an index is none
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|n| n.checked_sub(1)),
            Value::String(t) => headers
                .iter()
                .position(|h| normalize_value(h) == normalize_value(t)),
            Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
        };
        for f in fields.iter_mut() {
            if f.as_deref() == Some(field.as_str()) {
                *f = None;
            }
        }
        if let Some(p) = position {
            if fields.len() <= p {
                fields.resize(p + 1, None);
            }
            fields[p] = Some(field.clone());
        }
    }
}

/// The rows under the header that have a value in a known column.
fn data_rows(rows: &[crate::read::RawRow], fields: &[Option<String>]) -> Vec<DataRow> {
    let mut out = Vec::new();
    for r in rows {
        let cells: BTreeMap<String, Cell> = fields
            .iter()
            .enumerate()
            .filter_map(|(i, field)| Some((field.clone()?, r.cell(i).clone())))
            .filter(|(_, cell)| !cell.is_empty())
            .collect();
        if !cells.is_empty() {
            out.push(DataRow { num: r.num, cells });
        }
    }
    out
}

/// The flat table of balances → balance rows; a row with a value that cannot be read is an error.
fn flat_balances(s: &mut Sheet) {
    let rows = std::mem::take(&mut s.rows);
    let has_kinds = rows.iter().any(|r| SUB_KINDS.iter().any(|f| r.has(*f)));
    for r in &rows {
        let Some(account) = r.text(bf::ACCOUNT) else {
            continue;
        };
        let account: String = account.chars().filter(|c| !c.is_whitespace()).collect();
        match flat_balance(s, r, &account, has_kinds) {
            Ok(balance) => s.balances.push(balance),
            Err(mut issue) => {
                issue.account = Some(account);
                s.errors.push(issue);
            }
        }
    }
    s.rows = rows;
}

const SUB_KINDS: [SheetField; 3] = [bf::SUB_KIND1, bf::SUB_KIND2, bf::SUB_KIND3];

/// The amounts of a row of the flat table.
struct Sides {
    dr: Amount,
    cr: Amount,
    /// The amount of a row that does not say its side.
    unsided: Option<Amount>,
}

/// An amount of a row; an empty cell is zero.
fn amount_of(s: &Sheet, r: &DataRow, field: SheetField) -> std::result::Result<Amount, Issue> {
    match values::amount(r.cell(field)) {
        // saturate: an empty cell of an amount is zero in the trial balance
        Ok(v) => Ok(v.unwrap_or(Amount::ZERO)),
        Err(_) => Err(s.bad_value("amount_format", "некоректна сума", r, field)),
    }
}

/// The sides of a row: two columns, or one column of amounts with the side in another one. One column
/// alone gives an amount whose side the account tells.
fn sides(s: &Sheet, r: &DataRow) -> std::result::Result<Sides, Issue> {
    let amount = |field| amount_of(s, r, field);
    let two_columns = [bf::DR, bf::CR].iter().any(|f| s.has_column(*f));
    if two_columns || !s.has_column(bf::AMOUNT) {
        return Ok(Sides {
            dr: amount(bf::DR)?,
            cr: amount(bf::CR)?,
            unsided: None,
        });
    }

    let sum = amount(bf::AMOUNT)?;
    let side = match r.text(bf::SIDE) {
        Some(text) => Some(dict().balance_sides.get(&text).ok_or_else(|| {
            s.bad_value(
                "side_format",
                "не сторона сальдо: «Дт» або «Кт»",
                r,
                bf::SIDE,
            )
        })?),
        None => None,
    };
    Ok(match side {
        Some(BalanceSide::Dr) => Sides {
            dr: sum,
            cr: Amount::ZERO,
            unsided: None,
        },
        Some(BalanceSide::Cr) => Sides {
            dr: Amount::ZERO,
            cr: sum,
            unsided: None,
        },
        None => Sides {
            dr: Amount::ZERO,
            cr: Amount::ZERO,
            unsided: Some(sum),
        },
    })
}

/// One row of the flat table; the first value that cannot be read is its error.
fn flat_balance(
    s: &Sheet,
    r: &DataRow,
    account: &str,
    has_kinds: bool,
) -> std::result::Result<BalanceRow, Issue> {
    let Sides { dr, cr, unsided } = sides(s, r)?;
    let cur_amount = amount_of(s, r, bf::CUR_AMOUNT)?;
    let qty = values::qty(r.cell(bf::QTY))
        .map_err(|_| s.bad_value("qty_format", "некоректна кількість", r, bf::QTY))?;
    // A balance has one side, while an income account of a VAT payer has turnovers on both: the
    // debit one is the VAT of the sales (Дт 70 Кт 641).
    let one_side = s.kind != Some(SheetKind::Turnovers);
    if one_side && !dr.is_zero() && !cr.is_zero() {
        return Err(s.issue(
            "both_sides",
            Some(r.num),
            format!(
                "{}, рядок {}: сальдо вказано і в Дт, і в Кт — залиште одну сторону (розгорнуте сальдо подається окремими рядками)",
                s.file_name, r.num
            ),
        ));
    }

    let kinds = has_kinds.then(|| {
        SUB_KINDS
            .iter()
            .map(|f| r.text(*f).and_then(|k| dict().subconto_kinds.get(&k)))
            .collect()
    });
    Ok(BalanceRow {
        file: s.file_name.clone(),
        sheet: s.sheet,
        row: r.num,
        account: account.to_string(),
        account_name: r.text(bf::ACCOUNT_NAME),
        subs: [bf::SUB1, bf::SUB2, bf::SUB3]
            .iter()
            .map(|f| r.text(*f))
            .collect(),
        kinds,
        dr,
        cr,
        unsided,
        qty,
        currency: r.text(bf::CURRENCY),
        cur_amount: FileCurAmount::of(cur_amount),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(headers: &[&str]) -> Detected {
        detect_kind(&headers.iter().map(|h| h.to_string()).collect::<Vec<_>>())
    }

    /// An account with amounts is a table of balances, whatever names and codes stand beside it.
    #[test]
    fn an_account_with_amounts_is_not_a_list() {
        for headers in [
            &["Рахунок", "Назва", "Сума", "Кількість"][..],
            &["Рахунок", "Найменування", "Сальдо"],
            &["Рахунок", "Контрагент", "Код за ЄДРПОУ", "Адреса", "Сума"],
            &["Рахунок", "Контрагент", "Договір", "Залишок"],
            &[
                "Рахунок",
                "Номенклатура",
                "Склад",
                "Од. виміру",
                "Ціна",
                "Сальдо Дт",
            ],
        ] {
            let kind = detected(headers);
            assert!(
                matches!(kind, Detected::Kind(SheetKind::Balances, _)),
                "{headers:?}: {kind:?}"
            );
        }
    }

    /// A list is not guessed: by a name alone, by columns that two lists have alike, or with amounts
    /// that the list would lose.
    #[test]
    fn a_table_that_may_be_several_things_is_asked_about() {
        for headers in [
            &["Назва", "Сума"][..],
            &["Рахунок", "Назва"],
            &["Найменування", "Адреса"],
            &["Контрагент", "Код за ЄДРПОУ", "Сума"],
            &["Номенклатура", "Од. виміру", "Кількість"],
            &["Назва", "Одиниця", "Кількість", "Ціна"],
        ] {
            let kind = detected(headers);
            assert!(matches!(kind, Detected::Unsure(_)), "{headers:?}: {kind:?}");
        }
        assert!(matches!(
            detected(&["ПІБ", "РНОКПП", "Дата народження"]),
            Detected::Kind(SheetKind::Persons, _)
        ));
    }

    #[test]
    fn kinds_are_detected_by_columns() {
        let k = |h: &[&str]| match detected(h) {
            Detected::Kind(kind, _) => Some(kind),
            Detected::Unsure(_) | Detected::Unknown => None,
        };
        assert_eq!(
            k(&["Найменування", "Код за ЄДРПОУ", "ІПН"]),
            Some(SheetKind::Counterparties)
        );
        assert_eq!(k(&["Назва", "Одиниця", "Ціна"]), Some(SheetKind::Items));
        assert_eq!(
            k(&[
                "Найменування",
                "Тип складу",
                "Адреса",
                "Відповідальна особа"
            ]),
            Some(SheetKind::Warehouses)
        );
        assert_eq!(
            k(&["Номер рахунку", "Банк", "Валюта", "Вид рахунку"]),
            Some(SheetKind::BankAccounts)
        );
        assert_eq!(
            k(&["Рахунок", "Субконто 1", "Сальдо Дт", "Сальдо Кт"]),
            Some(SheetKind::Balances)
        );
        assert_eq!(
            k(&["Рахунок", "Назва рахунку", "Оборот Дт", "Оборот Кт"]),
            Some(SheetKind::Turnovers)
        );
        assert_eq!(k(&["Щось", "Інше"]), None);
    }
}
