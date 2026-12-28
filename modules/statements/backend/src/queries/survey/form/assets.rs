//! Sections 8 and 9: the non-current assets and the capital investments, in whole thousands.

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;

use super::{Node, Value, cell, line, note, section, units0, units1};
use crate::queries::survey::compute::{AssetMoves, Survey};
use crate::queries::survey::rounding;

/// The rows of section 8 with their labels.
pub(super) const S8_ROWS: &[(&str, &str)] = &[
    (
        "1000",
        "Усього вартість необоротних активів (сума ряд. 1100, 1300)",
    ),
    ("1100", "Матеріальні активи (сума ряд. 1110–1200)"),
    ("1110", "житлові будинки"),
    ("1120", "нежитлові будівлі"),
    ("1130", "інженерні споруди"),
    ("1140", "машини, обладнання та інвентар"),
    ("1150", "транспортні засоби"),
    ("1160", "земельні ділянки"),
    ("1161", "капітальні витрати на поліпшення земель"),
    ("1170", "довгострокові біологічні активи рослинництва"),
    ("1180", "довгострокові біологічні активи тваринництва"),
    ("1190", "інші матеріальні активи"),
    ("1200", "інвестиційна нерухомість"),
    ("1300", "Нематеріальні активи"),
    ("1400", "Незавершені капітальні інвестиції"),
    ("1500", "Необоротні активи, утримувані для продажу"),
];

/// The rows of section 9.1.
pub(super) const S9_ROWS: &[(&str, &str)] = &[
    ("2000", "Усього капітальних інвестицій (рахунок 15)"),
    ("2100", "Матеріальні активи"),
    ("2110", "житлові будинки"),
    ("2111", "із ряд. 2110 – житло для продажу (із рахунку 23)"),
    ("2120", "нежитлові будівлі"),
    ("2130", "інженерні споруди"),
    ("2140", "машини, обладнання та інвентар"),
    ("2141", "із ряд. 2140 – комп'ютерна техніка"),
    (
        "2142",
        "із ряд. 2140 – інше електричне й електронне устатковання",
    ),
    ("2143", "із ряд. 2140 – меблі та приладдя"),
    ("2144", "із ряд. 2140 – комунікаційне обладнання"),
    ("2150", "транспортні засоби"),
    ("2151", "із ряд. 2150 – автотранспортні засоби"),
    ("2160", "земельні ділянки"),
    ("2161", "капітальні витрати на поліпшення земель"),
    ("2170", "довгострокові біологічні активи рослинництва"),
    ("2180", "довгострокові біологічні активи тваринництва"),
    ("2190", "інші матеріальні активи"),
    (
        "2201",
        "вартість обладнання, що забезпечує функціонування будівель та інженерних споруд",
    ),
    ("2300", "Нематеріальні активи"),
    ("2310", "права користування природними ресурсами та майном"),
    (
        "2311",
        "із ряд. 2310 – права користування земельною ділянкою",
    ),
    (
        "2315",
        "права на комерційні позначення, об'єкти промислової власності",
    ),
    ("2321", "програмне забезпечення"),
    ("2322", "активи з розвідки"),
    (
        "2323",
        "авторське право і суміжні з ним права (крім програмного забезпечення і баз даних)",
    ),
    ("2324", "бази даних"),
    (
        "2501",
        "витрати на оплату послуг юристів, оцінювачів, агентів із нерухомості, пов'язані з переходом прав власності",
    ),
];

/// The rows of section 9.2 and the rows of 9.1 they belong to.
pub(super) const S92_ROWS: &[(&str, &str, &[&str])] = &[
    ("5000", "Усього", &["2000"]),
    ("5110", "житлові будинки", &["2110"]),
    ("5120", "нежитлові будівлі", &["2120"]),
    ("5130", "інженерні споруди", &["2130"]),
    ("5140", "машини, обладнання та інвентар", &["2140"]),
    ("5150", "транспортні засоби", &["2150"]),
    (
        "5321",
        "програмне забезпечення та бази даних",
        &["2321", "2324"],
    ),
];

