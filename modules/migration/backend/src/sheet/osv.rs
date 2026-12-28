//! Turns an «Оборотно-сальдова відомість по рахунку» of BAS / 1С, saved as XLSX, into flat balance
//! rows.
//!
//! The supported layout (as the generator of the test files of the cases writes it; a real BAS file
//! is (unverified)):
//! * rows before the header: the organization, «Оборотно-сальдова відомість по рахунку 361 …»,
//!   «Період: 01.12.2025 - 31.12.2025» (Russian texts too);
//! * header row 1: «Рахунок», optionally «Показники», «Сальдо на початок періоду», «Оборот за
//!   період», «Сальдо на кінець періоду»; row 2: the kind of level 1 in column A, and «Дебет» /
//!   «Кредит»; the following rows: the kinds of levels 2 and 3 in column A;
//! * data: the account (level 0) or a subconto value (level = `outlineLevel` of the row), with the
//!   indicator in «Показники» («БО» means amounts, «Кіл.» quantity, «Вал.» currency amount); an
//!   indicator row with an empty column A belongs to the previous object; «Разом» ends the data.
//!
//! Only the leaf rows (the lowest level of each branch) and only the closing balance are taken. The
//! rows of the higher levels are compared with the sum of their children.

use std::sync::LazyLock;

use module_sdk_ledger::kernel::{Amount, Qty, dates};
use regex::Regex;

use super::{BalanceRow, OsvInfo, OsvPeriod, Sheet, SheetOverride};
use crate::dict::{dict, normalize_header};
use crate::model::{FileCurAmount, Indicator};
use crate::read::{Cell, RawRow, RawSheet, values};
use crate::report::MigrationNotice as N;

fn norm(c: &Cell) -> String {
    normalize_header(&c.text())
}

fn is_title(text: &str) -> bool {
    text.contains("оборотно-сальдова відомість") || text.contains("оборотно-сальдовая ведомость")
}

fn is_close_header(text: &str) -> bool {
    text.contains("сальдо на кінець")
        || text.contains("сальдо на конец")
        || text.contains("кінцеве сальдо")
        || text.contains("конечное сальдо")
}

/// The header row: column A «Рахунок» / «Счет» and a «Сальдо на кінець …» cell.
fn header_index(raw: &RawSheet) -> Option<usize> {
    raw.rows.iter().take(40).position(|r| {
        matches!(
            norm(r.cell(0)).as_str(),
            "рахунок" | "счет" | "субрахунок" | "субсчет"
        ) && r.cells.iter().any(|c| is_close_header(&norm(c)))
    })
}

/// Whether a sheet is an ОСВ of 1С.
pub fn looks_like_osv(raw: &RawSheet) -> bool {
    let titled = raw
        .rows
        .iter()
        .take(30)
        .any(|r| r.cells.iter().any(|c| is_title(&norm(c))));
    titled || header_index(raw).is_some()
}

fn is_account(text: &str) -> bool {
    (2..=6).contains(&text.len()) && text.chars().all(|c| c.is_ascii_digit())
}

/// An object of the ОСВ: the account (level 0) or a value of a level.
#[derive(Debug, Clone)]
struct Obj {
    row: usize,
    level: usize,
    name: String,
    dr: Amount,
    cr: Amount,
    qty_dr: Qty,
    qty_cr: Qty,
    /// The «Вал.» amounts in the currency (the run finds the currency from the indicator or from
    /// the row); `None` if the cell gives none.
    cur_dr: Option<FileCurAmount>,
    cur_cr: Option<FileCurAmount>,
    currency: Option<String>,
    bad: Option<String>,
}

impl Obj {
    fn named(row: usize, level: usize, name: String) -> Self {
        Obj {
            row,
            level,
            name,
            dr: Amount::ZERO,
            cr: Amount::ZERO,
            qty_dr: Qty::ZERO,
            qty_cr: Qty::ZERO,
            cur_dr: None,
            cur_cr: None,
            currency: None,
            bad: None,
        }
    }

    /// Dr − Cr.
    fn net(&self) -> Amount {
        self.dr - self.cr
    }

