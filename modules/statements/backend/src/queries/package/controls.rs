//! The control relations between the forms of a package (X1–X4, X7–X9) and with the profit tax
//! return (X11).

use std::collections::BTreeMap;
use std::rc::Rc;

use chrono::Datelike;
use module_sdk_ledger::acc;
use module_sdk_ledger::format::money;
use module_sdk_ledger::ports::{ProfitTaxReturn, ProfitTaxReturnLines, year_to_date};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::year_frame::PreStartPart;

use super::{CrossControl, Package};
use crate::domain::round::{self, RoundSpec};
use crate::model::edition::{ControlSeverity, FormKind};
use crate::model::forms::{BsLine, IsLine, bs, cf, eq, is, notes};
use crate::queries::notes::LINKS;
use crate::queries::run::{ColumnSource, FormRun, RunTable, Thousands, pre_start_result};
use crate::queries::view::{number_text, thousands as units_text};
use crate::queries::{cash_flow, compute};

/// Adds the controls between the forms of the package.
pub(super) fn cross_controls(ctx: &ReadCtx<'_>, p: &mut Package) -> Result<()> {
    let balance = of_kind(p, &[FormKind::Balance]);
    let income = of_kind(p, &[FormKind::Income]);
    let cash_flow = of_kind(p, &[FormKind::CashFlow, FormKind::CashFlowIndirect]);

    if let (Some(bs), Some(is)) = (&balance, &income) {
        retained_earnings(ctx, p, bs, is)?;
    }
    if let (Some(bs), Some(cf)) = (&balance, &cash_flow) {
        cash(ctx, p, bs, cf)?;
        if cf.edition.kind == FormKind::CashFlowIndirect
            && let Some(is) = &income
        {
            indirect_result(p, cf, is);
        }
    }
    if let (Some(f4), Some(is)) = (of_code(p, "4"), &income)
        && let Some(equity) = f4.table("4")
    {
        equity_against_income(p, equity, is);
    }
    if let (Some(f5), Some(bs)) = (of_code(p, "5"), &balance) {
        notes_against_balance(p, &f5, bs);
        if let Some(is) = &income {
            notes_against_income(p, &f5, is);
        }
    }
    if let Some(is) = &income {
        profit_tax_return(ctx, p, is)?;
    }
    Ok(())
}

fn of_kind(p: &Package, kinds: &[FormKind]) -> Option<Rc<FormRun>> {
    p.forms
        .iter()
        .find(|f| kinds.contains(&f.edition.kind))
        .cloned()
}

fn of_code(p: &Package, code: &str) -> Option<Rc<FormRun>> {
    p.forms.iter().find(|f| f.edition.form == code).cloned()
}

pub(super) fn control(
    p: &mut Package,
    id: &'static str,
    label: impl Into<String>,
    ok: bool,
    severity: ControlSeverity,
    detail: String,
) {
    let label = label.into();
    let message = if ok {
        format!("Контроль {id}: {label} — виконано")
    } else {
        format!("Контроль {id}: {label} — не виконується: {detail}")
    };
    p.controls.push(CrossControl {
        id,
        label,
        ok,
        severity,
        message,
    });
}

/// The profit distributed from 44, which a control compares with the change of the retained
/// earnings. It is not a line of a form, so algorithm R rounds it on its own.
const DISTRIBUTED: &str = "44";

/// The key of the cash flows before the start that are rounded separately (algorithm R over one
/// value).
const PRE_START: &str = "pre_start";

/// Presented value in thousands of hryvnias for a control message: `135`, `−0,4`.
fn thousands(v: Thousands, step: u32) -> String {
    let text = number_text(v.abs().decimal(), if step == 100 { 1 } else { 0 });
    if v.is_negative() {
        format!("−{text}")
    } else {
        text
    }
}

