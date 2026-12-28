//! How the official form is described: every tag a form fills in its body is either a header detail
//! the program fills from the card ([`crate::forms::standard`]) or is on the paper form, as a named
//! line ([`FieldSpec`], [`crate::FormPackage::lines_from`]) or a column of a described table
//! ([`TableSpec`]). So «Показники», the reconciliation printout, the messages and the declaration
//! documents name each line as the official form does, not by its XML tag.
//!
//! The official form has requirements beyond the XSD (where nearly every ДПС element has
//! `minOccurs="0"`). A field that a note on the form requires blocks the export when empty
//! ([`required_issues`]), whether the note requires it in every document (the schema overlay
//! `engine/crates/regforms/xsd/<package>/blank-required.tsv`, [`crate::forms::BLANK_REQUIRED`]: a
//! field of `<Form>Required`, so a module that leaves it out does not compile) or in some documents
//! ([`FieldSpec::required_with`]).
//!
//! Breaking the rules of the description is a problem of the package ([`description_problems`],
//! part of [`crate::FormPackage::problems`]: D10, an error of the application build): a line
//! without its code or name, a graph that is not a code of the official form, a column outside a
//! table, a table column of the XSD described as a line. A form registered with a tag the package
//! says nothing about ([`undescribed_xsd`]) is an error of the application build too, with no
//! exceptions ([`crate::registry::RegForms`]): every cell is described, left empty for a reason
//! ([`FormPackage::leaves_empty`]) or, if the form asks for a value the program does not give yet,
//! open under its name on the form ([`FormPackage::open_cells`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::document::{FieldSpec, FormData, Issue, IssueSource, Place, Required};
use crate::package::FormPackage;
use crate::schemas;
use crate::xsd::body::slots;
use kernel::values::form_line::is_line_code;

/// The name of a graph (графа) of a form's lines, when the same name holds across the whole form
/// (the months of a quarter in F0500111).
// The same applies to the two single tax rates of a legal entity (графи 3, 4). A graph whose
// meaning differs by section (№ 1-ПВ) is not named, and «Показники» show «графа N». This is a plain
// comment because of the size budget of `api.module regforms` (`MODULE_FULL_BUDGET`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformGraph")]
pub struct GraphSpec {
    /// The graph code as the official form prints it (`3`, `4а`).
    pub code: String,
    /// Its name («1-й місяць кварталу»).
    pub label: String,
}

/// A table of the official form (the `ROWNUM` rows of the XSD): its number and name as printed, its
/// columns in the order of the form, and its sections (parts the form shows separately), each with
/// the rule that selects its rows.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformTable")]
pub struct TableSpec {
    /// The table number on the official form («1.1», «2.1», «1»): the key of its columns.
    pub id: String,
    /// The name of the table («Таблиця 1.1. Податкові зобов'язання …»).
    pub title: String,
    /// Column tags in the order of the official form; their descriptions are the form's
    /// [`FieldSpec`]s with [`Place::Column`].
    pub columns: Vec<String>,
    /// Sections of the table; empty means a single part.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<SectionSpec>,
    /// The column descriptions until the table is added to a package ([`FormPackage::table_of`]
    /// moves them to the form's fields).
    #[serde(skip)]
    #[schemars(skip)]
    pub(crate) specs: Vec<FieldSpec>,
}

/// A section of a table: its name and the rows it takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformTableSection")]
pub struct SectionSpec {
    pub title: String,
    pub rule: SectionRule,
}

/// Which rows of a table a section takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", tag = "kind")]
#[schemars(rename = "RegformSectionRule")]
pub enum SectionRule {
    /// Rows whose column `tag` has one of `values` (the 4ДФ income code, the operation kind of a
    /// register).
    ValueIn { tag: String, values: Vec<String> },
    /// The rows no other section of the table takes.
    Rest,
}

impl TableSpec {
    pub fn new(id: &str, title: &str) -> Self {
        TableSpec {
            id: id.to_string(),
            title: title.to_string(),
            columns: Vec::new(),
            sections: Vec::new(),
            specs: Vec::new(),
        }
    }

    /// A column of the table: [`FieldSpec::column`] (with its overrides).
    pub fn column(mut self, mut spec: FieldSpec) -> Self {
        // A line passed as a column stays a line, and the package then reports a problem (an XSD
        // column described as a line).
        if let Place::Column { table, .. } = &mut spec.place {
            *table = self.id.clone();
        }
        self.columns.push(spec.tag.clone());
        self.specs.push(spec);
        self
    }

    /// Several columns `(tag, graph, name)` in the order of the official form.
    pub fn columns(self, cols: &[(&str, &str, &str)]) -> Self {
        cols.iter().fold(self, |t, (tag, graph, label)| {
            t.column(FieldSpec::column(tag, graph, label))
        })
    }

    /// A section of the table.
    pub fn section(mut self, title: &str, rule: SectionRule) -> Self {
        self.sections.push(SectionSpec {
            title: title.to_string(),
            rule,
        });
        self
    }
}

/// The tag of a line in a module's catalog of lines ([`FormPackage::lines_from`]): the XSD tag and,
/// if the line has several graphs, the graph it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineTag {
    pub tag: String,
    pub graph: Option<String>,
}

impl LineTag {
    /// The line has one value.
    pub fn single(tag: impl Into<String>) -> Self {
        LineTag {
            tag: tag.into(),
            graph: None,
        }
    }