    /// Takes the closing balance of a row with the indicator of `mark`.
    fn take(&mut self, mark: &Mark, dr: &Cell, cr: &Cell) {
        let read = match mark.indicator {
            Indicator::Amount => values::amount(dr).and_then(|dr| {
                let cr = values::amount(cr)?;
                // saturate: an empty cell of an amount is zero in the trial balance
                self.dr = dr.unwrap_or(Amount::ZERO);
                // saturate: an empty cell of an amount is zero in the trial balance
                self.cr = cr.unwrap_or(Amount::ZERO);
                Ok(())
            }),
            Indicator::Qty => values::qty(dr).and_then(|dr| {
                let cr = values::qty(cr)?;
                // saturate: an empty cell of a quantity is zero in the trial balance
                self.qty_dr = dr.unwrap_or(Qty::ZERO);
                // saturate: an empty cell of a quantity is zero in the trial balance
                self.qty_cr = cr.unwrap_or(Qty::ZERO);
                Ok(())
            }),
            Indicator::CurAmount => {
                if mark.currency.is_some() {
                    self.currency.clone_from(&mark.currency);
                }
                values::amount(dr).and_then(|dr| {
                    let cr = values::amount(cr)?;
                    self.cur_dr = dr.and_then(FileCurAmount::of);
                    self.cur_cr = cr.and_then(FileCurAmount::of);
                    Ok(())
                })
            }
            Indicator::Ignore => Ok(()),
        };
        if read.is_err() {
            self.bad = Some(format!("{} / {}", dr.text(), cr.text()));
        }
    }

    /// The quantity on the side that has one.
    fn qty(&self) -> Option<Qty> {
        [self.qty_dr, self.qty_cr]
            .into_iter()
            .find(|q| !q.is_zero())
    }
}

/// The indicator of a row («Показники»), and the code of the currency after «Вал.» («Вал. USD»).
struct Mark {
    indicator: Indicator,
    currency: Option<String>,
}

impl Mark {
    fn of(text: &str) -> Self {
        let words = normalize_header(text);
        let indicator = if text.is_empty() {
            Indicator::Amount
        } else {
            words
                .split_whitespace()
                .next()
                .and_then(|word| dict().indicators.get(word))
                // saturate: an indicator outside the dictionary is ignored
                .unwrap_or(Indicator::Ignore)
        };
        Mark {
            indicator,
            currency: text.split_whitespace().nth(1).map(str::to_string),
        }
    }
}

/// The columns of the indicator and of the closing balance.
struct Columns {
    indicator: Option<usize>,
    dr: usize,
    cr: usize,
}

impl Columns {
    /// The columns by the header row and the row of «Дебет» / «Кредит» under it.
    fn of(header: &RawRow, sides: Option<&RawRow>) -> Self {
        let indicator = header
            .cells
            .iter()
            .position(|c| matches!(norm(c).as_str(), "показники" | "показатели"));
        let closing = header
            .cells
            .iter()
            .position(|c| is_close_header(&norm(c)))
            // saturate: a trial balance without the header of the closing balance has it in the first column
            .unwrap_or(0);
        let find = |word: &str| {
            let mut cells = sides?.cells.iter().enumerate().skip(closing);
            cells.find(|(_, c)| norm(c) == word).map(|(i, _)| i)
        };
        // saturate: a trial balance without a debit column has it at the closing one
        let dr = find("дебет").unwrap_or(closing);
        Columns {
            indicator,
            dr,
            // saturate: a trial balance without a credit column has it after the debit one
            cr: find("кредит").unwrap_or(dr + 1),
        }
    }

    /// The text of the indicator (blank without its column).
    fn indicator_of(&self, r: &RawRow) -> String {
        // saturate: a sheet without the column of the indicator has none
        self.indicator.map(|c| r.text(c)).unwrap_or_default()
    }
}