/// Explains a control that holds on the exact values but not on the presented ones: gives the
/// presented values and says why they differ when the balance column «на початок року» comes from
/// the approved statements of the previous year changed afterwards.
fn presented_detail(bs: &FormRun, pairs: &[(&str, Thousands, Thousands)]) -> String {
    let step = bs.edition.step;
    let values: Vec<String> = pairs
        .iter()
        .filter(|(_, a, b)| a != b)
        .map(|(what, a, b)| format!("{what} {} ≠ {}", thousands(*a, step), thousands(*b, step)))
        .collect();
    let mut text = format!("; подані значення, тис. грн: {}", values.join("; "));
    if bs
        .column("begin")
        .is_some_and(|c| c.source == ColumnSource::Snapshot)
    {
        text.push_str(
            " — графа балансу «на початок року» взята із затвердженої звітності попереднього року, а облік того року змінено після затвердження: затвердьте звітність попереднього року повторно або замість зміни обліку того року відобразіть виправлення помилки в поточному році через нерозподілений прибуток — рядок 4010 форми № 4 (НП(С)БО 6)",
        );
    }
    text
}

/// X2: 2350 = Δ1420 + distributions of the profit (Дт 44 against other accounts than 44, 79). When
/// the column «На початок» is the opening balances on the day before the start of the books, 1420
/// already has the result of the months before the start, and 2350 counts it too.
fn retained_earnings(ctx: &ReadCtx<'_>, p: &mut Package, bs: &FormRun, is: &FormRun) -> Result<()> {
    // Line 2310 of form 2-мс is entered by hand and is not in the ledger, so the change of 1420
    // gives the result before it, 2350 + 2310.
    let profit = is.line("current", &is::NET_RESULT) + is.line("current", &is::MICRO_2310);
    let delta = bs.line("end", &bs::RETAINED_EARNINGS) - bs.line("begin", &bs::RETAINED_EARNINGS);
    let distributed = distributed_profit(ctx, p)?;
    let before_start = result_before_start(ctx, p, bs)?;
    let exact_ok = profit == delta + distributed + before_start;

    let presented_profit = is.line_presented("current", &is::NET_RESULT)
        + is.line_presented("current", &is::MICRO_2310);
    let presented_change = bs.line_presented("end", &bs::RETAINED_EARNINGS)
        - bs.line_presented("begin", &bs::RETAINED_EARNINGS)
        + round_alone(DISTRIBUTED, distributed, bs.edition.step).presented(DISTRIBUTED)
        + round_alone(PRE_START, before_start, bs.edition.step).presented(PRE_START);
    let presented_ok = presented_profit.within_one(presented_change);

    let mut detail = format!(
        "2350 = {}, Δ1420 = {}, розподіл прибутку {}",
        money(profit),
        money(delta),
        money(distributed)
    );
    if !before_start.is_zero() {
        detail.push_str(&format!(
            "; результат до початку обліку {} вже є у вступних залишках (графа «На початок»)",
            money(before_start)
        ));
    }
    if exact_ok && !presented_ok {
        detail.push_str(&presented_detail(
            bs,
            &[(
                "2350 і Δ1420 з розподілом",
                presented_profit,
                presented_change,
            )],
        ));
    }

    control(
        p,
        "X2",
        "рядок 2350 дорівнює зміні рядка 1420 з урахуванням розподілу прибутку",
        exact_ok && presented_ok,
        ControlSeverity::Warning,
        detail,
    );
    Ok(())
}

/// The result of the months before the start of the books that 1420 «На початок» has and line 2350
/// counts: nothing when the column is the state on 1 January (entered comparatives).
fn result_before_start(ctx: &ReadCtx<'_>, p: &Package, bs: &FormRun) -> Result<Amount> {
    let opening = bs
        .column("begin")
        .is_some_and(|c| c.source == ColumnSource::Opening);
    if !opening {
        return Ok(Amount::ZERO);
    }

    let pre = compute::pre_start_of(ctx, &p.org, p.period.from, p.period.to)?;
    Ok(match &pre {
        Some(pre) => pre_start_result(pre),
        None => Amount::ZERO,
    })
}