    /// The line's value in graph `graph`.
    pub fn at(tag: impl Into<String>, graph: &str) -> Self {
        LineTag {
            tag: tag.into(),
            graph: Some(graph.to_string()),
        }
    }
}

/// The descriptions of a part of the form `code` that is a grid of rows and graphs: the rows
/// `(line, name)` from the catalog the module already prints and computes by, and the tag of each
/// cell from its row and graph (`("0190", "3")` → `R0190G3`). A tag the XSD does not have is a cell
/// crossed out on the form («Х») or a heading, and has no description.
///
/// ```
/// use regforms::blank::grid;
/// let rows = [("1000", "Нематеріальні активи"), ("1001", "первісна вартість")];
/// let cells = grid("J0900108", rows, &["3", "4"], |line, graph| format!("R{line}G{graph}"));
/// assert_eq!(cells[0].tag, "R1000G3");
/// assert_eq!(cells.len(), 4);
/// ```
pub fn grid<'a>(
    code: &str,
    rows: impl IntoIterator<Item = (&'a str, &'a str)>,
    graphs: &[&str],
    tag: impl Fn(&str, &str) -> String,
) -> Vec<FieldSpec> {
    let body = body_of(code);
    let mut out = Vec::new();
    for (line, label) in rows {
        for graph in graphs {
            let tag = tag(line, graph);
            // An unknown schema crosses nothing out: the package reports it (`FormPackage::problems`).
            let crossed_out = matches!(&body, Ok(b) if !b.contains_key(&tag));
            if !crossed_out {
                out.push(FieldSpec::new(&tag, line, label).graph(graph));
            }
        }
    }
    out
}

/// Whether `tag` is a header detail the program fills from the card and the request
/// ([`crate::autofill`]); the program describes it, not the official form.
pub fn is_header_requisite(tag: &str) -> bool {
    crate::forms::standard::ALL.contains(&tag)
}

/// A header detail of a file (`BuiltFile::requisites`): its tag and the name the accountant reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformRequisite")]
pub struct Requisite {
    pub tag: String,
    /// «Податковий номер», «Керівник».
    pub label: String,
}

impl Requisite {
    pub(crate) fn of(tag: &str) -> Self {
        Requisite {
            tag: tag.to_string(),
            // saturate: every standard field has a name (`every_requisite_has_a_name`)
            label: requisite_label(tag).unwrap_or_default().to_string(),
        }
    }
}

/// The details of the header of a tax service document and their names, as an accountant reads them
/// (the tags of the table of `crate::autofill`).
const REQUISITES: &[(&str, &str)] = &[
    ("HZ", "Звітний документ"),
    ("HZN", "Звітний новий документ"),
    ("HZU", "Уточнюючий документ"),
    ("HZY", "Звітний рік"),
    ("HZM", "Звітний місяць"),
    ("HZKV", "Звітний квартал"),
    ("H1KV", "Звітний період — I квартал"),
    ("HHY", "Звітний період — півріччя"),
    ("H3KV", "Звітний період — три квартали"),
    ("HY", "Звітний період — рік"),
    ("HNAME", "Найменування (ПІБ)"),
    ("FIRM_NAME", "Найменування (ПІБ)"),
    ("HTIN", "Податковий номер (ЄДРПОУ, РНОКПП)"),
    ("FIRM_EDRPOU", "Код за ЄДРПОУ"),
    ("HNPDV", "Індивідуальний податковий номер"),
    ("HLOC", "Адреса"),
    ("HZIP", "Поштовий індекс"),
    ("FIRM_ZIP", "Поштовий індекс"),
    ("FIRM_OBL", "Місцезнаходження: назва області"),
    ("FIRM_RAYON", "Місцезнаходження: назва району"),
    (
        "FIRM_TERGROM",
        "Місцезнаходження: назва територіальної громади",
    ),
    ("FIRM_CITY", "Місцезнаходження: назва населеного пункту"),
    ("FIRM_RAYGOR", "Місцезнаходження: назва району в місті"),
    (
        "FIRM_STREET",
        "Місцезнаходження: назва вулиці/провулку, площі тощо",
    ),
    ("FIRM_DOM1", "Місцезнаходження: № будинку"),
    ("FIRM_KORPUS", "Місцезнаходження: № корпусу"),
    ("FIRM_KVART", "Місцезнаходження: № квартири/офісу"),
    ("ZIP_FACT", "Адреса здійснення діяльності: поштовий індекс"),
    ("OBL_FACT", "Адреса здійснення діяльності: назва області"),
    ("RAYON_FACT", "Адреса здійснення діяльності: назва району"),
    (
        "TERGROM_FACT",
        "Адреса здійснення діяльності: назва територіальної громади",
    ),
    (
        "CITY_FACT",
        "Адреса здійснення діяльності: назва населеного пункту",
    ),
    (
        "RAYGOR_FACT",
        "Адреса здійснення діяльності: назва району в місті",
    ),
    (
        "STREET_FACT",
        "Адреса здійснення діяльності: назва вулиці/провулку, площі тощо",
    ),
    ("DOM1_FACT", "Адреса здійснення діяльності: № будинку"),
    ("KORPUS_FACT", "Адреса здійснення діяльності: № корпусу"),
    (
        "KVART_FACT",
        "Адреса здійснення діяльності: № квартири/офісу",
    ),
    ("HTEL", "Телефон"),
    ("VIK_TEL", "Телефон"),
    ("HEMAIL", "Електронна пошта"),
    ("VIK_EMAIL", "Електронна пошта"),
    ("HSTI", "Контролюючий орган"),
    ("HKVED", "Код основного виду діяльності (КВЕД)"),
    ("FIRM_KVED", "Код основного виду діяльності (КВЕД)"),
    ("HKVED_S", "Основний вид діяльності"),
    ("HKATOTTG", "Код за КАТОТТГ"),
    ("KATOTTG_FACT", "Код за КАТОТТГ"),
    ("HKOATUU", "Код за КОАТУУ"),
    ("HKOATUU_S", "Територія за КОАТУУ"),
    ("HKOPFG", "Код за КОПФГ"),
    ("HKOPFG_S", "Організаційно-правова форма"),
    ("HKIL", "Кількість працівників"),
    ("HBOS", "Керівник"),
    ("RUK", "Керівник"),
    ("HKBOS", "РНОКПП керівника"),
    ("HBUH", "Головний бухгалтер"),
    ("HKBUH", "РНОКПП головного бухгалтера"),
    ("HFILL", "Дата заповнення"),
    ("OBL", "Область"),
    ("RAY", "Район"),
];

