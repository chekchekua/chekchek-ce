//! Statement of changes in equity (form № 4).
//!
//! 1. It takes the entries of the year with at least one side on the equity accounts (EQUITY =
//!    40–46).
//! 2. Entries against 79 (the net result comes from form 2 into line 4100, column 7) and entries
//!    within one column (Дт 441 Кт 443 at the year closing, Дт 441 Кт 442) are left out.
//! 3. The row comes from the equity movement item (subconto `equity_movement`, field `f4Line`),
//!    otherwise from the typical correspondence; an entry with no row goes to 4290 with the warning
//!    `equity_movement_unclassified`.
//! 4. The column comes from the equity account; an increase of capital is «+» (credit of 40–44; a
//!    debit of 45, 46 increases the «brackets» of columns 8, 9). An entry between two equity
//!    accounts (Дт 443 Кт 43) gives two cells of the same row.
//! 5. Line 4000 is the balance sheet at the beginning of the year (Ф1, column 3), and line 4300 has
//!    to equal it at the end of the year (control X6).

use module_sdk_ledger::acc;
use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::core_catalogs::{EquityMovement, EquityMovementData};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::year_frame::is_opening_entry;

use crate::domain::table::TableValues;
use crate::model::edition::Edition;
use crate::queries::compute::StatementColumn;
use module_sdk_ledger::format::money;
use module_sdk_ledger::notice::Notice;

use crate::rules::notices::StatementsNotice as N;

/// The columns of the equity accounts (synthetic, the first two digits): the column of form 4
/// and whether an increase is a credit (`true`) or a debit.
const COLUMNS: &[(&str, &str, bool)] = &[
    (module_sdk_ledger::acc::REGISTERED_CAPITAL.code(), "3", true),
    (
        module_sdk_ledger::acc::REVALUATION_CAPITAL.code(),
        "4",
        true,
    ),
    (module_sdk_ledger::acc::ADDITIONAL_CAPITAL.code(), "5", true),
    (module_sdk_ledger::acc::RESERVE_CAPITAL.code(), "6", true),
    (module_sdk_ledger::acc::RETAINED_EARNINGS.code(), "7", true),
    (module_sdk_ledger::acc::UNPAID_CAPITAL.code(), "8", false),
    (module_sdk_ledger::acc::WITHDRAWN_CAPITAL.code(), "9", false),
];

/// Column of an equity account and whether an increase is a credit (`true`) or a debit.
pub fn column_of(account: &str) -> Option<(&'static str, bool)> {
    let synthetic = account.get(..2)?;
    COLUMNS
        .iter()
        .find(|(code, _, _)| *code == synthetic)
        .map(|&(_, column, credit)| (column, credit))
}

/// Balance sheet lines (form 1) behind the columns. Column 3 «Зареєстрований (пайовий) капітал»
/// holds the whole account 40, including the unregistered contributions (404): the form has no
/// separate column for line 1401 (the balance sheet shows 404 as a separate line 1401 inside 1495,
/// МР № 433 п. 2.40, МР № 476 ряд. 15), so the column is compared with 1400 + 1401, the balance
/// lines of the column «з урахуванням вписуваних граф» (МР № 476 ряд. 109, 111) when there is no
/// written-in column.
pub const COLUMN_LINES: &[(&str, &[&str])] = &[
    ("3", &["1400", "1401"]),
    ("4", &["1405"]),
    ("5", &["1410"]),
    ("6", &["1415"]),
    ("7", &["1420"]),
    ("8", &["1425"]),
    ("9", &["1430"]),
];

/// The sum of the balance lines of a column.
fn lines_value(values: &StatementColumn, lines: &[&str]) -> Amount {
    lines.iter().map(|l| values.value(l)).sum()
}

fn under(account: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| account.starts_with(p))
}