/// The columns of section 8 in the edition with 14 columns (№ 202): `(column, label)`.
const S8_COLUMNS_14: &[(&str, &str)] = &[
    ("1", "Первісна (переоцінена) вартість на початок року"),
    ("2", "Переоцінка (дооцінка +, уцінка –)"),
    ("3", "Вартість активів, що надійшли за рік"),
    ("4", "Із гр. 3 – вартість уведених у дію нових активів"),
    ("5", "Вартість активів, що вибули за рік"),
    ("6", "у тому числі унаслідок продажу"),
    ("7", "у тому числі унаслідок ліквідації"),
    ("8", "із гр. 7 – унаслідок небезпечних подій"),
    (
        "9",
        "пошкодження, знищення, викрадення у результаті збройної агресії Російської Федерації",
    ),
    ("10", "Інші зміни вартості активів за рік (+/–)"),
    ("11", "Первісна (переоцінена) вартість на кінець року"),
    ("12", "Залишкова вартість на початок року"),
    ("13", "Залишкова вартість на кінець року"),
    ("14", "Нараховано амортизації за рік"),
];

/// The columns of section 8 in the edition with 13 columns (№ 96).
pub(super) const S8_COLUMNS_13: &[(&str, &str)] = &[
    ("1", "Первісна (переоцінена) вартість на початок року"),
    ("2", "Переоцінка (дооцінка +, уцінка –)"),
    ("3", "Вартість активів, що надійшли за рік"),
    ("4", "Із гр. 3 – вартість уведених у дію нових активів"),
    ("5", "Вартість активів, що вибули за рік"),
    ("6", "у тому числі унаслідок продажу"),
    ("7", "у тому числі унаслідок ліквідації"),
    ("8", "із гр. 7 – унаслідок небезпечних подій"),
    ("9", "Інші зміни вартості активів за рік (+/–)"),
    ("10", "Первісна (переоцінена) вартість на кінець року"),
    ("11", "Залишкова вартість на початок року"),
    ("12", "Залишкова вартість на кінець року"),
    ("13", "Нараховано амортизації за рік"),
];

/// The columns of section 9.1.
pub(super) const S9_COLUMNS: &[(&str, &str)] = &[
    ("1", "Капітальні інвестиції (сума гр. 2, 3, 4, 5)"),
    ("2", "придбання та створення нових активів"),
    ("3", "придбання активів, які були у використанні"),
    (
        "4",
        "поліпшення, вдосконалення, реконструкція, модернізація",
    ),
    ("5", "капітальний ремонт"),
    (
        "6",
        "Із гр. 1 – вартість активів, придбаних за договором фінансового лізингу",
    ),
];

/// The columns of section 9.2.
pub(super) const S92_COLUMNS: &[(&str, &str)] = &[
    (
        "1",
        "Сума ПДВ, сплачена у зв'язку з витратами на капітальні інвестиції",
    ),
    ("2", "Із гр. 1 – сума податкового кредиту з ПДВ"),
];

/// Section 8 in whole thousands; the totals are the sums of the rounded rows and «інші зміни»
/// closes every row: end = start + revaluation + received − disposed + other.
pub(super) fn assets_section(s: &Survey, checks: &mut Vec<String>) -> Node {
    let ed = &s.edition;
    let cols = if ed.asset_columns == 14 {
        S8_COLUMNS_14
    } else {
        S8_COLUMNS_13
    };

    let zero = AssetMoves::default();
    let mut rows: Vec<(String, Vec<Amount>)> = Vec::new();
    for (code, _) in S8_ROWS {
        if *code == "1500" && !ed.assets_held_for_sale {
            continue;
        }
        // saturate: a fixed asset line without movements is all zeros
        let moves = s.assets.get(*code).unwrap_or(&zero);
        rows.push((code.to_string(), asset_row(code, moves, cols)));
    }
    let values = presented_section(&ed.assets, cols, rows, rounding::WHOLE);

    let mut out = section(format!(
        "{}. Наявність і рух необоротних активів, амортизація (тис. грн у цілих числах)",
        ed.section_number(8)
    ));
    for row in value_rows(S8_ROWS, cols, &values) {
        out = out.child(row);
    }

    // The residual value is not above the original one (Роз'яснення, розд. XIII).
    let last = cols.len() - 1;
    if let Some(total) = values.get("1000")
        && total.get(last - 1) > total.get(last - 3)
    {
        checks.push("Розділ 8: залишкова вартість на кінець року більша за первісну".into());
    }
    out
}