/// The profit of the period distributed from 44: movements only, because the opening balance of 44
/// (its correspondence with 00) is the beginning of the year, not a distribution.
fn distributed_profit(ctx: &ReadCtx<'_>, p: &Package) -> Result<Amount> {
    let retained = acc::RETAINED_EARNINGS;
    if ctx.account(retained.code())?.is_none() {
        return Ok(Amount::ZERO);
    }
    let turnovers =
        ctx.movement_turnovers(&p.org, &retained.account(), p.period.from, p.period.to)?;

    Ok(turnovers
        .iter()
        .filter(|r| {
            !r.corr().starts_with(retained.code())
                && !r.corr().starts_with(acc::FINANCIAL_RESULTS.code())
        })
        .map(|r| r.dr() - r.cr())
        .sum())
}

/// An amount that is not a line of a form, rounded on its own by algorithm R of the presented
/// values, like the lines of the form.
fn round_alone(key: &str, amount: Amount, step: u32) -> round::Rounded {
    round::round(
        &BTreeMap::from([(key.to_string(), amount)]),
        &RoundSpec::default(),
        step,
    )
}

/// X1: lines 3405 and 3415 of form 3 / 3-н = line 1165 of form 1 at the beginning and the end.
fn cash(ctx: &ReadCtx<'_>, p: &mut Package, bs: &FormRun, cf: &FormRun) -> Result<()> {
    // The «На початок» column of the balance sheet is the opening balances on the day before the
    // start, and form № 3 took the cash flows before the start. So 3405 is the cash at 1 January,
    // that is, the opening balances less those flows, and the control is 3405 + the flows = 1165
    // «на початок».
    let pre_net = flows_before_start(ctx, p, bs, cf)?;
    let exact_ok = cf.line("current", &cf::CASH_BEGIN) + pre_net == bs.line("begin", &bs::CASH)
        && cf.line("current", &cf::CASH_END) == bs.line("end", &bs::CASH);

    // In presented units the flows before the start are rounded separately, so the sum of two
    // rounded values may differ from the rounded balance by one unit.
    let pre_units = round_alone(PRE_START, pre_net, cf.edition.step).units()[PRE_START];
    let begin_diff =
        cf.line_units("current", &cf::CASH_BEGIN) + pre_units - bs.line_units("begin", &bs::CASH);
    let begin_units_ok = begin_diff.abs() <= i64::from(!pre_net.is_zero());
    let units_ok = begin_units_ok
        && cf.line_units("current", &cf::CASH_END) == bs.line_units("end", &bs::CASH);

    let mut detail = format!(
        "3405 = {}, 1165 на початок = {}; 3415 = {}, 1165 на кінець = {}",
        money(cf.line("current", &cf::CASH_BEGIN)),
        money(bs.line("begin", &bs::CASH)),
        money(cf.line("current", &cf::CASH_END)),
        money(bs.line("end", &bs::CASH))
    );
    if !pre_net.is_zero() {
        detail.push_str(&format!(
            "; 3405 — залишок коштів на початок року: вступні залишки (графа «На початок» балансу) мінус рух коштів до початку обліку {}",
            money(pre_net)
        ));
    }
    if exact_ok && !units_ok {
        detail.push_str(&presented_detail(
            bs,
            &[
                (
                    "3405 і 1165 на початок",
                    cf.line_presented("current", &cf::CASH_BEGIN),
                    bs.line_presented("begin", &bs::CASH),
                ),
                (
                    "3415 і 1165 на кінець",
                    cf.line_presented("current", &cf::CASH_END),
                    bs.line_presented("end", &bs::CASH),
                ),
            ],
        ));
    }
    control(
        p,
        "X1",
        "рядки 3405 і 3415 звіту про рух грошових коштів дорівнюють рядку 1165 балансу на початок і кінець року",
        exact_ok && units_ok,
        ControlSeverity::Error,
        detail,
    );
    Ok(())
}