pub fn parse(s: &mut Sheet, raw: &RawSheet, over: Option<&SheetOverride>) {
    let Some(h) = header_index(raw) else {
        s.errors.push(s.issue(
            "header_not_found",
            None,
            crate::read::FileError::new("header_not_found", &s.file_name).message,
        ));
        s.osv = Some(OsvInfo::default());
        return;
    };
    let mut info = title(&raw.rows[..h]);
    if let Some(a) = over.and_then(|o| o.account.clone()) {
        info.account = Some(a);
    }

    let header = &raw.rows[h];
    let columns = Columns::of(header, raw.rows.get(h + 1));
    s.header_row = header.num;
    s.columns = super::unmapped_columns(&header.cells.iter().map(Cell::text).collect::<Vec<_>>());
    let data_start = levels(raw, h, &columns, over, &mut info);
    check_levels(s, raw, header.num, &info);

    let objects = objects(
        &raw.rows[data_start..],
        raw.has_levels,
        &columns,
        &mut info.indicators,
    );
    balances(s, &info, &objects);
    if info.account.is_none() {
        info.account = objects
            .iter()
            .find(|o| o.level == 0)
            .map(|o| o.name.clone());
    }
    s.osv = Some(info);
}

/// The organization, the account and the period of the rows above the header.
fn title(rows: &[RawRow]) -> OsvInfo {
    #[expect(
        clippy::expect_used,
        reason = "a constant pattern, compiled by the unit tests of this module"
    )]
    static ACCOUNT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:рахунку|рахунок|счету|счет|субрахунку|субсчету)\s+(\d{2,6})")
            .expect("valid regex")
    });
    #[expect(
        clippy::expect_used,
        reason = "a constant pattern, compiled by the unit tests of this module"
    )]
    static PERIOD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(\d{2}\.\d{2}\.\d{4})\s*[-–—]\s*(\d{2}\.\d{2}\.\d{4})").expect("valid regex")
    });

    let mut info = OsvInfo::default();
    let texts = rows.iter().flat_map(|r| r.cells.iter().map(Cell::text));
    for text in texts.filter(|t| !t.is_empty()) {
        let dates = PERIOD.captures(&text);
        if is_title(&normalize_header(&text)) {
            if let Some(m) = ACCOUNT.captures(&text.to_lowercase()) {
                info.account = Some(m[1].to_string());
            }
            if info.period.is_none()
                && let Some(p) = dates
            {
                info.period = period(&p[1], &p[2]);
            }
        } else if let Some(p) = dates {
            info.period = period(&p[1], &p[2]);
        } else if info.org_name.is_none() {
            info.org_name = Some(text);
        }
    }
    info
}

/// Reads the levels of the grouping: their names are in column A of the second header row and the
/// rows after it without numbers. Returns the first row of the data.
fn levels(
    raw: &RawSheet,
    header: usize,
    columns: &Columns,
    over: Option<&SheetOverride>,
    info: &mut OsvInfo,
) -> usize {
    let numeric = |r: &RawRow| r.cells.iter().skip(1).any(|c| !c.is_empty() && !is_side(c));
    let mut at = header + 1;
    while let Some(r) = raw.rows.get(at) {
        let name = r.text(0);
        if name.is_empty() && at == header + 1 {
            at += 1;
            continue;
        }
        if name.is_empty() || is_account(&name) || !columns.indicator_of(r).is_empty() || numeric(r)
        {
            break;
        }
        info.level_names.push(name);
        at += 1;
    }

    let given = over.and_then(|o| o.levels.as_ref());
    info.levels = info
        .level_names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            given
                .and_then(|g| g.get(n).copied().flatten())
                .or_else(|| dict().subconto_kinds.get(name))
        })
        .collect();
    at
}

/// The errors of the levels: one of an unknown kind, and several levels in a file that has lost the
/// grouping of its rows.
fn check_levels(s: &mut Sheet, raw: &RawSheet, header_row: usize, info: &OsvInfo) {
    for (name, level) in info.level_names.iter().zip(&info.levels) {
        if level.is_none() {
            s.errors.push(s.issue(
                "osv_level_unknown",
                Some(header_row),
                format!(
                    "{}: невідомий рівень групування «{name}» — укажіть вид аналітики",
                    s.file_name
                ),
            ));
        }
    }
    if !raw.has_levels && info.level_names.len() > 1 {
        s.errors.push(s.issue(
            "osv_levels_missing",
            None,
            format!(
                // term-exception: subkonto: the «Субконто 1–3» columns of the BAS format template
                // that mod-migration recognises
                "{}: у відомості немає рівнів групування рядків (структури) — збережіть її з BAS у XLSX без зміни або перенесіть залишки плоскою таблицею (рахунок, субконто 1–3, сальдо)",
                s.file_name
            ),
        ));
    }
}