/// The row for an entry by its typical correspondence (column «Типова кореспонденція»), or `None`
/// if it is not classified.
pub fn typical_row(dr: &str, cr: &str) -> Option<&'static str> {
    let equity = |a: &str| column_of(a).is_some();
    if let Some(row) = other_income_row(dr, cr).or_else(|| other_income_row(cr, dr)) {
        return Some(row);
    }
    if dr.starts_with(module_sdk_ledger::acc::REVALUATION_CAPITAL.code())
        && cr.starts_with(module_sdk_ledger::acc::RETAINED_EARNINGS.code())
    {
        // Transfer of the revaluation surplus on disposal (П(С)БО 7, п. 21).
        return Some("4290");
    }
    if dr.starts_with(module_sdk_ledger::acc::RETAINED_EARNINGS.code()) {
        return profit_use_row(cr);
    }
    if dr.starts_with(module_sdk_ledger::acc::UNPAID_CAPITAL.code())
        && cr.starts_with(module_sdk_ledger::acc::REGISTERED_CAPITAL.code())
    {
        return Some("4240");
    }
    if dr.starts_with(module_sdk_ledger::acc::REGISTERED_CAPITAL.code())
        && cr.starts_with(module_sdk_ledger::acc::WITHDRAWN_CAPITAL.code())
    {
        return Some("4270");
    }
    if dr.starts_with(module_sdk_ledger::acc::REGISTERED_CAPITAL.code())
        && cr.starts_with(module_sdk_ledger::acc::OTHER_PARTICIPANT_PAYMENTS.code())
    {
        return Some("4275");
    }
    if !equity(dr)
        && under(
            cr,
            &[
                acc::REGISTERED_CAPITAL.code(),
                acc::SHARE_PREMIUM.code(),
                acc::OTHER_CONTRIBUTED_CAPITAL.code(),
            ],
        )
    {
        return Some("4240");
    }
    if !equity(dr) && cr.starts_with(module_sdk_ledger::acc::UNPAID_CAPITAL.code()) {
        return Some("4245");
    }
    if dr.starts_with(module_sdk_ledger::acc::WITHDRAWN_CAPITAL.code()) && !equity(cr) {
        return Some("4260");
    }
    if !equity(dr) && cr.starts_with(module_sdk_ledger::acc::WITHDRAWN_CAPITAL.code()) {
        return Some("4265");
    }
    None
}

/// The row of other comprehensive income (revaluation, fx differences; П(С)БО 7, 21) for the equity
/// account `account` against `other`.
fn other_income_row(account: &str, other: &str) -> Option<&'static str> {
    let equity = |a: &str| column_of(a).is_some();
    if under(
        account,
        &[
            acc::FIXED_ASSET_REVALUATION.code(),
            acc::INTANGIBLE_ASSET_REVALUATION.code(),
        ],
    ) && under(
        other,
        &[
            acc::FIXED_ASSETS.code(),
            acc::OTHER_TANGIBLE_ASSETS.code(),
            acc::INTANGIBLE_ASSETS.code(),
            acc::DEPRECIATION.code(),
        ],
    ) {
        return Some("4111");
    }
    if account.starts_with(acc::FINANCIAL_INSTRUMENT_REVALUATION.code())
        && under(
            other,
            &[
                acc::LONG_TERM_INVESTMENTS.code(),
                acc::CURRENT_INVESTMENTS.code(),
            ],
        )
    {
        return Some("4112");
    }
    if account.starts_with(acc::REVALUATION_CAPITAL.code())
        && under(
            other,
            &[
                acc::DEFERRED_TAX_LIABILITIES.code(),
                acc::DEFERRED_TAX_ASSETS.code(),
            ],
        )
    {
        return Some("4116");
    }
    if account.starts_with(acc::ACCUMULATED_EXCHANGE_DIFFERENCES.code()) && !equity(other) {
        return Some("4113");
    }
    if account.starts_with(acc::OTHER_REVALUATION_CAPITAL.code()) && !equity(other) {
        return Some("4116");
    }
    None
}

