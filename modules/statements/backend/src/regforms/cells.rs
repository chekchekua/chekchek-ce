//! The cells of the statement forms: the lines the program fills, named by the editions
//! ([`crate::model::edition`], the names of the official forms), and the cells it leaves empty, each
//! group with its reason. The simplified statements in the format of Derzhstat ([`super::s01`]) have
//! the lines of their DPS twins.
//!
//! A cell the program should fill but does not (the operation is in the books, the form asks for it)
//! has no reason here: it is named in [`super::open`].

use module_sdk_ledger::xml::blank::grid;
use module_sdk_ledger::xml::{FieldSpec, FormPackage};

use super::StatementsXml as X;
use super::open;
use super::s01::SForm;
use crate::model::edition::{self, Edition, FormKind, LineDef, LineFill};

/// A line of a form: its code and its name.
type Named<'a> = (&'a str, &'a str);

/// The package of a DPS form with every cell the program knows about.
pub(super) fn with_cells(package: FormPackage, form: X) -> FormPackage {
    let code = form.code();
    let package = editions_of(code).fold(package, |package, ed| match ed.kind {
        FormKind::Equity => package
            .fields_from(code, table_cells(code, ed))
            .graphs(code, &table_graphs(ed)),
        FormKind::Notes => {
            open::of_notes(package.fields_from(code, notes_cells(code, ed)), code, ed)
        }
        FormKind::Balance | FormKind::Income | FormKind::CashFlow | FormKind::CashFlowIndirect => {
            package.fields_from(code, line_cells(code, ed, "R", "G"))
        }
    });
    let package = package.graphs(code, graphs_of(form));
    let package = package.fields_from(code, head_cells(form));
    let package = open::of_lines(package, code);

    match form {
        X::J0900108 => balance_left_empty(package, code),
        X::J0900207 => income_left_empty(package, code),
        X::J0901301 => notes_left_empty(
            package.fields_from(
                code,
                vec![FieldSpec::new(
                    super::OTHER_PROVISIONS.1,
                    super::OTHER_PROVISIONS.0,
                    "Назва вільного рядка розділу VII",
                )],
            ),
            code,
        ),
        X::J0901107 | X::J0901205 | X::J0900904 | X::J0901005 | X::J0901602 => package,
    }
}

/// The package of an S form: the lines of its DPS twin and the header of the form.
pub(super) fn with_s_cells(package: FormPackage, form: &SForm) -> FormPackage {
    let package = editions_of(form.j_code).fold(package, |package, ed| {
        let letter = match ed.kind {
            FormKind::Balance => "A",
            FormKind::Income
            | FormKind::CashFlow
            | FormKind::CashFlowIndirect
            | FormKind::Equity
            | FormKind::Notes => "B",
        };
        package.fields_from(form.code, line_cells(form.code, ed, letter, "_"))
    });

    package.fields_from(form.code, specs(S_HEAD))
}

/// The editions that the XML form `code` is made for.
fn editions_of(code: &str) -> impl Iterator<Item = &'static Edition> {
    edition::all()
        .iter()
        .filter(move |ed| ed.xml.as_ref().is_some_and(|x| x.form == code))
}

/// The cells `<prefix><line><separator><graph>` of a form of lines, with the loss line of a result
/// pair as a line of its own.
fn line_cells(code: &str, ed: &'static Edition, prefix: &str, separator: &str) -> Vec<FieldSpec> {
    let rows = ed
        .value_lines()
        .filter(|l| is_filled(l))
        .flat_map(|l| std::iter::once((l.code.as_str(), l.label.as_str())).chain(loss_line(l)));
    let graphs: Vec<&str> = ed
        .xml
        .iter()
        .flat_map(|x| &x.columns)
        .map(|g| g.trim_start_matches('G'))
        .collect();

    let mut cells = grid(code, rows, &graphs, |line, graph| {
        format!("{prefix}{line}{separator}{graph}")
    });
    for (form, line, graphs) in COMPARATIVE_ONLY {
        let line = ed.value_lines().find(|l| *form == code && l.code == *line);
        cells.extend(grid(
            code,
            line.map(|l| (l.code.as_str(), l.label.as_str())),
            graphs,
            |line, graph| format!("{prefix}{line}{separator}{graph}"),
        ));
    }
    cells
}