/// The name of a header detail; «Показники» and the reconciliation printout show it instead of the
/// XSD tag.
pub fn requisite_label(tag: &str) -> Option<&'static str> {
    REQUISITES
        .iter()
        .find(|(of, _)| *of == tag)
        .map(|(_, label)| *label)
}

/// Returns `spec`, the description of a field of form `code`, with the requirement of the schema
/// overlay added if the official form requires the field in every document
/// ([`crate::forms::blank_required`]).
pub(crate) fn with_blank_requirement(code: &str, mut spec: FieldSpec) -> FieldSpec {
    if let Some(note) = crate::forms::blank_required(code, &spec.tag) {
        spec.required = Some(Required {
            note: note.to_string(),
            when: None,
            conditional: false,
        });
    }
    spec
}

/// The body tags of the XSD of `code`, each mapped to whether it is a table column (`ROWNUM`).
fn body_of(code: &str) -> Result<BTreeMap<String, bool>, String> {
    let schema = schemas::schema(code).map_err(|e| e.to_string())?;
    let body = slots(&schema, "DECLARBODY")?;
    Ok(body
        .iter()
        .map(|s| (s.decl.name.clone(), s.column))
        .collect())
}

/// Problems in a package's description of the official form (part of [`FormPackage::problems`]).
pub fn description_problems(p: &FormPackage) -> Vec<String> {
    let mut out = required_undescribed(p);
    let codes: BTreeSet<&String> = p
        .fields
        .keys()
        .chain(p.tables.keys())
        .chain(p.graphs.keys())
        .chain(p.left_empty.keys())
        .chain(p.open.keys())
        .collect();
    for code in codes {
        let Ok(body) = body_of(code) else {
            // An unknown schema is reported separately (FormPackage::problems).
            continue;
        };
        field_problems(p, code, &body, &mut out);
        table_problems(p, code, &mut out);
        left_empty_problems(p, code, &body, &mut out);
        open_problems(p, code, &body, &mut out);
        for g in p.graphs_of(code) {
            if !is_line_code(&g.code) || g.label.trim().is_empty() {
                out.push(format!(
                    "графа {code} «{}»: потрібні код і назва графи бланка",
                    g.code
                ));
            }
        }
    }
    out
}

/// Schema overlay: a field the form requires must be described (the package checks it and
/// «Показники» show it by its line).
fn required_undescribed(p: &FormPackage) -> Vec<String> {
    let mut out = Vec::new();
    for code in std::iter::once(&p.code).chain(&p.annexes) {
        for (_, tag, _) in crate::forms::BLANK_REQUIRED
            .iter()
            .filter(|(c, _, _)| c == code)
        {
            if !p.specs(code).iter().any(|s| s.tag == *tag) {
                out.push(format!(
                    "{code}.{tag}: обов'язкове за бланком (blank-required.tsv) поле без опису бланка"
                ));
            }
        }
    }
    out
}

/// The problems of the fields described for the form `code`, whose tags are `body` (`true`: a
/// column of a table).
fn field_problems(
    p: &FormPackage,
    code: &str,
    body: &BTreeMap<String, bool>,
    out: &mut Vec<String>,
) {
    let mut seen = BTreeSet::new();
    for s in p.specs(code) {
        let at = format!("опис поля {code}.{}", s.tag);
        if !seen.insert(s.tag.as_str()) {
            out.push(format!("{at}: тег описано двічі"));
        }
        if s.label.trim().is_empty() {
            out.push(format!("{at}: немає назви показника за бланком"));
        }
        // A requirement that applies to every document comes only from the schema overlay (a
        // field of `<Form>Required`), so the structure and the check share one source.
        if s.required.as_ref().is_some_and(|r| r.when.is_none())
            && crate::forms::blank_required(code, &s.tag).is_none()
        {
            out.push(format!(
                "{at}: обов'язковість у кожному документі задає накладка схем blank-required.tsv, а не опис поля"
            ));
        }
        let column = body.get(&s.tag).copied();
        out.extend(
            place_problems(&s.place, column, p.tables_of(code))
                .into_iter()
                .map(|problem| format!("{at}: {problem}")),
        );
    }
}

