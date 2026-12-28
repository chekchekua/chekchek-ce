//! The values of form № 1-підприємництво (річна) by the codes of its rows and columns: the single
//! structure that the report `statements.enterprise_survey` (`crate::reports::enterprise_survey`)
//! and the XML of the electronic form are built from. [`survey_values`] gives the sections of the
//! reporting year's edition with every line and every cell in the unit of the form, the controls of
//! the form and the notices. Nothing about rendering is decided here.
//!
//! Rounding (Роз'яснення, розд. I п. 2–5; Інструкція № 286 п. 1.9): values are in thousands of
//! hryvnias with one decimal (sections 3, 4, 5, 7) or in whole thousands (sections 8, 9), persons
//! and hours in whole numbers. Money is presented by algorithm R of the kernel
//! ([`super::rounding`]): a total of a form control is its own exact value rounded, and its lines
//! absorb the difference, one unit per line, so the controls «ряд. 300 = сума рядків», «ряд. 400 =
//! ряд. 300 гр. 6», «1000 = 1100 + 1300», «гр. 11 = гр. 1 + 2 + 3 − 5 + 10» hold in the presented
//! numbers.

mod activities;
mod assets;
mod figures;

use chrono::NaiveDate;
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::catalog::CatalogItem;
use module_sdk_ledger::format::money;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use serde::Serialize;

use super::compute::{Inputs, Survey, compute};
use super::nace;
use super::rounding;
use crate::rules::notices::survey::SurveyNotice;
use activities::Activities;

/// A cell value in the unit of the form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Value {
    /// A whole number: persons, hours, months, whole thousands of hryvnias (sections 8, 9), m².
    Int(i64),
    /// Thousands of hryvnias with one decimal, in tenths (`17310` is 1 731,0).
    Tenths(i64),
    /// A text: a code (КВЕД, NACE), a name, a date «число.місяць».
    Text(String),
    /// A «V» mark of the form (set or empty).
    Mark(bool),
    /// «Так» / «Ні».
    YesNo(bool),
}

impl Value {
    /// The value as the form prints it: «1 731,0», «15 320», «V», «Так».
    pub fn text(&self) -> String {
        match self {
            Value::Int(v) => fmt0(*v),
            Value::Tenths(v) => fmt1(*v),
            Value::Text(t) => t.clone(),
            Value::Mark(on) => {
                if *on {
                    "V".into()
                } else {
                    String::new()
                }
            }
            Value::YesNo(b) => {
                if *b {
                    "Так".into()
                } else {
                    "Ні".into()
                }
            }
        }
    }
}

/// A node of the form: a section (`group`), a line (`line` with its column 1 value or its cells as
/// children), a cell (`line` and `column`) or a text without a code.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub line: Option<String>,
    pub column: Option<String>,
    pub label: String,
    pub value: Option<Value>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub group: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
}

impl Node {
    pub fn child(mut self, n: Node) -> Self {
        self.children.push(n);
        self
    }

    fn walk<'a>(&'a self, out: &mut Vec<&'a Node>) {
        out.push(self);
        for c in &self.children {
            c.walk(out);
        }
    }
}

/// The names of the official form without its values, as the sections take them: what the package of
/// the electronic form describes its fields by.
pub mod names {
    use super::super::edition::{SurveyEdition, form};
    use super::{S3_COLUMNS, assets, figures};

    /// A line or a column: its code and its name on the form.
    pub type Named = (&'static str, &'static str);

    /// The edition with the code `code`.
    pub fn edition(code: &str) -> Option<SurveyEdition> {
        form().editions.into_iter().find(|e| e.code == code)
    }

    /// The lines of the sections 1, 2 and 4–7, with one figure of the enterprise in each.
    pub fn figures(ed: &SurveyEdition) -> Vec<(String, String)> {
        figures::line_names(ed)
    }

    /// The columns 1–17 of section 3.
    pub fn activity_columns() -> Vec<Named> {
        S3_COLUMNS
            .iter()
            .map(|(column, label, _)| (*column, *label))
            .collect()
    }