/// The row of the use of the profit (Дт 44) by the credit account.
fn profit_use_row(cr: &str) -> Option<&'static str> {
    match cr {
        c if c.starts_with("671") => Some("4200"),
        c if c.starts_with("40") => Some("4205"),
        c if c.starts_with("43") => Some("4210"),
        c if c.starts_with("642") => Some("4215"),
        c if c.starts_with("477") || c.starts_with("66") => Some("4225"),
        c if c.starts_with("47") || c.starts_with("48") => Some("4220"),
        _ => None,
    }
}

/// Form № 4 for the year `from..=to`.
pub struct EquityInputs<'a> {
    pub entries: &'a [StoredGlEntry],
    /// Exact form 1 at the beginning (day before `from`) and at the end of the year.
    pub begin: &'a StatementColumn,
    pub end: &'a StatementColumn,
    /// Net result of form 2 (2350 − 2355), exact.
    pub net_result: Amount,
    /// The changes of the months before the start of the books `(line, column, amount)`
    /// (`Builder::pre_start_equity`).
    pub adjust: &'a [(String, String, Amount)],
}

/// Exact values of form № 4 and its diagnostics.
pub fn equity(
    ctx: &ReadCtx<'_>,
    inp: &EquityInputs<'_>,
    ed: &Edition,
) -> Result<(TableValues, Vec<Diagnostic>)> {
    let def = ed
        .table("4")
        .ok_or_else(|| Error::internal("видання форми № 4 без таблиці «4»"))?;
    let mut t = TableValues::default();
    let mut diagnostics = Vec::new();
    for (col, lines) in COLUMN_LINES {
        t.set("4000", col, lines_value(inp.begin, lines));
    }
    t.add("4100", "7", inp.net_result);
    let mut rows = Rows {
        ctx,
        chart: ctx.chart()?,
        f4_lines: HashMap::new(),
    };
    let mut unclassified: BTreeMap<(String, String), (Amount, Id)> = BTreeMap::new();
    for e in inp.entries {
        let g = &e.entry;
        let (dr, cr) = (column_of(&g.dr), column_of(&g.cr));
        if !is_equity_change(g, dr, cr) {
            continue;
        }
        let row = match rows.of(g)? {
            Some(row) => row,
            None => {
                let k = unclassified
                    .entry((g.dr.to_string(), g.cr.to_string()))
                    .or_insert((Amount::ZERO, e.recorder_id));
                k.0 += g.amount;
                "4290".to_string()
            }
        };
        // Debit of a «credit» column decreases it; debit of 45, 46 increases the brackets.
        if let Some((col, credit_increases)) = dr {
            t.add(
                &row,
                col,
                if credit_increases {
                    -g.amount
                } else {
                    g.amount
                },
            );
        }
        if let Some((col, credit_increases)) = cr {
            t.add(
                &row,
                col,
                if credit_increases {
                    g.amount
                } else {
                    -g.amount
                },
            );
        }
    }
    for (line, col, v) in inp.adjust {
        t.add(line, col, *v);
    }
    t.apply(def);
    for ((dr, cr), (amount, doc)) in unclassified {
        diagnostics.push(
            Notice::new(
                N::EquityMovementUnclassified,
                format!(
                    "Зміну капіталу Дт {dr} Кт {cr} на {} показано в рядку 4290 «Інші зміни в капіталі»: стаття руху капіталу не вказана, а кореспонденція не типова",
                    money(amount)
                ),
            )
            .link(Link::Document { id: doc })
            .into(),
        );
    }
    diagnostics.extend(end_mismatches(&t, inp.end));
    Ok((t, diagnostics))
}