/// The problems of the place of a field on the form; `column` — whether its tag is a column of a
/// table in the XSD, `None` for a tag the XSD does not have.
fn place_problems(place: &Place, column: Option<bool>, tables: &[TableSpec]) -> Vec<String> {
    let mut out = Vec::new();
    match place {
        Place::Line { line, graph } => {
            if !is_line_code(line) {
                out.push(format!(
                    "«{line}» — не код рядка бланка (графу задає .graph(), таблицю — TableSpec)"
                ));
            }
            if column == Some(true) {
                out.push(
                    "тег — графа таблиці XSD, опишіть його колонкою таблиці бланка (TableSpec)"
                        .to_string(),
                );
            }
            if let Some(g) = graph
                && !is_line_code(g)
            {
                out.push(format!("«{g}» — не код графи бланка"));
            }
        }
        Place::Column { table, graph } => {
            if !tables.iter().any(|t| &t.id == table) {
                out.push("колонка поза описаною таблицею бланка (TableSpec::column)".to_string());
            }
            if !is_line_code(graph) {
                out.push(format!("«{graph}» — не код графи бланка"));
            }
            if column == Some(false) {
                out.push(
                    "тег — окреме поле XSD, а не графа таблиці: опишіть його рядком".to_string(),
                );
            }
        }
    }
    out
}

/// The problems of the tables described for the form `code`.
fn table_problems(p: &FormPackage, code: &str, out: &mut Vec<String>) {
    let tables = p.tables_of(code);
    for t in tables {
        let at = format!("таблиця {code} «{}»", t.id);
        if t.title.trim().is_empty() {
            out.push(format!("{at}: немає назви таблиці бланка"));
        }
        if t.columns.is_empty() {
            out.push(format!("{at}: немає граф"));
        }
        if tables.iter().filter(|x| x.id == t.id).count() > 1 {
            out.push(format!("{at}: номер таблиці повторюється"));
        }
        for s in &t.sections {
            if let SectionRule::ValueIn { tag, .. } = &s.rule
                && !t.columns.contains(tag)
            {
                out.push(format!(
                    "{at}: розділ «{}» відбирає рядки за {tag}, якого немає серед граф таблиці",
                    s.title
                ));
            }
        }
    }
}

/// Errors for the requirements of the official form: fields that a note on the form requires (the
/// schema overlay, [`FieldSpec::required_with`]) and that `data` leaves empty. Each is a data error
/// (the package is not exported), worded as on the form, with its note.
pub fn required_issues(p: &FormPackage, data: &FormData) -> Vec<Issue> {
    p.specs(&data.code)
        .iter()
        .filter_map(|s| {
            let req = s.required.as_ref()?;
            if !req.applies(data) {
                return None;
            }
            let filled = match &s.place {
                Place::Line { .. } => data.values.contains_key(&s.tag),
                Place::Column { .. } => data.rows.get(&s.tag).is_some_and(|r| !r.is_empty()),
            };
            if filled {
                return None;
            }
            let mut issue = Issue::error(
                IssueSource::Data,
                &data.code,
                format!(
                    "Не заповнено {} «{}» — обов'язкове за бланком: {}",
                    s.place_text(),
                    s.label,
                    req.note
                ),
            )
            .at(&s.tag);
            issue.line = Some(s.issue_line());
            Some(issue)
        })
        .collect()
}

/// How the program treats a cell of an official form (a tag in the body of its XSD).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellState<'p> {
    /// A header detail, filled from the card and the request ([`is_header_requisite`]).
    Requisite,
    /// Described on the form: the module fills it, and «Показники» shows it by its line.
    Described,
    /// Never filled, for the reason given ([`FormPackage::leaves_empty`]).
    LeftEmpty { reason: &'p str },
    /// The official form asks for the value and the program does not fill it yet: named as on the
    /// form, with a note on what is missing ([`FormPackage::open_cells`]).
    Open { note: &'p str },
    /// None of these: a form registered with such a cell is an error of the application build.
    Undescribed,
}

/// A cell of an official form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell<'p> {
    /// A column of a table (`ROWNUM`).
    pub column: bool,
    pub state: CellState<'p>,
}

/// The cells of the head of many forms that no form of the program fills, and why: said once for all
/// forms. The description of a form that does fill one overrides it.
const LEFT_EMPTY_IN_EVERY_FORM: &[(&str, &str)] =
    &[("HDDGV", NO_JOINT_ACTIVITY), ("HNDGV", NO_JOINT_ACTIVITY)];

const NO_JOINT_ACTIVITY: &str = "дата й номер договору про спільну діяльність: окремого обліку спільної діяльності програма не веде, тож декларацій за таким договором не складає";

fn left_empty_in_every_form(tag: &str) -> Option<&'static str> {
    LEFT_EMPTY_IN_EVERY_FORM
        .iter()
        .find(|(of, _)| *of == tag)
        .map(|(_, reason)| *reason)
}