/// The net cash flow «до початку обліку» that form № 3 took and the balance sheet «на початок»
/// (the opening balances) did not.
fn flows_before_start(
    ctx: &ReadCtx<'_>,
    p: &Package,
    bs: &FormRun,
    cf: &FormRun,
) -> Result<Amount> {
    let (Some(begin), Some(current)) = (bs.column("begin"), cf.column("current")) else {
        return Ok(Amount::ZERO);
    };
    if begin.source != ColumnSource::Opening || cf.edition.kind != FormKind::CashFlow {
        return Ok(Amount::ZERO);
    }

    let part = &PreStartPart::CashFlows;
    match compute::pre_start_covering(ctx, &p.org, current.from, current.to, part)? {
        Some(pre) => cash_flow::pre_start_net(ctx, &p.org, current.to, &pre),
        // If no cash flows before the start are entered, the beginning is the opening balances.
        None => Ok(Amount::ZERO),
    }
}

/// X7: 3500 = 2290 − 2295; 3540 = 2250.
fn indirect_result(p: &mut Package, cf: &FormRun, is: &FormRun) {
    let ok = cf.line("current", &cf::RESULT_BEFORE_TAX)
        == is.line("current", &is::RESULT_BEFORE_TAX)
        && cf.line("current", &cf::FINANCE_COSTS) == is.line("current", &is::FINANCE_COSTS);
    control(
        p,
        "X7",
        "рядок 3500 = 2290 − 2295 і рядок 3540 = 2250 звіту про фінансові результати",
        ok,
        ControlSeverity::Error,
        format!(
            "3500 = {}, 2290 = {}; 3540 = {}, 2250 = {}",
            money(cf.line("current", &cf::RESULT_BEFORE_TAX)),
            money(is.line("current", &is::RESULT_BEFORE_TAX)),
            money(cf.line("current", &cf::FINANCE_COSTS)),
            money(is.line("current", &is::FINANCE_COSTS))
        ),
    );
}

/// X3, X4: form 4 against form 2.
fn equity_against_income(p: &mut Package, equity: &RunTable, is: &FormRun) {
    let net_result = equity.exact.line(&eq::NET_RESULT, "7");
    let ok = net_result == is.line("current", &is::NET_RESULT);
    control(
        p,
        "X3",
        "рядок 4100 графа 7 звіту про власний капітал дорівнює чистому результату (2350 − 2355)",
        ok,
        ControlSeverity::Error,
        format!(
            "4100 = {}, 2350 = {}",
            money(net_result),
            money(is.line("current", &is::NET_RESULT))
        ),
    );

    let oci = is.line("current", &is::OCI);
    let f4_oci = equity.exact.line(&eq::OCI, "10");
    control(
        p,
        "X4",
        "рядок 4110 графа 10 звіту про власний капітал дорівнює іншому сукупному доходу (2460)",
        oci == f4_oci,
        ControlSeverity::Warning,
        format!("4110 = {}, 2460 = {}", money(f4_oci), money(oci)),
    );
}

/// A control between a cell of form 5 and a line of another form.
struct Pair {
    what: &'static str,
    note: Amount,
    line: Amount,
}

/// The pairs that differ, as the detail of the control names them.
fn differing(pairs: &[Pair]) -> Vec<String> {
    pairs
        .iter()
        .filter(|pair| pair.note != pair.line)
        .map(|pair| format!("{}: {} ≠ {}", pair.what, money(pair.note), money(pair.line)))
        .collect()
}

/// A cell of form 5 (or the difference of two cells of a column) that is an amount of a line of
/// the balance sheet.
struct BalanceCell {
    section: notes::Section,
    what: &'static str,
    row: &'static str,
    /// The row deducted from it.
    less: Option<&'static str>,
    col: &'static str,
    /// The column of the balance sheet.
    column: &'static str,
    line: BsLine,
}