    /// The rows of section 9.2.
    pub fn vat_rows() -> Vec<Named> {
        assets::S92_ROWS
            .iter()
            .map(|(line, label, _)| (*line, *label))
            .collect()
    }

    /// The rows of section 8.
    pub const ASSET_ROWS: &[Named] = assets::S8_ROWS;
    /// The columns of section 8 in the edition № 96.
    pub const ASSET_COLUMNS: &[Named] = assets::S8_COLUMNS_13;
    /// The rows of section 9.1.
    pub const CAPEX_ROWS: &[Named] = assets::S9_ROWS;
    /// The columns of section 9.1.
    pub const CAPEX_COLUMNS: &[Named] = assets::S9_COLUMNS;
    /// The columns of section 9.2.
    pub const VAT_COLUMNS: &[Named] = assets::S92_COLUMNS;
    /// The columns of section 7.
    pub const STOCK_COLUMNS: &[Named] = figures::STOCK_COLUMNS;
}

/// The form for a year: the edition, the deadline, the sections with their values, and the
/// controls.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormValues {
    pub year: i32,
    /// The code of the edition (`96`, `202`) and its order.
    pub edition: String,
    pub order: String,
    pub deadline: NaiveDate,
    pub title: String,
    pub number: String,
    pub sections: Vec<Node>,
    /// The controls of the form and of the Роз'яснення that do not hold.
    pub checks: Vec<String>,
    /// Remarks on the figures ([`SurveyNotice::Remark`]): the report shows them above its table,
    /// and the S0400124 package as its remarks.
    #[serde(skip)]
    pub notices: Vec<Notice>,
}

impl FormValues {
    /// Every node of the form, depth first.
    pub fn nodes(&self) -> Vec<&Node> {
        let mut out = Vec::new();
        for s in &self.sections {
            s.walk(&mut out);
        }
        out
    }

    /// The value of the cell `line` × `column` (column `1` for a line with one value). The first
    /// match is returned, because a КВЕД class is a line both of section III and of section XI.
    pub fn value(&self, line: &str, column: &str) -> Option<&Value> {
        self.nodes()
            .into_iter()
            .find(|n| n.line.as_deref() == Some(line) && n.column.as_deref() == Some(column))
            .and_then(|n| n.value.as_ref())
    }
}

/// The form of `org` for `year` with the values the accountant entered.
pub fn survey_values(ctx: &ReadCtx<'_>, org: &Id, year: i32, inputs: Inputs) -> Result<FormValues> {
    let s = compute(ctx, org, year, inputs)?;
    let card = ctx.catalog_item_of(Organization::CODE, org)?;
    let cal = NormCalendar::load(ctx)?;
    let table = nace::NaceTable::load(ctx)?;
    form_values(&cal, &s, &card, &table)
}