/// The exact values of a row of section 8 in the order of its columns (UAH). The land has no wear,
/// and the investments not finished yet have neither wear nor new assets.
fn asset_row(code: &str, m: &AssetMoves, cols: &[(&str, &str)]) -> Vec<Amount> {
    let land = code == "1160";
    let unfinished = matches!(code, "1400" | "1500");
    let zero = Amount::ZERO;

    let other = m.end - (m.start + m.revaluation + m.received - m.disposed);
    // The residual value of the investments in progress is a «Х» cell of the form № 96. The blank of
    // the edition with 14 columns (№ 202) is not checked, so the row keeps the value there.
    let crossed_out = code == "1400" && cols.len() == S8_COLUMNS_13.len();
    let (residual_start, residual_end) = if crossed_out {
        (zero, zero)
    } else if land || unfinished {
        (m.start, m.end)
    } else {
        (m.start - m.wear_start, m.end - m.wear_end)
    };

    let mut row = vec![
        m.start,
        m.revaluation,
        m.received,
        if unfinished { zero } else { m.received_new },
        m.disposed,
        m.sold,
        m.liquidated,
        zero,
    ];
    // The edition with 14 columns also has the losses of the armed aggression (column 9).
    if cols.len() == 14 {
        row.push(zero);
    }
    row.extend([
        other,
        m.end,
        residual_start,
        residual_end,
        if unfinished { zero } else { m.depreciation },
    ]);
    row
}

/// The rows of a section that have values, with a cell for each column.
fn value_rows<'a>(
    rows: &'a [(&'a str, &'a str)],
    cols: &'a [(&'a str, &'a str)],
    values: &'a BTreeMap<String, Vec<i64>>,
) -> impl Iterator<Item = Node> + 'a {
    rows.iter().filter_map(move |(code, label)| {
        let values = values.get(*code)?;
        let mut row = line(code, *label, None);
        for ((col, col_label), v) in cols.iter().zip(values) {
            row = row.child(cell(code, col, col_label, Value::Int(*v)));
        }
        Some(row)
    })
}

/// Section 9.1 and 9.2 in whole thousands.
pub(super) fn capex_section(s: &Survey, checks: &mut Vec<String>) -> Node {
    let ed = &s.edition;
    let values = presented_section(&ed.capex, S9_COLUMNS, capex_rows(s), rounding::WHOLE);

    let mut by_kind = note("9.1. Розподіл капітальних інвестицій за видами активів");
    for row in value_rows(S9_ROWS, S9_COLUMNS, &values) {
        by_kind = by_kind.child(row);
    }

    let gr5 = units1(
        s.activities
            .values()
            .map(|a| a.capex)
            .fold(Amount::ZERO, |x, y| x + y),
    );
    if total_of(&values, "2100") * 10 < gr5 - 5 {
        checks.push(
            "Розділ 9: рядок 2100 гр. 1 має бути не менший за графу 5 рядка 300 розділу 3".into(),
        );
    }

    section(format!(
        "{}. Капітальні інвестиції (без ПДВ, тис. грн у цілих числах)",
        ed.section_number(9)
    ))
    .child(by_kind)
    .child(capex_vat(s, &values, checks))
}

/// The exact values of the rows of section 9.1 (UAH; гр. 5 is not distinguished from the
/// improvements).
fn capex_rows(s: &Survey) -> Vec<(String, Vec<Amount>)> {
    S9_ROWS
        .iter()
        .map(|(code, _)| {
            // saturate: a capital investment line without movements is all zeros
            let m = s.capex_rows.get(*code).cloned().unwrap_or_default();
            let v = vec![
                m.total(),
                m.new,
                m.used,
                m.improvement,
                Amount::ZERO,
                m.lease,
            ];
            (code.to_string(), v)
        })
        .collect()
}

/// Column 1 of a row of section 9.1.
fn total_of(values: &BTreeMap<String, Vec<i64>>, code: &str) -> i64 {
    let total = values.get(code).and_then(|r| r.first().copied());
    // saturate: a capital investment line without a value is zero
    total.unwrap_or(0)
}