/// The cells of form 5 compared with form 1. The columns «на початок року» are compared with column
/// 3 of form 1 (in the first year of books not from 1 January, the opening balances).
const BALANCE_CELLS: &[BalanceCell] = &[
    BalanceCell {
        section: notes::Section::Intangible,
        what: "080 гр. 3 / 1001 на початок",
        row: "080",
        less: None,
        col: "3",
        column: "begin",
        line: bs::INTANGIBLE_COST,
    },
    BalanceCell {
        section: notes::Section::Intangible,
        what: "080 гр. 4 / 1002 на початок",
        row: "080",
        less: None,
        col: "4",
        column: "begin",
        line: bs::INTANGIBLE_WEAR,
    },
    BalanceCell {
        section: notes::Section::FixedAssets,
        what: "260 − 105 гр. 3 / 1011 на початок",
        row: "260",
        less: Some("105"),
        col: "3",
        column: "begin",
        line: bs::FIXED_COST,
    },
    BalanceCell {
        section: notes::Section::FixedAssets,
        what: "260 − 105 гр. 4 / 1012 на початок",
        row: "260",
        less: Some("105"),
        col: "4",
        column: "begin",
        line: bs::FIXED_WEAR,
    },
    BalanceCell {
        section: notes::Section::Intangible,
        what: "080 гр. 14 / 1001",
        row: "080",
        less: None,
        col: "14",
        column: "end",
        line: bs::INTANGIBLE_COST,
    },
    BalanceCell {
        section: notes::Section::Intangible,
        what: "080 гр. 15 / 1002",
        row: "080",
        less: None,
        col: "15",
        column: "end",
        line: bs::INTANGIBLE_WEAR,
    },
    BalanceCell {
        section: notes::Section::FixedAssets,
        what: "260 − 105 гр. 14 / 1011",
        row: "260",
        less: Some("105"),
        col: "14",
        column: "end",
        line: bs::FIXED_COST,
    },
    BalanceCell {
        section: notes::Section::FixedAssets,
        what: "260 − 105 гр. 15 / 1012",
        row: "260",
        less: Some("105"),
        col: "15",
        column: "end",
        line: bs::FIXED_WEAR,
    },
    BalanceCell {
        section: notes::Section::FixedAssets,
        what: "105 гр. 14 / 1016",
        row: "105",
        less: None,
        col: "14",
        column: "end",
        line: bs::INVESTMENT_PROPERTY_COST,
    },
    BalanceCell {
        section: notes::Section::FixedAssets,
        what: "105 гр. 15 / 1017",
        row: "105",
        less: None,
        col: "15",
        column: "end",
        line: bs::INVESTMENT_PROPERTY_WEAR,
    },
    BalanceCell {
        section: notes::Section::CapitalInvestments,
        what: "340 гр. 4 / 1005",
        row: "340",
        less: None,
        col: "4",
        column: "end",
        line: bs::CAPITAL_INVESTMENTS,
    },
    BalanceCell {
        section: notes::Section::Cash,
        what: "690 / 1165",
        row: "690",
        less: None,
        col: "3",
        column: "end",
        line: bs::CASH,
    },
    // 870 (current biological assets) is line 1110 of the balance sheet.
    BalanceCell {
        section: notes::Section::Inventories,
        what: "920 − 870 / 1100",
        row: "920",
        less: Some("870"),
        col: "3",
        column: "end",
        line: bs::INVENTORIES,
    },
    BalanceCell {
        section: notes::Section::Inventories,
        what: "870 / 1110",
        row: "870",
        less: None,
        col: "3",
        column: "end",
        line: bs::BIOLOGICAL,
    },
];

/// X8: form 5 against form 1.
fn notes_against_balance(p: &mut Package, f5: &FormRun, bs: &FormRun) {
    let pairs: Vec<Pair> = BALANCE_CELLS
        .iter()
        .filter_map(|cell| {
            let values = &f5.table(cell.section.code())?.exact;
            let note = match cell.less {
                Some(less) => values.get(cell.row, cell.col) - values.get(less, cell.col),
                None => values.get(cell.row, cell.col),
            };
            Some(Pair {
                what: cell.what,
                note,
                line: bs.line(cell.column, &cell.line),
            })
        })
        .collect();
    if pairs.is_empty() {
        return;
    }

    let mut wrong = differing(&pairs);
    // Check the presented values too, without a tolerance: the cell takes the presented value of
    // the line (наказ № 476, `crate::queries::notes::LINKS`).
    wrong.extend(presented_links(f5, bs, "1"));
    control(
        p,
        "X8",
        "розділи I–III, VI і VIII приміток відповідають рядкам 1001–1017, 1005, 1100, 1110 і 1165 балансу (розділи I–II — і на початок року)",
        wrong.is_empty(),
        ControlSeverity::Warning,
        wrong.join("; "),
    );
}