fn loss_line(l: &LineDef) -> Option<Named<'_>> {
    Some((l.loss.as_deref()?, l.loss_label.as_deref()?))
}

/// Whether the program fills the line: not the lines of insurers, funds and banks, and not the ones
/// that have no rule in the edition (they are left empty or open below).
fn is_filled(l: &LineDef) -> bool {
    l.fill != LineFill::Blank && !NOT_FILLED.contains(&l.code.as_str())
}

/// The lines of forms № 1, № 2 and № 3-н that nothing in the books goes to: the reasons are in
/// [`balance_left_empty`] and [`income_left_empty`]; 1526 and 3522 are open
/// ([`open::of_lines`]).
const NOT_FILLED: &[&str] = &["1526", "2275", "2305", "2610", "2615", "2650", "3522"];

/// The lines of [`NOT_FILLED`] whose graphs of the last year hold what was presented then: the
/// accountant enters it, or it comes with the statements of another program.
const COMPARATIVE_ONLY: &[(&str, &str, &[&str])] = &[
    ("J0900108", "1526", &["3"]),
    ("J0900207", "2275", &["4"]),
    ("J0900207", "2305", &["4"]),
    ("J0901602", "3522", &["5", "6"]),
];

/// The cells `R<row>G<graph>` of form № 4.
fn table_cells(code: &str, ed: &'static Edition) -> Vec<FieldSpec> {
    ed.tables
        .iter()
        .flat_map(|t| {
            let rows = t.rows.iter().filter(|r| r.has_value());
            let graphs: Vec<&str> = t.columns.iter().map(|c| c.key.as_str()).collect();
            grid(
                code,
                rows.map(|r| (r.code.as_str(), r.label.as_str())),
                &graphs,
                |line, graph| format!("R{line}G{graph}"),
            )
        })
        .collect()
}

fn table_graphs(ed: &'static Edition) -> Vec<Named<'static>> {
    ed.tables
        .iter()
        .flat_map(|t| &t.columns)
        .map(|c| (c.key.as_str(), c.label.as_str()))
        .collect()
}

/// The cells `R<row, 4 digits>G<graph>` of form № 5 that the notes are built for.
fn notes_cells(code: &str, ed: &'static Edition) -> Vec<FieldSpec> {
    ed.tables
        .iter()
        .flat_map(|t| {
            let rows = t
                .rows
                .iter()
                .filter(|r| r.has_value() && !NOTES_NOT_FILLED.contains(&r.code.as_str()));
            let graphs: Vec<&str> = t.columns.iter().map(|c| c.key.as_str()).collect();
            grid(
                code,
                rows.map(|r| (r.code.as_str(), r.label.as_str())),
                &graphs,
                |line, graph| format!("R{line:0>4}G{graph}"),
            )
            .into_iter()
            .filter(|spec| !OTHER_SIDE_ONLY.contains(&spec.tag.as_str()))
        })
        .collect()
}

/// The rows of the notes that the ledger does not fill: left empty in [`notes_left_empty`] or open
/// ([`open::of_notes`]).
const NOTES_NOT_FILLED: &[&str] = &["480", "580", "691", "921", "923", "952", "1310"];

/// The cell of section V whose other side alone is filled: the income of a finance lease (550, the
/// lessor).
const OTHER_SIDE_ONLY: &[&str] = &["R0550G3"];

/// The names of the graphs, where a graph means the same in the whole form.
fn graphs_of(form: X) -> &'static [Named<'static>] {
    match form {
        X::J0900108 => &[
            ("3", "На початок звітного періоду"),
            ("4", "На кінець звітного періоду"),
        ],
        X::J0900207 | X::J0900904 => &[
            ("3", "За звітний період"),
            ("4", "За аналогічний період попереднього року"),
        ],
        X::J0901602 => &[
            ("3", "За звітний період: надходження"),
            ("4", "За звітний період: видаток"),
            ("5", "За аналогічний період попереднього року: надходження"),
            ("6", "За аналогічний період попереднього року: видаток"),
        ],
        // The table names its graphs ([`with_cells`]).
        X::J0901005 => &[],
        // Two forms in one file, and the sections of the notes: a graph means different things.
        X::J0901107 | X::J0901205 | X::J0901301 => &[],
    }
}