/// The objects of the data rows up to «Разом», each with the closing balances of its indicators.
fn objects(
    rows: &[RawRow],
    leveled: bool,
    columns: &Columns,
    indicators: &mut Vec<Indicator>,
) -> Vec<Obj> {
    let mut objects: Vec<Obj> = Vec::new();
    for r in rows {
        let name = r.text(0);
        let word = normalize_header(&name);
        if ["разом", "итого", "всього"]
            .iter()
            .any(|w| word.starts_with(w))
        {
            break;
        }

        let mark = Mark::of(&columns.indicator_of(r));
        if !indicators.contains(&mark.indicator) && mark.indicator != Indicator::Ignore {
            indicators.push(mark.indicator);
        }
        if !name.is_empty() {
            let level = if is_account(&name) && (r.level == 0 || !leveled) {
                0
            } else if leveled {
                r.level
            } else {
                1
            };
            objects.push(Obj::named(r.num, level, name));
        }
        if let Some(object) = objects.last_mut() {
            object.take(&mark, r.cell(columns.dr), r.cell(columns.cr));
        }
    }
    objects
}

/// Turns the leaves into balance rows and checks the totals of the higher levels against their
/// children.
fn balances(s: &mut Sheet, info: &OsvInfo, objects: &[Obj]) {
    let mut account = info.account.clone();
    let mut path: Vec<String> = Vec::new();
    for (n, o) in objects.iter().enumerate() {
        if o.level == 0 {
            account = Some(o.name.clone());
            path.clear();
        } else {
            path.resize(o.level - 1, String::new());
            path.push(o.name.clone());
        }

        let below = &objects[n + 1..];
        if below.first().is_some_and(|next| next.level > o.level) {
            check_total(s, o, below);
            continue;
        }
        let Some(account) = &account else {
            continue;
        };
        if let Some(bad) = &o.bad {
            let mut i = s.issue(
                "amount_format",
                Some(o.row),
                format!(
                    "{}, рядок {}: «{bad}» — некоректна сума (колонка «Сальдо на кінець періоду»)",
                    s.file_name, o.row
                ),
            );
            i.column = Some("Сальдо на кінець періоду".into());
            i.account = Some(account.clone());
            s.errors.push(i);
            continue;
        }
        if o.dr.is_zero() && o.cr.is_zero() {
            continue;
        }
        s.balances.push(BalanceRow {
            file: s.file_name.clone(),
            sheet: s.sheet,
            row: o.row,
            account: account.clone(),
            account_name: None,
            subs: path
                .iter()
                .map(|v| (!v.is_empty()).then(|| v.clone()))
                .collect(),
            kinds: Some(info.levels.clone()),
            dr: o.dr,
            cr: o.cr,
            unsided: None,
            qty: o.qty(),
            currency: o.currency.clone(),
            cur_amount: o.cur_dr.or(o.cur_cr),
        });
    }
}

/// Warns that the total of a level is not the sum of the level under it.
fn check_total(s: &mut Sheet, total: &Obj, below: &[Obj]) {
    let sum: Amount = below
        .iter()
        .take_while(|o| o.level > total.level)
        .filter(|o| o.level == total.level + 1)
        .map(Obj::net)
        .sum();
    if sum == total.net() {
        return;
    }
    s.warnings.push(s.notice(
        N::OsvTotalsMismatch,
        Some(total.row),
        format!(
            "{}, рядок {}: підсумок «{}» ({}) не дорівнює сумі нижчих рівнів ({})",
            s.file_name,
            total.row,
            total.name,
            module_sdk_ledger::kernel::format_amount_ua(total.net()),
            module_sdk_ledger::kernel::format_amount_ua(sum)
        ),
    ));
}

fn is_side(c: &Cell) -> bool {
    matches!(norm(c).as_str(), "дебет" | "кредит")
}

fn period(from: &str, to: &str) -> Option<OsvPeriod> {
    Some(OsvPeriod {
        from: dates::parse_written(from)?,
        to: dates::parse_written(to)?,
    })
}