/// The cells of the official form `code` by tag, generated from its XSD, each with its state in
/// the package. A description that contradicts this list is a problem of the package
/// ([`description_problems`]), and a filled cell that is declared empty is an error of the document
/// ([`filled_though_left_empty`]).
pub fn cells<'p>(p: &'p FormPackage, code: &str) -> Result<BTreeMap<String, Cell<'p>>, String> {
    let described: BTreeSet<&str> = p.specs(code).iter().map(|s| s.tag.as_str()).collect();
    let state = |tag: &str| {
        if is_header_requisite(tag) {
            CellState::Requisite
        } else if described.contains(tag) {
            CellState::Described
        } else if let Some(empty) = p.left_empty(code).iter().find(|e| e.covers(tag)) {
            CellState::LeftEmpty {
                reason: &empty.reason,
            }
        } else if let Some(reason) = left_empty_in_every_form(tag) {
            CellState::LeftEmpty { reason }
        } else if let Some(open) = p.open(code).iter().find(|o| o.names(tag)) {
            CellState::Open { note: &open.note }
        } else {
            CellState::Undescribed
        }
    };
    Ok(body_of(code)?
        .into_iter()
        .map(|(tag, column)| {
            let state = state(&tag);
            (tag, Cell { column, state })
        })
        .collect())
}

/// The cells of the official form `code` that the package says nothing about
/// ([`CellState::Undescribed`]).
pub fn undescribed_xsd(p: &FormPackage, code: &str) -> Result<Vec<String>, String> {
    tags_in(p, code, |state| state == CellState::Undescribed)
}

/// The cells of the official form `code` that the form asks for and the program does not fill yet
/// ([`CellState::Open`]).
pub fn open_xsd(p: &FormPackage, code: &str) -> Result<Vec<String>, String> {
    tags_in(p, code, |state| matches!(state, CellState::Open { .. }))
}

fn tags_in(
    p: &FormPackage,
    code: &str,
    take: impl Fn(CellState<'_>) -> bool,
) -> Result<Vec<String>, String> {
    Ok(cells(p, code)?
        .into_iter()
        .filter(|(_, cell)| take(cell.state))
        .map(|(tag, _)| tag)
        .collect())
}

/// The problems of a registered form: the cells of the form and its annexes that the package says
/// nothing about (D10, an error of the application build).
pub fn undescribed_problems(p: &FormPackage) -> Vec<String> {
    std::iter::once(&p.code)
        .chain(&p.annexes)
        .filter_map(|code| {
            // An unknown schema is reported by `FormPackage::problems`.
            let left = undescribed_xsd(p, code).ok()?;
            (!left.is_empty()).then(|| {
                format!(
                    "клітинки {code} без опису бланка ({}): {} — опишіть їх, \
                     назвіть причину, чому вони порожні, або, якщо бланк їх вимагає, \
                     а програма ще не заповнює, внесіть до переліку відкритих",
                    left.len(),
                    left.join(", ")
                )
            })
        })
        .collect()
}

/// Cells of a form that the official form asks for and the program does not fill yet
/// ([`FormPackage::open_cells`]).
#[derive(Debug, Clone)]
pub struct OpenCells {
    /// The cells by their places and names on the official form.
    pub specs: Vec<FieldSpec>,
    /// The table of the official form the cells are the columns of, if no described table has them.
    pub table: Option<TableSpec>,
    /// What the program does not do, as the accountant reads it.
    pub note: String,
}

impl OpenCells {
    fn names(&self, tag: &str) -> bool {
        self.specs.iter().any(|s| s.tag == tag)
    }
}

/// The problems of the open cells: the rules of a description, no note, a cell that is a header
/// detail, described, left empty or open twice.
fn open_problems(
    p: &FormPackage,
    code: &str,
    body: &BTreeMap<String, bool>,
    out: &mut Vec<String>,
) {
    let open = p.open(code);
    let tables: Vec<TableSpec> = p
        .tables_of(code)
        .iter()
        .chain(open.iter().filter_map(|o| o.table.as_ref()))
        .cloned()
        .collect();
    let mut seen = BTreeSet::new();
    for (note, s) in open
        .iter()
        .flat_map(|o| o.specs.iter().map(move |s| (&o.note, s)))
    {
        let at = format!("відкрита клітинка {code}.{}", s.tag);
        if note.trim().is_empty() {
            out.push(format!("{at}: не сказано, чого програма не робить"));
        }
        if !seen.insert(s.tag.as_str()) {
            out.push(format!("{at}: названо двічі"));
        }
        if s.label.trim().is_empty() {
            out.push(format!("{at}: немає назви показника за бланком"));
        }
        let Some(column) = body.get(&s.tag).copied() else {
            out.push(format!("{at}: такого поля немає в XSD"));
            continue;
        };
        out.extend(
            place_problems(&s.place, Some(column), &tables)
                .into_iter()
                .map(|problem| format!("{at}: {problem}")),
        );
        if is_header_requisite(&s.tag)
            || p.specs(code).iter().any(|d| d.tag == s.tag)
            || p.left_empty(code).iter().any(|e| e.covers(&s.tag))
        {
            out.push(format!(
                "{at}: клітинка вже описана або порожня з причиною — приберіть її з переліку відкритих"
            ));
        }
    }
}

/// Cells of a form that the program never fills ([`FormPackage::leaves_empty`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftEmpty {
    /// Tags of the XSD; `*` stands for any characters (`T2RXXXXG*`).
    pub tags: Vec<String>,
    /// Why, as the accountant reads it: «…, бо …».
    pub reason: String,
}

impl LeftEmpty {
    fn covers(&self, tag: &str) -> bool {
        self.tags.iter().any(|pattern| matches_tag(pattern, tag))
    }
}

/// Whether `tag` is one of the tags `pattern` stands for.
fn matches_tag(pattern: &str, tag: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else {
        return pattern == tag;
    };
    let Some(tail) = tag.strip_prefix(start) else {
        return false;
    };
    // The shortest text for `*` that lets the rest match.
    tail.char_indices()
        .map(|(at, _)| at)
        .chain([tail.len()])
        .any(|at| tail.get(at..).is_some_and(|t| matches_tag(rest, t)))
}