/// The period in the title of the form and the mark of the standards.
fn head_cells(form: X) -> Vec<FieldSpec> {
    let of = |tag: &str, label: &str| FieldSpec::new(tag, "заголовок", label);
    let period = match form {
        X::J0900108 | X::J0901107 | X::J0901205 => "Баланс на (день і місяць)",
        X::J0900207 | X::J0900904 | X::J0901005 | X::J0901602 | X::J0901301 => "Звіт за (період)",
    };

    let mut out: Vec<FieldSpec> = form.period().iter().map(|t| of(t.name(), period)).collect();
    if let Some((income_period, year)) = form.income_period() {
        out.push(of(
            income_period.name(),
            "Звіт про фінансові результати за (період)",
        ));
        out.push(of(year.name(), "Звіт про фінансові результати за (рік)"));
    }
    out.extend(form.standards_mark().iter().map(|t| {
        of(
            t.name(),
            "Складено за національними положеннями (стандартами) бухгалтерського обліку",
        )
    }));
    out
}

/// The header of the S forms: both templates have the same fields.
const S_HEAD: &[(&str, &str)] = &[
    ("N13", "Дата: рік"),
    ("N14", "Дата: місяць"),
    ("LASTDAY", "Дата: число"),
    ("FIRM_TERR", "Територія"),
    ("KATOTTG", "Територія: код за КАТОТТГ"),
    ("FIRM_OPFNM", "Організаційно-правова форма господарювання"),
    (
        "FIRM_OPFCD",
        "Організаційно-правова форма господарювання: код за КОПФГ",
    ),
    ("FIRM_KVEDNM", "Вид економічної діяльності"),
    ("S_CH", "Середня кількість працівників, осіб"),
    ("FIRM_ADR", "Адреса"),
    ("FIRM_TELORG", "Телефон"),
    ("MY_DATE", "Баланс на (дата)"),
    ("REP_PERNM", "Звіт про фінансові результати за (період)"),
    ("FIRM_RUK", "Керівник"),
    ("FIRM_BUH", "Головний бухгалтер"),
];