/// Whether an entry changes the equity in form № 4. The result comes from form 2, opening balances
/// (00) are not changes of the year, and an entry within one column changes nothing.
fn is_equity_change(
    g: &GlEntry,
    dr: Option<(&'static str, bool)>,
    cr: Option<(&'static str, bool)>,
) -> bool {
    let of_result = |a: &str| a.starts_with(module_sdk_ledger::acc::FINANCIAL_RESULTS.code());
    let column = |side: Option<(&'static str, bool)>| side.map(|(column, _)| column);
    !of_result(&g.dr) && !of_result(&g.cr) && !is_opening_entry(g) && column(dr) != column(cr)
}

/// The rows of form № 4 by entry.
struct Rows<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    chart: Chart,
    /// The row of each equity movement item, by id.
    f4_lines: HashMap<String, Option<String>>,
}

impl Rows<'_, '_> {
    /// The row of the item on an equity side, else that of the typical correspondence; `None` for an
    /// entry not classified.
    fn of(&mut self, g: &GlEntry) -> Result<Option<String>> {
        for (account, sub) in [(&g.dr, &g.dr_sub), (&g.cr, &g.cr_sub)] {
            if column_of(account).is_none() {
                continue;
            }
            let item = self
                .chart
                .get(account)
                .and_then(|a| a.subconto_index("equity_movement"))
                .and_then(|i| sub.get(i).cloned().flatten());
            if let Some(id) = item
                && let Some(row) = self.of_item(&id)?
            {
                return Ok(Some(row));
            }
        }
        Ok(typical_row(&g.dr, &g.cr).map(str::to_string))
    }

    fn of_item(&mut self, id: &str) -> Result<Option<String>> {
        if let Some(v) = self.f4_lines.get(id) {
            return Ok(v.clone());
        }
        let v = match self.ctx.catalog_item_opt(&Id::parse(id)?)? {
            Some(c) if c.catalog_type == EquityMovement::CODE => {
                c.data_draft::<EquityMovementData>().strict()?.f4_line
            }
            _ => None,
        }
        .filter(|s| !s.is_empty());
        self.f4_lines.insert(id.to_string(), v.clone());
        Ok(v)
    }
}

/// X6: 4300 = form 1 at the end of the year, column by column.
fn end_mismatches(t: &TableValues, end: &StatementColumn) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for (col, lines) in COLUMN_LINES {
        let line = lines.join(" + ");
        let got = t.get("4300", col);
        let want = lines_value(end, lines);
        if got != want {
            diagnostics.push(
                Notice::new(
                    N::EquityEndMismatch,
                    format!(
                        "Форма № 4, рядок 4300 графа {col}: {} не дорівнює рядку {line} балансу на кінець року {} (різниця {})",
                        money(got),
                        money(want),
                        money(got - want)
                    ),
                )
                .cause("Зміни капіталу без відображення у звіті: проводки з рахунком 79 поза закриттям року або незакритий результат попереднього року")
                .into(),
            );
        }
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typical_correspondences() {
        // Дт 443 Кт 671 → 4200, Дт 443 Кт 43 → 4210
        assert_eq!(typical_row("443", "671"), Some("4200"));
        assert_eq!(typical_row("443", "43"), Some("4210"));
        assert_eq!(typical_row("443", "401"), Some("4205"));
        assert_eq!(typical_row("443", "477"), Some("4225"));
        assert_eq!(typical_row("443", "474"), Some("4220"));
        assert_eq!(typical_row("46", "401"), Some("4240"));
        assert_eq!(typical_row("311", "401"), Some("4240"));
        assert_eq!(typical_row("311", "46"), Some("4245"));
        assert_eq!(typical_row("45", "311"), Some("4260"));
        assert_eq!(typical_row("311", "45"), Some("4265"));
        assert_eq!(typical_row("401", "45"), Some("4270"));
        assert_eq!(typical_row("401", "672"), Some("4275"));
        assert_eq!(typical_row("103", "411"), Some("4111"));
        assert_eq!(typical_row("411", "131"), Some("4111"));
        assert_eq!(typical_row("411", "54"), Some("4116"));
        assert_eq!(typical_row("411", "441"), Some("4290"));
        assert_eq!(typical_row("441", "361"), None);
        assert_eq!(column_of("443"), Some(("7", true)));
        assert_eq!(column_of("46"), Some(("8", false)));
        assert_eq!(column_of("361"), None);
    }
}