/// The problems of the cells the package leaves empty: no reason, tags the form does not have, or a
/// cell that is filled after all (described, or a header detail).
fn left_empty_problems(
    p: &FormPackage,
    code: &str,
    body: &BTreeMap<String, bool>,
    out: &mut Vec<String>,
) {
    for empty in p.left_empty(code) {
        let at = format!("порожні клітинки {code} «{}»", empty.tags.join(", "));
        if empty.reason.trim().is_empty() {
            out.push(format!("{at}: немає причини, чому їх не заповнюємо"));
        }
        for pattern in &empty.tags {
            if !body.keys().any(|tag| matches_tag(pattern, tag)) {
                out.push(format!("{at}: у формі немає жодного поля {pattern}"));
            }
        }
        for tag in body.keys().filter(|tag| empty.covers(tag)) {
            if is_header_requisite(tag) || p.specs(code).iter().any(|s| &s.tag == tag) {
                out.push(format!(
                    "{at}: поле {tag} описане на бланку, тобто заповнюється"
                ));
            }
        }
    }
}

/// Errors for the cells that `data` fills although the package leaves them empty or open: the reason
/// or the note given is not true.
pub fn filled_though_left_empty(p: &FormPackage, data: &FormData) -> Vec<Issue> {
    let empty = p.left_empty(&data.code);
    let described = |tag: &str| p.specs(&data.code).iter().any(|s| s.tag == tag);
    let open = p.open(&data.code);
    let left_empty = |tag: &str| {
        empty.iter().any(|e| e.covers(tag))
            || open.iter().any(|o| o.names(tag))
            || (left_empty_in_every_form(tag).is_some() && !described(tag))
    };
    let filled: BTreeSet<&String> = data.values.keys().chain(data.rows.keys()).collect();
    filled
        .into_iter()
        .filter(|tag| left_empty(tag))
        .map(|tag| {
            Issue::error(
                IssueSource::Data,
                &data.code,
                format!("Поле {tag} заповнено, хоча опис форми лишає його порожнім"),
            )
            .at(tag)
        })
        .collect()
}