/// The columns of section 3: `(column, label, Eurostat code)`.
const S3_COLUMNS: &[(&str, &str, &str)] = &[
    (
        "1",
        "Середня кількість працівників (середньооблікова кількість штатних працівників, середня кількість зовнішніх сумісників та працюючих за цивільно-правовими договорами), осіб",
        "220102",
    ),
    (
        "2",
        "Дохід від реалізації продукції (товарів, робіт, послуг) без ПДВ та акцизного податку",
        "250101",
    ),
    (
        "3",
        "Вартість продукції (робіт, послуг) власного виробництва для внутрішніх потреб підприємства (рахунки 15, 23)",
        "",
    ),
    (
        "4",
        "Вартість продукції власного виробництва для внутрішніх потреб підприємства з метою інвестування свого підприємства (рахунок 15)",
        "",
    ),
    (
        "5",
        "Капітальні інвестиції в матеріальні активи (без ПДВ) (рахунок 15, субрахунки 151, 152, 153, 155)",
        "260101",
    ),
    (
        "6",
        "Матеріальні витрати та витрати на оплату послуг, використані у виробництві продукції (товарів, послуг) (без ПДВ) (рахунки 23, 91, 92, 93, 94)",
        "",
    ),
    (
        "7",
        "Із гр.6 – платежі підрядникам (із рахунку 63 або із рахунку 68)",
        "240106",
    ),
    ("8", "Амортизація (рахунки 23, 83, 91, 92, 93)", ""),
    (
        "9",
        "Витрати на оплату праці (рахунки 47, 66, 81)",
        "220302",
    ),
    (
        "10",
        "Відрахування на соціальні заходи (рахунки 65, 82)",
        "220303",
    ),
    (
        "11",
        "Запаси незавершеного виробництва (рахунки 23, 25) на початок року",
        "240202",
    ),
    (
        "12",
        "Запаси незавершеного виробництва (рахунки 23, 25) на кінець року",
        "240202",
    ),
    (
        "13",
        "Запаси готової продукції (рахунки 26, 27) на початок року",
        "240202",
    ),
    (
        "14",
        "Запаси готової продукції (рахунки 26, 27) на кінець року",
        "240202",
    ),
    (
        "15",
        "Запаси товарів для перепродажу (без ПДВ) (рахунок 28) на початок року",
        "240203",
    ),
    (
        "16",
        "Запаси товарів для перепродажу (без ПДВ) (рахунок 28) на кінець року",
        "240203",
    ),
    (
        "17",
        "Вартість товарів та послуг, придбаних у звітному році для перепродажу (без ПДВ) (рахунок 28)",
        "240102",
    ),
];

/// Thousands of hryvnias with one decimal, in units of 0.1 thousand (100 UAH), for a line outside
/// every control of the form: `R(exact)` of the kernel ([`rounding::own`]).
fn units1(a: Amount) -> i64 {
    rounding::own(a, rounding::TENTHS)
}

/// Whole thousands of hryvnias for a line outside every control of the form.
fn units0(a: Amount) -> i64 {
    rounding::own(a, rounding::WHOLE)
}

/// A total and its lines in units of `step`: the total a key line, its difference one unit to a
/// line (algorithm R, [`rounding::total_of`]).
fn total_and_lines(total: &str, lines: &[(String, Amount)], step: u32) -> (i64, Vec<i64>) {
    let r = rounding::total_of(total, lines, step);
    (r.get(total), lines.iter().map(|(l, _)| r.get(l)).collect())
}

/// Splits a total headcount into whole numbers by the shares (largest remainder).
fn apportion_int(total: i64, shares: &[Exact]) -> Vec<i64> {
    let sum: Exact = shares.iter().copied().sum();
    if sum.is_zero() || total == 0 {
        return vec![0; shares.len()];
    }
    let exact: Vec<Decimal> = shares
        .iter()
        .map(|s| {
            (Exact::new(total.into()) * *s)
                .checked_div(sum)
                // saturate: with a zero total of the shares there is nothing to distribute, and
                // every part is zero
                .unwrap_or(Exact::ZERO)
                .decimal()
        })
        .collect();
    let mut out: Vec<i64> = exact
        .iter()
        // saturate: the floor of a part of a whole-number total fits i64
        .map(|d| d.floor().try_into().unwrap_or(0))
        .collect();
    let mut left = total - out.iter().sum::<i64>();
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(exact[i] - exact[i].floor()));
    for i in order {
        if left <= 0 {
            break;
        }
        out[i] += 1;
        left -= 1;
    }
    out
}

/// «1 731,0» from units of 0.1.
fn fmt1(units: i64) -> String {
    let sign = if units < 0 { "-" } else { "" };
    let u = units.unsigned_abs();
    format!("{sign}{},{}", group(u / 10), u % 10)
}

/// «1 731»: whole numbers with grouped thousands.
fn fmt0(v: i64) -> String {
    let sign = if v < 0 { "-" } else { "" };
    format!("{sign}{}", group(v.unsigned_abs()))
}