/// The parts of section V of form 5.
const OPERATING_ROWS: &[&str] = &["440", "450", "460", "470", "480", "490"];
const EQUITY_ROWS: &[&str] = &["500", "510", "520"];
const FINANCE_ROWS: &[&str] = &["530", "540", "550", "560"];
const OTHER_ROWS: &[&str] = &["570", "580", "590", "600", "610", "620", "630"];

/// The sums of section V compared with form 2: `(name, rows, column, line of form 2)`.
const INCOME_SUMS: &[(&str, &[&str], &str, IsLine)] = &[
    (
        "розд. V А доходи / 2120",
        OPERATING_ROWS,
        "3",
        is::OTHER_OPERATING_INCOME,
    ),
    (
        "розд. V А витрати / 2180",
        OPERATING_ROWS,
        "4",
        is::OTHER_OPERATING_EXPENSES,
    ),
    (
        "розд. V Б доходи / 2200",
        EQUITY_ROWS,
        "3",
        is::EQUITY_INCOME,
    ),
    (
        "розд. V Б витрати / 2255",
        EQUITY_ROWS,
        "4",
        is::EQUITY_LOSSES,
    ),
    (
        "розд. V В доходи / 2220",
        FINANCE_ROWS,
        "3",
        is::OTHER_FINANCE_INCOME,
    ),
    (
        "розд. V В витрати / 2250",
        FINANCE_ROWS,
        "4",
        is::FINANCE_COSTS,
    ),
    ("розд. V Г доходи / 2240", OTHER_ROWS, "3", is::OTHER_INCOME),
    (
        "розд. V Г витрати / 2270",
        OTHER_ROWS,
        "4",
        is::OTHER_EXPENSES,
    ),
];

/// X9: form 5 against form 2.
fn notes_against_income(p: &mut Package, f5: &FormRun, is: &FormRun) {
    let mut pairs = Vec::new();
    if let Some(tax) = f5.table(notes::Section::ProfitTax.code()) {
        pairs.push(Pair {
            what: "1240 / 2300",
            note: tax.exact.line(&notes::PROFIT_TAX_TOTAL, "3"),
            line: is.line("current", &is::PROFIT_TAX),
        });
    }
    if let Some(section) = f5.table(notes::Section::IncomeAndExpenses.code()) {
        pairs.extend(INCOME_SUMS.iter().map(|(what, rows, col, line)| Pair {
            what,
            note: rows.iter().map(|row| section.exact.get(row, col)).sum(),
            line: is.line("current", line),
        }));
    }
    if pairs.is_empty() {
        return;
    }

    let mut wrong = differing(&pairs);
    wrong.extend(presented_links(f5, is, "2"));
    control(
        p,
        "X9",
        "рядок 1240 і розділ V приміток відповідають рядкам 2300 і 2120–2270 звіту про фінансові результати",
        wrong.is_empty(),
        ControlSeverity::Warning,
        wrong.join("; "),
    );
}

/// X8, X9 in presented values: the cells of form 5 that are lines of `form` ([`LINKS`]) whose
/// presented value differs from the presented lines of that form: «080 гр. 15 / 1002 на кінець:
/// подано 17 ≠ 16».
fn presented_links(f5: &FormRun, other: &FormRun, form: &str) -> Vec<String> {
    let step = f5.edition.step;
    LINKS
        .iter()
        .filter(|l| l.form == form)
        .filter_map(|l| {
            let t = f5.table(l.table)?;
            let a = t.units(l.row, l.col);
            let b: i64 = l.lines.iter().map(|x| other.units(l.column, x)).sum();
            (a != b).then(|| {
                let when = match l.column {
                    "begin" => "на початок року",
                    "end" => "на кінець року",
                    _ => "за звітний період",
                };
                format!(
                    "{} гр. {} / {} {when}: подано {} ≠ {} тис. грн",
                    l.row,
                    l.col,
                    l.lines.join(" + "),
                    units_text(a, step),
                    units_text(b, step)
                )
            })
        })
        .collect()
}