/// The tags `data` fills that are neither header details nor described on the official form of the
/// package (the invariant checked on a filled document).
pub fn undescribed_filled(p: &FormPackage, data: &FormData) -> Vec<String> {
    let described: BTreeSet<&str> = p.specs(&data.code).iter().map(|s| s.tag.as_str()).collect();
    data.values
        .keys()
        .chain(data.rows.keys())
        .filter(|t| !is_header_requisite(t) && !described.contains(t.as_str()))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InYear;
    use crate::forms::{Dec0, Dec2, J0200126};

    fn base() -> FormPackage {
        FormPackage::new("J0200126").periods(&[InYear::Month])
    }

    #[test]
    fn a_described_line_says_the_line_and_its_name() {
        let p = base().field(FieldSpec::new(
            "R11GB",
            "1.1",
            "Операції за основною ставкою",
        ));
        assert!(description_problems(&p).is_empty(), "{:?}", p.problems());
        let s = &p.specs("J0200126")[0];
        assert_eq!(s.place_text(), "рядок 1.1");
        assert_eq!(s.line(), Some("1.1"));
    }

    #[test]
    fn a_line_without_a_name_or_with_a_graph_in_its_code_is_a_problem() {
        let p = base()
            .field(FieldSpec::new("R11GB", "1.1", " "))
            .field(FieldSpec::new("R11G1", "1.1, гр. 1", "База"));
        let problems = description_problems(&p);
        assert!(
            problems.iter().any(|x| x.contains("R11GB: немає назви")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|x| x.contains("не код рядка бланка")),
            "{problems:?}"
        );
    }

    #[test]
    fn a_graph_of_a_line_is_a_code_of_the_blank_and_may_be_named() {
        let p = base().field(FieldSpec::new("R11GB", "1.1", "ПДВ").graph("4"));
        assert!(description_problems(&p).is_empty());
        assert_eq!(p.specs("J0200126")[0].place_text(), "рядок 1.1, графа 4");
        let wrong = base().field(FieldSpec::new("R11GB", "1.1", "ПДВ").graph("гр.,4"));
        assert!(
            description_problems(&wrong)
                .iter()
                .any(|x| x.contains("не код графи"))
        );
        let named = base()
            .graphs("J0200126", &[("4", "Сума ПДВ")])
            .field(FieldSpec::new("R11GB", "1.1", "ПДВ").graph("4"));
        assert!(description_problems(&named).is_empty());
        assert_eq!(named.graphs_of("J0200126")[0].label, "Сума ПДВ");
    }

    #[test]
    fn a_column_stands_in_a_table_and_a_line_is_not_a_column() {
        // Annex Д1 J0200526: T111RXXXXG… are columns of a table.
        let ok = FormPackage::new("J0200526")
            .periods(&[InYear::Month])
            .table_of(
                "J0200526",
                TableSpec::new("1.1", "Таблиця 1.1").column(FieldSpec::column(
                    "T111RXXXXG2",
                    "2",
                    "Найменування",
                )),
            );
        assert!(description_problems(&ok).is_empty(), "{:?}", ok.problems());
        let as_line = FormPackage::new("J0200526")
            .periods(&[InYear::Month])
            .field(FieldSpec::new("T111RXXXXG2", "1", "Найменування"));
        assert!(
            description_problems(&as_line)
                .iter()
                .any(|x| x.contains("графа таблиці XSD"))
        );
        let loose = FormPackage::new("J0200526")
            .periods(&[InYear::Month])
            .field(FieldSpec::column("T111RXXXXG2", "2", "Найменування"));
        assert!(
            description_problems(&loose)
                .iter()
                .any(|x| x.contains("поза описаною таблицею"))
        );
    }

    #[test]
    fn a_field_required_by_the_blank_and_left_empty_is_an_error_of_the_data() {
        let p = base().field(
            FieldSpec::new("R12GB", "1.2", "ПДВ 7 %")
                .required_with(&[J0200126::R11GA.name()], "примітка 2 бланка"),
        );
        let mut d = FormData::new("J0200126");
        assert!(required_issues(&p, &d).is_empty());
        d.put(J0200126::R11GA, Dec0::from(100));
        let issues = required_issues(&p, &d);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(issues[0].is_error());
        assert_eq!(issues[0].field.as_deref(), Some("R12GB"));
        assert_eq!(issues[0].line.as_deref(), Some("1.2"));
        assert!(
            issues[0].message.contains("рядок 1.2 «ПДВ 7 %»")
                && issues[0].message.contains("примітка 2 бланка"),
            "{}",
            issues[0].message
        );
        d.put(J0200126::R12GB, Dec0::from(7));
        assert!(required_issues(&p, &d).is_empty());
    }

    /// Schema overlay (`engine/crates/regforms/xsd/J0103509/blank-required.tsv`): note 3 of the
    /// official form requires row 12 of a legal entity's declaration in every document. So it is a
    /// field of `J0103509Required`, its description carries the requirement, and leaving it
    /// undescribed is a problem of the package.
    #[test]
    fn a_field_the_blank_requires_in_every_document_comes_from_the_overlay_of_the_schemas() {
        use crate::forms::{Int, J0103509, J0103509Required};
        assert!(crate::forms::blank_required("J0103509", "R012G4").is_some());
        let f = J0103509::new(J0103509Required {
            HNY: Int::from(1u32),
            R012G3: Dec2::from(kernel::Amount::ZERO),
            R012G4: Dec2::from(kernel::Amount::ZERO),
        });
        assert_eq!(f.R012G4, Dec2::from(kernel::Amount::ZERO));
        let bare = FormPackage::new("J0103509").periods(&[InYear::Quarter]);
        assert!(
            description_problems(&bare)
                .iter()
                .any(|x| x.contains("J0103509.R012G4: обов'язкове за бланком")),
            "{:?}",
            description_problems(&bare)
        );
        let p = bare
            .field(FieldSpec::new("R012G3", "12", "Загальна сума"))
            .field(FieldSpec::new("R012G4", "12", "Загальна сума"));
        let s = &p.specs("J0103509")[1];
        assert!(
            s.required
                .as_ref()
                .is_some_and(|r| r.note.contains("примітка 3"))
        );
        let issues = required_issues(&p, &FormData::new("J0103509"));
        assert_eq!(issues.len(), 2, "{issues:?}");
    }

    #[test]
    fn every_requisite_has_a_name() {
        for tag in crate::forms::standard::ALL {
            assert!(
                requisite_label(tag).is_some_and(|l| !l.is_empty()),
                "the requisite {tag} has no name"
            );
        }
        assert_eq!(requisite_label("R11GA"), None);
    }

    #[test]
    fn a_cell_left_empty_with_a_reason_is_not_open() {
        let p = base()
            .field(FieldSpec::new("R11GB", "1.1", "ПДВ"))
            .leaves_empty("J0200126", &["R12G*"], "ставки 7 % програма не веде");
        assert!(description_problems(&p).is_empty(), "{:?}", p.problems());
        let cells = cells(&p, "J0200126").unwrap();
        assert_eq!(cells["R11GB"].state, CellState::Described);
        assert_eq!(cells["HNAME"].state, CellState::Requisite);
        assert_eq!(
            cells["R12GB"].state,
            CellState::LeftEmpty {
                reason: "ставки 7 % програма не веде"
            }
        );
        assert_eq!(cells["R21GA"].state, CellState::Undescribed);
    }

    #[test]
    fn a_cell_left_empty_and_filled_is_an_error() {
        let p = base().leaves_empty("J0200126", &["R12GB"], "ставки 7 % програма не веде");
        let mut d = FormData::new("J0200126");
        d.put(J0200126::R11GB, Dec0::from(1));
        assert!(filled_though_left_empty(&p, &d).is_empty());
        d.put(J0200126::R12GB, Dec0::from(2));
        let issues = filled_though_left_empty(&p, &d);
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(issues[0].is_error());
        assert_eq!(issues[0].field.as_deref(), Some("R12GB"));
    }

    #[test]
    fn an_open_cell_has_its_name_on_the_form_and_a_note() {
        let p = base()
            .field(FieldSpec::new("R11GB", "1.1", "ПДВ"))
            .open_cells(
                "J0200126",
                "рядка 1.2 програма не заповнює",
                [FieldSpec::new("R12GB", "1.2", "ПДВ 7 %")],
            );
        assert!(description_problems(&p).is_empty(), "{:?}", p.problems());
        assert_eq!(
            cells(&p, "J0200126").unwrap()["R12GB"].state,
            CellState::Open {
                note: "рядка 1.2 програма не заповнює"
            }
        );
        assert_eq!(open_xsd(&p, "J0200126").unwrap(), ["R12GB"]);
        assert!(
            !undescribed_xsd(&p, "J0200126")
                .unwrap()
                .contains(&"R12GB".to_string())
        );
        let mut d = FormData::new("J0200126");
        d.put(J0200126::R12GB, Dec0::from(2));
        assert_eq!(filled_though_left_empty(&p, &d).len(), 1);

        // Once the module fills the cell, its description replaces the note.
        let described = p.field(FieldSpec::new("R12GB", "1.2", "ПДВ 7 %"));
        assert!(
            description_problems(&described)
                .iter()
                .any(|x| x.contains("приберіть її з переліку відкритих"))
        );
    }

    #[test]
    fn open_columns_stand_in_a_table() {
        let columns = || {
            TableSpec::new("1.2", "Таблиця 1.2").column(FieldSpec::column(
                "T121RXXXXG2",
                "2",
                "Найменування",
            ))
        };
        let p = FormPackage::new("J0200526")
            .periods(&[InYear::Month])
            .open_table("J0200526", "таблиці немає", columns());
        assert!(description_problems(&p).is_empty(), "{:?}", p.problems());
        assert_eq!(open_xsd(&p, "J0200526").unwrap(), ["T121RXXXXG2"]);
        let wrong = FormPackage::new("J0200526")
            .periods(&[InYear::Month])
            .open_cells(
                "J0200526",
                " ",
                [
                    FieldSpec::column("T121RXXXXG2", "2", "Найменування"),
                    FieldSpec::new("R99", "9", "Немає"),
                ],
            );
        let problems = description_problems(&wrong);
        for expected in ["не сказано", "поза описаною таблицею", "немає в XSD"]
        {
            assert!(
                problems.iter().any(|x| x.contains(expected)),
                "{expected}: {problems:?}"
            );
        }
    }

    #[test]
    fn a_cell_nothing_is_said_about_is_a_problem_of_a_registered_form() {
        let problems = undescribed_problems(&base().field(FieldSpec::new("R11GB", "1.1", "ПДВ")));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("R12GB") && !problems[0].contains("R11GB"));
    }

    #[test]
    fn the_contract_of_a_joint_activity_is_left_empty_in_every_form() {
        let p = base();
        let cells = cells(&p, "J0200126").unwrap();
        for tag in ["HDDGV", "HNDGV"] {
            assert!(
                matches!(cells[tag].state, CellState::LeftEmpty { .. }),
                "{tag}"
            );
        }
        let mut d = FormData::new("J0200126");
        d.put(J0200126::HNDGV, "7".to_string());
        assert_eq!(filled_though_left_empty(&p, &d).len(), 1);
    }

    #[test]
    fn cells_left_empty_name_real_cells_that_nothing_fills_and_say_why() {
        let p = base()
            .field(FieldSpec::new("R11GB", "1.1", "ПДВ"))
            .leaves_empty("J0200126", &["R11G*"], "не ведемо")
            .leaves_empty("J0200126", &["R99*"], "не ведемо")
            .leaves_empty("J0200126", &["R12GB"], " ");
        let problems = description_problems(&p);
        for expected in [
            "поле R11GB описане",
            "немає жодного поля R99*",
            "немає причини",
        ] {
            assert!(
                problems.iter().any(|x| x.contains(expected)),
                "{expected}: {problems:?}"
            );
        }
        assert_eq!(problems.len(), 3, "{problems:?}");
    }

    #[test]
    fn a_grid_describes_the_cells_the_form_has() {
        let rows = [("1000", "Нематеріальні активи"), ("9999", "Немає в формі")];
        let cells = grid("J0900108", rows, &["3", "4", "9"], |line, graph| {
            format!("R{line}G{graph}")
        });
        let tags: Vec<&str> = cells.iter().map(|s| s.tag.as_str()).collect();
        assert_eq!(tags, ["R1000G3", "R1000G4"]);
        assert_eq!(cells[1].place_text(), "рядок 1000, графа 4");
    }

    #[test]
    fn an_asterisk_stands_for_any_characters() {
        for (pattern, tag, expected) in [
            ("T2RXXXXG*", "T2RXXXXG10", true),
            ("T2RXXXXG*", "T2RXXXXG", true),
            ("R*G3", "R012G3", true),
            ("R*G3", "R012G31", false),
            ("R01", "R011", false),
            ("*", "R011", true),
        ] {
            assert_eq!(matches_tag(pattern, tag), expected, "{pattern} {tag}");
        }
    }

    #[test]
    fn the_coverage_leaves_out_the_requisites_of_the_header() {
        let p = base().field(FieldSpec::new("R11GB", "1.1", "ПДВ"));
        let mut d = FormData::new("J0200126");
        d.put(J0200126::HNAME, "ТОВ".to_string())
            .put(J0200126::R11GB, Dec0::from(1))
            .put(J0200126::R12GB, Dec0::from(2));
        assert_eq!(undescribed_filled(&p, &d), vec!["R12GB".to_string()]);
        let left = undescribed_xsd(&p, "J0200126").unwrap();
        assert!(left.contains(&"R12GB".to_string()));
        assert!(!left.contains(&"R11GB".to_string()));
        assert!(!left.contains(&"HNAME".to_string()));
    }
}