fn specs(lines: &[Named<'_>]) -> Vec<FieldSpec> {
    lines
        .iter()
        .map(|(tag, label)| FieldSpec::new(tag, "заголовок", label))
        .collect()
}

/// Form № 1.
fn balance_left_empty(package: FormPackage, code: &str) -> FormPackage {
    package
        .leaves_empty(
            code,
            &["H02"],
            "звітність за міжнародними стандартами програма не складає: облік і форми — за національними положеннями (стандартами)",
        )
        .leaves_empty(
            code,
            &[
                "R1060G*", "R1065G*", "R1115G*", "R118*G*", "R1435G*", "R1531G*", "R1532G*",
                "R1533G*", "R1534G*", "R1535G*", "R1650G*", "R1670G*",
            ],
            "рядки страховиків: страхової діяльності й перестрахування програма не веде",
        )
        .leaves_empty(
            code,
            &["R1800G*"],
            "рядок недержавних пенсійних фондів: їхнього обліку програма не веде",
        )
}

/// Form № 2.
fn income_left_empty(package: FormPackage, code: &str) -> FormPackage {
    package
        .leaves_empty(
            code,
            &["R2010G*", "R2011G*", "R2012G*", "R2013G*", "R2014G*", "R2105G*", "R211*G*"],
            "рядки страховиків: страхової діяльності й перестрахування програма не веде",
        )
        .leaves_empty(
            code,
            &["R2275G3"],
            "звітність на вплив інфляції (НП(С)БО 22) програма не коригує, тож прибутку чи збитку від нього немає",
        )
        .leaves_empty(
            code,
            &["R2305G3"],
            "припиненої діяльності (НП(С)БО 27) програма окремо не веде: її результат — у рядках звичайної діяльності",
        )
        .leaves_empty(
            code,
            &["R2610G*", "R2615G*", "R2650G*"],
            "прибуток і дивіденди на акцію — гривні з копійками, а схема ДПС приймає в цих полях лише цілі числа: показники є у звіті й на друкованій формі",
        )
}

/// Form № 5.
fn notes_left_empty(package: FormPackage, code: &str) -> FormPackage {
    let package = package
        .leaves_empty(
            code,
            &["HSPODU", "HSPODU_S"],
            "органу державного управління (код за СПОДУ) у картці організації немає: його мають державні підприємства",
        )
        .leaves_empty(
            code,
            &["R0060G*", "R0770G*"],
            "вписуваний рядок зайвий: усі рахунки розділу мають свої рядки на бланку або стоять у рядку 760",
        );

    let package = assets_left_empty(package, code);
    let package = income_and_provisions_left_empty(package, code);
    sections_left_empty(package, code)
}

/// Sections I–III: what the card of an asset has no mark for.
fn assets_left_empty(package: FormPackage, code: &str) -> FormPackage {
    package
        .leaves_empty(
            code,
            &["R0081G3", "R0085G3", "R0261G3", "R0268G3"],
            "обмеження права власності на актив у його картці не позначають",
        )
        .leaves_empty(
            code,
            &["R0082G3", "R0262G3", "R0923G3"],
            "застави активів і запасів програма не веде",
        )
        .leaves_empty(
            code,
            &["R0084G3", "R0266G3"],
            "джерела придбання активу (цільове фінансування) програма не веде: ні в картці, ні в надходженні його немає",
        )
        .leaves_empty(
            code,
            &["R02641G3"],
            "оренди цілісних майнових комплексів програма не веде",
        )
        .leaves_empty(
            code,
            &["R0269G3", "R0341G3"],
            "інвестиційну нерухомість окремо не ведуть: карток на рахунку 100, способу її оцінки й позначки в капітальних інвестиціях немає",
        )
        .leaves_empty(
            code,
            &["R0342G3", "R0633G3"],
            "капіталізації відсотків (НП(С)БО 31) немає: відсотки й комісії — витрати періоду, за який їх нараховано",
        )
}

/// Sections V–IX: what the documents and the cards have no mark for.
fn income_and_provisions_left_empty(package: FormPackage, code: &str) -> FormPackage {
    package
        .leaves_empty(
            code,
            &["R0480G*"],
            "позначки об'єктів житлово-комунального й соціально-культурного призначення в обліку немає: їхнє утримання — в інших операційних витратах (рядок 490)",
        )
        .leaves_empty(
            code,
            &["R0550G3"],
            "фінансової оренди в орендодавця програма не веде (в орендаря — графа 4)",
        )
        .leaves_empty(
            code,
            &["R0580G*"],
            "об'єднання підприємств (НП(С)БО 19) програма не веде",
        )
        .leaves_empty(
            code,
            &["R0631G3", "R0632G3"],
            "позначки товарообмінного (бартерного) договору в обліку немає",
        )
        .leaves_empty(
            code,
            &["R0691G3"],
            "позначки коштів, використання яких обмежено, в обліку немає",
        )
        .leaves_empty(
            code,
            &["R0740G*", "R0750G*"],
            "окремого субрахунку для реструктуризації й обтяжливих контрактів план рахунків не має: такі забезпечення — на 474, у рядку 760",
        )
        .leaves_empty(
            code,
            &[
                "R0710G5", "R0720G5", "R0730G5", "R0760G5", "R0775G5", "R0780G5",
            ],
            "перше й додаткові нарахування забезпечення в обліку не різняться: усі разом — у графі 4",
        )
        .leaves_empty(
            code,
            &[
                "R0710G8", "R0720G8", "R0730G8", "R0760G8", "R0775G8", "R0780G8",
            ],
            "очікуваного відшкодування витрат іншою стороною (НП(С)БО 11) програма не веде",
        )
        .leaves_empty(
            code,
            &["R0926G3"],
            "запасів у групі вибуття (НП(С)БО 27) програма не веде: для продажу переводять лише необоротні активи",
        )
        .leaves_empty(
            code,
            &["R0952G3"],
            "позначки пов'язаної сторони в картці контрагента немає",
        )
}

/// The sections of the notes on operations the program does not keep.
fn sections_left_empty(package: FormPackage, code: &str) -> FormPackage {
    package
        .leaves_empty(
            code,
            &["R11*G*"],
            "будівельних контрактів за НП(С)БО 18 (ступінь завершеності, валова заборгованість) програма не веде",
        )
        .leaves_empty(
            code,
            &["R14*G*", "R15*G*"],
            "обліку біологічних активів і сільськогосподарської продукції за НП(С)БО 30 (групи, справедлива вартість, результат первісного визнання) програма не веде",
        )
}