/// X11: the profit tax return (lines 01, 02) and the income statement at the end of a reporting
/// period.
fn profit_tax_return(ctx: &ReadCtx<'_>, p: &mut Package, is: &FormRun) -> Result<()> {
    let to = p.period.to;
    let quarter_end = matches!(to.month(), 3 | 6 | 9 | 12) && Period::of(to).last_day() == to;
    if !quarter_end {
        return Ok(());
    }
    // The tax system at the end of the reporting period (the dated tax profile).
    if !ctx.tax_profile(&p.org, to)?.tax_system.is_general() {
        return Ok(());
    }

    // Takes the return of the profit tax module (through the port of the core; without it there is
    // no control) for the year to date: I квартал, півріччя, 9 місяців, рік.
    let Some((module, period)) = ctx
        .port::<dyn ProfitTaxReturn>()
        .zip(year_to_date(Period::of(to)))
    else {
        return Ok(());
    };
    // A return that cannot be computed gives no control: its own form names the reason.
    if let Ok(decl) = module.lines(ctx, &p.org, period) {
        profit_tax_lines(p, is, &decl);
    }
    Ok(())
}

fn profit_tax_lines(p: &mut Package, is: &FormRun, decl: &ProfitTaxReturnLines) {
    let whole = |a: Amount| module_sdk_ledger::xml::round_amount_uah(a);
    let income = income_total(is);
    let income_ok = whole(income) == decl.line_01.decimal();

    if decl.special {
        // A Дія Сіті resident on the special conditions: line 01 is the income by the accounting
        // rules from 1 January (for the whole year in the combined return for the transition year);
        // lines 02–06 are empty (пп. 137.10.1 ПКУ) or cover only the general part, so line 02 is
        // not compared with form 2.
        control(
            p,
            "X11",
            "рядок 01 декларації з податку на прибуток резидента Дія Сіті на особливих умовах відповідає доходам звіту про фінансові результати",
            income_ok,
            ControlSeverity::Error,
            format!(
                "р. 01 = {}, доходи = {}",
                money(decl.line_01),
                money(income)
            ),
        );
        return;
    }

    if (decl.from.month(), decl.from.day()) != (1, 1) {
        // The general conditions of a Дія Сіті resident start within the year (after the
        // loss of the status, пп. 137.10.8 «б» ПКУ): lines 01–02 cover only that part,
        // while the statements cover the year from 1 January (unverified).
        let label = "рядки 01 і 02 декларації з податку на прибуток відповідають доходам і фінансовому результату до оподаткування";
        p.controls.push(CrossControl {
            id: "X11",
            label: label.to_string(),
            ok: true,
            severity: ControlSeverity::Error,
            message: format!(
                "Контроль X11: {label} — не застосовується: декларація на загальних умовах охоплює період з {} (до цього — особливі умови резидента Дія Сіті), а звітність — з 1 січня",
                module_sdk_ledger::kernel::format_date_ua(decl.from)
            ),
        });
        return;
    }

    let ok =
        income_ok && whole(is.line("current", &is::RESULT_BEFORE_TAX)) == decl.line_02.decimal();
    control(
        p,
        "X11",
        "рядки 01 і 02 декларації з податку на прибуток відповідають доходам і фінансовому результату до оподаткування",
        ok,
        ControlSeverity::Error,
        format!(
            "р. 01 = {}, доходи = {}; р. 02 = {}, 2290 = {}",
            money(decl.line_01),
            money(income),
            money(decl.line_02),
            money(is.line("current", &is::RESULT_BEFORE_TAX))
        ),
    );
}

/// The income of form 2: lines 2000 + 2120 + 2200 + 2220 + 2240 (2280 of the small forms).
fn income_total(is: &FormRun) -> Amount {
    if is.edition.form != "2" {
        return is.line("current", &is::TOTAL_INCOME);
    }
    [
        is::REVENUE,
        is::OTHER_OPERATING_INCOME,
        is::EQUITY_INCOME,
        is::OTHER_FINANCE_INCOME,
        is::OTHER_INCOME,
    ]
    .iter()
    .map(|l| is.line("current", l))
    .sum()
}