fn group(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// A row of a section: `line`, `label` and, when `value` is set, the value of column 1.
fn line(code: &str, label: impl Into<String>, value: Option<Value>) -> Node {
    Node {
        line: Some(code.to_string()),
        column: value.as_ref().map(|_| "1".to_string()),
        label: label.into(),
        value,
        ..Default::default()
    }
}

/// A cell of a row with several columns.
fn cell(code: &str, column: &str, label: &str, value: Value) -> Node {
    Node {
        line: Some(code.to_string()),
        column: Some(column.to_string()),
        label: label.to_string(),
        value: Some(value),
        ..Default::default()
    }
}

fn section(label: String) -> Node {
    Node {
        label,
        group: true,
        ..Default::default()
    }
}

/// A row of the header without a code.
fn info(label: &str, value: String) -> Node {
    Node {
        label: label.to_string(),
        value: Some(Value::Text(value)),
        ..Default::default()
    }
}

/// A text row without a code and a value.
fn note(label: impl Into<String>) -> Node {
    Node {
        label: label.into(),
        ..Default::default()
    }
}

/// Builds the values of the form from the exact values.
pub fn form_values(
    cal: &NormCalendar,
    s: &Survey,
    card: &CatalogItem,
    nace_table: &nace::NaceTable,
) -> Result<FormValues> {
    let ed = &s.edition;
    let mut checks: Vec<String> = Vec::new();

    let acts = Activities::of(s);
    let mut sections = vec![
        figures::header(s, card)?,
        figures::structural_changes(s),
        figures::foreign_trade(s),
        acts.section(&mut checks),
        figures::products(s, &mut checks),
        figures::other_figures(s, &acts, &mut checks),
        figures::workers(cal, s, acts.total_persons, &mut checks),
        figures::materials(s),
        assets::assets_section(s, &mut checks),
        assets::capex_section(s, &mut checks),
        figures::local_units(s),
    ];
    if ed.recoding {
        sections.push(acts.recoding_section(nace_table, &mut checks));
    }

    let mut notices: Vec<Notice> = Vec::new();
    notices.extend(figures::worker_kinds_remark(s, acts.total_persons));
    notices.extend(elements_remark(s, acts.materials()));
    notices.extend(revenue_remark(s));
    notices.extend(s.notices.iter().cloned());

    Ok(FormValues {
        year: s.year.get(),
        edition: ed.code.clone(),
        order: ed.order.clone(),
        deadline: s.deadline,
        title: s.title.clone(),
        number: s.number.clone(),
        sections,
        checks,
        notices,
    })
}

/// The reconciliation of column 6 of section 3 with form 2 (Роз'яснення, розд. XIII: гр. 6 ≈
/// р. 2500 + 2520).
fn elements_remark(s: &Survey, g6: i64) -> Option<Notice> {
    let elements = units1(s.elements_material_other);
    if elements == g6 {
        return None;
    }
    Some(Notice::new(
        SurveyNotice::Remark,
        format!(
            "Графа 6 розділу 3 ({}) відрізняється від суми рядків 2500 і 2520 форми № 2 ({}) на {} тис. грн: до графи 6 не входять добові, податки (64), ЄСВ, курсові різниці, сумнівні борги, собівартість валюти, нестачі, штрафи (Роз'яснення, розд. IV.7, XIII)",
            fmt1(g6),
            fmt1(elements),
            fmt1(elements - g6)
        ),
    ))
}

/// The reconciliation of column 2 of section 3 with form 2 (Роз'яснення, розд. XIII: ряд. 300 гр. 2
/// — рахунок 70 або 70 і 71): the revenue without VAT is line 2000 and the operating lease 713.
fn revenue_remark(s: &Survey) -> Option<Notice> {
    let revenue = s
        .activities
        .values()
        .fold(Amount::ZERO, |acc, a| acc + a.revenue);
    let form2 = s.net_revenue + s.lease_income;
    if revenue == form2 {
        return None;
    }
    Some(Notice::new(
        SurveyNotice::Remark,
        format!(
            "Графа 2 розділу 3 ({}) відрізняється від рядка 2000 форми № 2 з доходом від операційної оренди (713) ({}) на {}: перевірте доходи від реалізації поза рахунками 701–704 і 713",
            money(revenue),
            money(form2),
            money(revenue - form2)
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amt(v: i64) -> Amount {
        Amount::from_int(v)
    }

    #[test]
    fn a_total_keeps_its_rounding_and_its_lines_add_up() {
        // 160 482,52 + 22 828,08 = 183 310,60 → 160,5 + 22,8 = 183,3
        let lines = |v: &[Amount]| -> Vec<(String, Amount)> {
            v.iter()
                .enumerate()
                .map(|(i, a)| (i.to_string(), *a))
                .collect()
        };
        let (t, p) = total_and_lines(
            "300",
            &lines(&[
                Amount::new(Decimal::new(16048252, 2)),
                Amount::new(Decimal::new(2282808, 2)),
            ]),
            rounding::TENTHS,
        );
        assert_eq!((t, p), (1833, vec![1605, 228]));
        // 3 × 3 333 = 9 999 → 10 thousands; the parts give 3 + 3 + 3 = 9, so one takes +1.
        let third = Amount::new(Decimal::new(3333, 0));
        let (t, p) = total_and_lines("300", &lines(&[third, third, third]), rounding::WHOLE);
        assert_eq!(t, 10);
        assert_eq!(p.iter().sum::<i64>(), 10);
        let (t, p) = total_and_lines("300", &lines(&[amt(1250), amt(1250)]), rounding::WHOLE);
        assert_eq!(p.iter().sum::<i64>(), t);
    }

    #[test]
    fn whole_persons_by_shares() {
        assert_eq!(
            apportion_int(
                7,
                &[Exact::new(Decimal::new(6, 0)), Exact::new(Decimal::ONE)]
            ),
            vec![6, 1]
        );
        assert_eq!(
            apportion_int(
                1,
                &[
                    Exact::new(Decimal::new(5, 1)),
                    Exact::new(Decimal::new(5, 1))
                ]
            )
            .iter()
            .sum::<i64>(),
            1
        );
        assert_eq!(apportion_int(0, &[Exact::new(Decimal::ONE)]), vec![0]);
    }

    #[test]
    fn values_as_the_blank_prints_them() {
        assert_eq!(Value::Tenths(17310).text(), "1 731,0");
        assert_eq!(Value::Int(16192).text(), "16 192");
        assert_eq!(Value::Mark(true).text(), "V");
        assert_eq!(Value::Mark(false).text(), "");
        assert_eq!(Value::YesNo(false).text(), "Ні");
        let f = FormValues {
            year: 2026,
            edition: "202".into(),
            order: String::new(),
            deadline: NaiveDate::from_ymd_opt(2027, 3, 1).unwrap(),
            title: String::new(),
            number: String::new(),
            sections: vec![
                section("III".into()).child(line("300", "Усього", None).child(cell(
                    "300",
                    "2",
                    "Дохід",
                    Value::Tenths(195000),
                ))),
                section("VI".into()).child(line("601", "Години", Some(Value::Int(16192)))),
            ],
            checks: Vec::new(),
            notices: Vec::new(),
        };
        assert_eq!(f.value("300", "2"), Some(&Value::Tenths(195000)));
        assert_eq!(f.value("601", "1"), Some(&Value::Int(16192)));
        assert_eq!(f.value("300", "1"), None);
    }

    #[test]
    fn numbers_of_the_blank() {
        assert_eq!(fmt1(17310), "1 731,0");
        assert_eq!(fmt1(-5), "-0,5");
        assert_eq!(fmt0(15320), "15 320");
        assert_eq!(units1(Amount::new(Decimal::new(18331060, 2))), 1833);
        assert_eq!(units0(Amount::from_int(199_500)), 200);
    }
}