/// Section 9.2, the VAT of the capital investments.
fn capex_vat(s: &Survey, values: &BTreeMap<String, Vec<i64>>, checks: &mut Vec<String>) -> Node {
    let mut out = note(
        "9.2. ПДВ за окремими видами активів: гр. 1 — сума ПДВ, сплачена у ціні придбання; гр. 2 — із гр. 1 сума податкового кредиту з ПДВ",
    );
    for (code, label, rows) in S92_ROWS {
        let v = units0(vat_of(s, rows));
        let capex: i64 = rows.iter().map(|r| total_of(values, r)).sum();
        if v > 0 && v * 4 > capex {
            checks.push(format!(
                "Розділ 9.2, рядок {code}: ПДВ більше 25 % капітальних інвестицій за видом активів (Роз'яснення, розд. XI.1)"
            ));
        }
        out = out.child(
            line(code, *label, None)
                .child(cell(
                    code,
                    S92_COLUMNS[0].0,
                    S92_COLUMNS[0].1,
                    Value::Int(v),
                ))
                .child(cell(
                    code,
                    S92_COLUMNS[1].0,
                    S92_COLUMNS[1].1,
                    Value::Int(v),
                )),
        );
    }
    out
}

/// The VAT of rows of section 9.1; of the total row, that of every row that is not a detail.
fn vat_of(s: &Survey, rows: &[&str]) -> Amount {
    if rows == ["2000"] {
        return s
            .capex_rows
            .iter()
            .filter(|(k, _)| !is_detail(k))
            .map(|(_, m)| m.vat)
            .fold(Amount::ZERO, |x, y| x + y);
    }
    rows.iter()
        // saturate: a capital investment line without movements has no VAT
        .map(|r| s.capex_rows.get(*r).map_or(Amount::ZERO, |m| m.vat))
        .fold(Amount::ZERO, |x, y| x + y)
}

/// The presented values of section 8 or 9.1 ([`rounding::section`]). `rows` holds the exact values
/// of the non-total rows, in the order of the columns `cols`; the totals of the form controls
/// (1000, 1100; 2000, 2100) are added here. Returns row → the values of `cols`.
fn presented_section(
    data: &rounding::SectionRounding,
    cols: &[(&str, &str)],
    rows: Vec<(String, Vec<Amount>)>,
    step: u32,
) -> BTreeMap<String, Vec<i64>> {
    let mut cells: Vec<(String, BTreeMap<String, Amount>)> = rows
        .into_iter()
        .filter(|(code, _)| !data.rows.contains_key(code))
        .map(|(code, v)| {
            let m = cols
                .iter()
                .zip(v)
                .map(|((col, _), x)| ((*col).to_string(), x))
                .collect();
            (code, m)
        })
        .collect();
    // The exact values of the totals: the sums of their rows (each total over rows that are no
    // total, so the order of the formulas does not matter).
    let leaves = |total: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![total.to_string()];
        while let Some(t) = stack.pop() {
            match data.rows.get(&t) {
                Some(f) => stack.extend(f.split('+').map(|x| x.trim().to_string())),
                None => out.push(t),
            }
        }
        out
    };
    let mut totals = Vec::new();
    for total in data.rows.keys() {
        let parts = leaves(total);
        let mut m: BTreeMap<String, Amount> = BTreeMap::new();
        for (_, v) in cells.iter().filter(|(c, _)| parts.contains(c)) {
            for (col, x) in v {
                *m.entry(col.clone()).or_default() += *x;
            }
        }
        for (col, _) in cols {
            m.entry((*col).to_string()).or_default();
        }
        totals.push((total.clone(), m));
    }
    cells.splice(0..0, totals);
    rounding::section(data, &cells, step)
        .into_iter()
        .map(|(row, v)| {
            let values = cols
                .iter()
                // saturate: a column without a value in the row is zero
                .map(|(col, _)| v.get(*col).copied().unwrap_or(0))
                .collect();
            (row, values)
        })
        .collect()
}

/// The rows «із ряд. …» of section 9.1 (not added to the totals).
fn is_detail(code: &str) -> bool {
    matches!(
        code,
        "2111"
            | "2141"
            | "2142"
            | "2143"
            | "2144"
            | "2151"
            | "2311"
            | "2310"
            | "2315"
            | "2321"
            | "2322"
            | "2323"
            | "2324"
    )
}
