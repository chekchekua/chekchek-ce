//! The cells of the payroll tax report (J0500111, J0500110, F0500111) and its annexes Д1, 4ДФ, Д5:
//! the lines the program fills, named as the official form names them, and the cells it leaves
//! empty, each group with its reason. The names are those of the forms in the archives
//! `j0500111.arj` and `j0500110.arj` of ДПС, whose schemas are the ones in `regforms/xsd`. There is
//! no such archive for F0500111, so its lines are named by the Порядок № 4 у ред. наказу № 243,
//! розд. III, підрозд. 1 (zakon.rada.gov.ua z0111-15, ред. від 17.07.2026), which lists them all.
//!
//! A cell the program should fill but does not (the fact is in the books, the form asks for it) has
//! no reason here: it is named in [`super::open`].

use module_sdk_ledger::xml::blank::grid;
use module_sdk_ledger::xml::{FieldSpec, FormPackage};

use super::f0500111::{D1 as FIZ_D1, D5_FORM as FIZ_D5, DF as FIZ_DF, FORM as F0500111};
use super::j0500111::D1_COLUMNS;
use super::open;

/// A line of a form: its number and its name there.
pub(super) type Line = (&'static str, &'static str);

/// J0500111 with every cell the program knows about.
pub(super) fn j0500111(package: FormPackage) -> FormPackage {
    const MAIN: &str = "J0500111";
    let package = package
        .fields_from(MAIN, head_lines(HEAD_243))
        .fields_from(MAIN, annex_lines(ANNEXES, "кількість аркушів"))
        .fields_from(MAIN, section_one(SECTION_ONE_243));
    let package = report_left_empty(package, MAIN)
        .leaves_empty(MAIN, &["R0912G3"], GUARANTEES)
        .leaves_empty(
            MAIN,
            &["R01016*", "R01026*", "R01036*", "R01043*", "R01063*"],
            MOBILISED,
        )
        .leaves_empty(
            MAIN,
            &[
                "R01042G3",
                "R01062G3",
                "R02042G3",
                "R02062G3",
                "R020112G3",
                "R020132G3",
            ],
            WITHHELD,
        )
        .leaves_empty(MAIN, &["R03*"], FOSTER);

    let package = d1(package, "J0510111");
    let package = df_head(package, "J0510411")
        .leaves_empty("J0510411", &["R0203G*", "R0204G*"], LOTTERY)
        .leaves_empty("J0510411", &["R0205G*", "R0206G*"], PRISONERS)
        .leaves_empty("J0510411", &["R0207G*", "R0208G*"], OLD_LEVY)
        .leaves_empty("J0510411", &["T3RXXXXG*"], GRANTS);
    in_form_order(open::j0500111(legal_entity_d5(package, "J0510511")), MAIN)
}

/// J0500110 with every cell the program knows about.
pub(super) fn j0500110(package: FormPackage) -> FormPackage {
    const MAIN: &str = "J0500110";
    let package = package
        .fields_from(MAIN, head_lines(HEAD_39))
        .fields_from(MAIN, annex_lines(ANNEXES, "кількість аркушів"))
        .fields_from(MAIN, section_one(SECTION_ONE_39));
    let package = report_left_empty(package, MAIN)
        .leaves_empty(MAIN, &["R08G3", "R01042G3", "R01062G3"], RISK_CLASS)
        .leaves_empty(MAIN, &["R1012G3"], GUARANTEES)
        .leaves_empty(
            MAIN,
            &["R01016*", "R01026*", "R01037*", "R01044*", "R01064*"],
            MOBILISED,
        )
        .leaves_empty(
            MAIN,
            &[
                "R01043G3",
                "R01063G3",
                "R02062G3",
                "R02082G3",
                "R020102G3",
                "R020122G3",
            ],
            WITHHELD,
        )
        .leaves_empty(MAIN, &["R105G3", "R01036G3", "R03*"], FOSTER);

    let package = d1(package, "J0510110");
    let package = df_head(package, "J0510410")
        .field_of("J0510410", cell("R02G01I", ("Усього", "Кількість рядків")))
        .field_of(
            "J0510410",
            cell("R02G02I", ("Усього", "Кількість фізичних осіб")),
        )
        .leaves_empty("J0510410", &["R02G03I"], PAPER_PAGES)
        .leaves_empty("J0510410", &["R0203G*", "R0204G*"], LOTTERY)
        .leaves_empty("J0510410", &["R0205G*", "R0206G*"], OLD_LEVY)
        .leaves_empty("J0510410", &["T3RXXXXG*"], GRANTS);
    in_form_order(open::j0500110(legal_entity_d5(package, "J0510510")), MAIN)
}

/// F0500111 with every cell the program knows about, by the months of the quarter (графи 3–5).
pub(super) fn f0500111(package: FormPackage) -> FormPackage {
    const MONTHS: &[&str] = &["3", "4", "5"];
    let package = package
        .field(cell("HNUM", NUMBER))
        .field(cell("R081G3", ("081", "Роботодавець")))
        .fields_from(F0500111, annex_lines(FIZ_ANNEXES, "кількість додатків"))
        .fields_from(
            F0500111,
            grid(F0500111, FIZ_HEADCOUNT.iter().copied(), MONTHS, head_tag),
        )
        .fields_from(
            F0500111,
            grid(
                F0500111,
                FIZ_ACCRUALS.iter().copied(),
                MONTHS,
                section_one_tag,
            ),
        );
    let package = package
        .leaves_empty(F0500111, &["HFAX"], NO_FAX)
        .leaves_empty(F0500111, &["R064G*"], SPECIAL_SERVICE)
        .leaves_empty(F0500111, &["R0912G*"], GUARANTEES)
        .leaves_empty(
            F0500111,
            &["R01016G*", "R01024G*", "R01034G*", "R01043G*", "R01063G*"],
            MOBILISED,
        )
        .leaves_empty(F0500111, &["R01042G*", "R01062G*"], WITHHELD)
        .leaves_empty(F0500111, &["T1RXXXXG2S"], SUPPLEMENT)
        .leaves_empty(F0500111, &["R01051G*"], PENALTY_CORRECTION);

    let package = package
        .field_of(FIZ_D1, cell("HNM", MONTH_OF_QUARTER))
        .field_of(FIZ_D1, cell("HNUM1", ANNEX_NUMBER))
        .field_of(FIZ_DF, cell("HNM", MONTH_OF_QUARTER))
        .field_of(FIZ_D5, cell("HNUM1", ANNEX_NUMBER));
    let package = d1(package, FIZ_D1);
    in_form_order(open::f0500111(df_head(package, FIZ_DF)), F0500111)
}

/// The lines of the main form `main` in the order of the official form: the heading, розділ I
/// (рядок 3.2.1 after 3.2), then the tables. The descriptions come from the package and from the
/// lists here, and «Показники» show them in their order.
fn in_form_order(mut package: FormPackage, main: &str) -> FormPackage {
    if let Some(lines) = package.fields.get_mut(main) {
        lines.sort_by_cached_key(|f| form_position(&f.tag));
    }
    package
}

/// The place of a tag on the main form: its part and the digits of its line, whose text order is
/// that of the lines (1, 1.1, 2, 3.2, 3.2.1, 3.3). The graphs of a line keep their order.
fn form_position(tag: &str) -> (u8, String) {
    let line: String = tag.chars().take_while(|c| *c != 'G').collect();
    if tag.starts_with('T') {
        return (2, String::new());
    }
    (u8::from(tag.starts_with("R010")), line)
}

/// The common part of the two main forms of a legal entity that the program leaves empty.
fn report_left_empty(package: FormPackage, main: &str) -> FormPackage {
    package
        .leaves_empty(main, &["HFAX"], NO_FAX)
        .leaves_empty(main, &["HNAME1", "HFIL"], NO_DIVISIONS)
        .leaves_empty(main, &["HTIN1"], SUCCESSOR)
        .leaves_empty(main, &["R062G*"], CARERS)
        .leaves_empty(main, &["R063G*"], CONSCRIPTS)
        .leaves_empty(main, &["R066G*"], SPECIAL_SERVICE)
        .leaves_empty(main, &["HJAR", "T1RXXXXG2S"], SUPPLEMENT)
        .leaves_empty(main, &["R01051G3"], PENALTY_CORRECTION)
}

/// Annex Д1 (ФІЗ-Д1) beside its table: the row «Усього», and the withheld ЄСВ.
fn d1(package: FormPackage, code: &str) -> FormPackage {
    const TOTALS: &[&str] = &["16", "17", "18", "20"];
    let names = D1_COLUMNS
        .iter()
        .map(|(_, graph, name)| (graph.trim_start_matches("гр. "), *name))
        .filter(|(graph, _)| TOTALS.contains(graph))
        .collect::<Vec<_>>();

    let package = package
        .graphs(code, &names)
        .fields_from(
            code,
            grid(
                code,
                [("Усього", "Усього")],
                TOTALS,
                |_, graph| format!("R01G{graph}"),
            ),
        )
        .leaves_empty(code, &["T1RXXXXG19", "R01G19"], WITHHELD);
    if code == FIZ_D1 {
        return package;
    }
    package
        .leaves_empty(code, &["HTIN1"], SUCCESSOR)
        .leaves_empty(code, &["HFIL"], NO_DIVISIONS)
}

/// The lines 02, 04 and 05 of annex 4ДФ (ФІЗ-4ДФ), above its table.
fn df_head(package: FormPackage, code: &str) -> FormPackage {
    package
        .field_of(code, cell("HNUM", NUMBER))
        .field_of(
            code,
            cell(
                "R00G01I",
                (
                    "04",
                    "Працювало за трудовими договорами (контрактами) (ознака 101)",
                ),
            ),
        )
        .field_of(
            code,
            cell(
                "R00G02I",
                (
                    "05",
                    "Працювало за цивільно-правовими договорами (ознака 102)",
                ),
            ),
        )
}

/// The cells of annex Д5 of a legal entity that the program leaves empty.
fn legal_entity_d5(package: FormPackage, code: &str) -> FormPackage {
    package
        .leaves_empty(code, &["HTIN1"], SUCCESSOR)
        .leaves_empty(code, &["HFIL"], NO_DIVISIONS)
        .leaves_empty(
            code,
            &["T1RXXXXG19S"],
            "військове звання — для військовослужбовців (категорії 7 і 8 у графі 07): подій військової служби за цими категоріями програма не веде",
        )
}

/// The description of one cell of a line.
pub(super) fn cell(tag: &str, (line, name): Line) -> FieldSpec {
    FieldSpec::new(tag, line, name)
}

/// The lines of the heading with one cell each.
fn head_lines(lines: &[Line]) -> impl Iterator<Item = FieldSpec> {
    let number = cell("HNUM", NUMBER);
    let lines = lines.iter().map(|&row| cell(&head_tag(row.0, "3"), row));
    std::iter::once(number).chain(lines)
}

/// Рядок 06 of a present annex: the mark (графа 3) and the number the form asks for (графа 4).
fn annex_lines(annexes: &[Line], count: &str) -> Vec<FieldSpec> {
    annexes
        .iter()
        .flat_map(|(line, name)| {
            [("3", "наявність"), ("4", count)].map(|(graph, what)| {
                FieldSpec::new(&head_tag(line, graph), line, &format!("{name}: {what}"))
            })
        })
        .collect()
}

/// The lines of розділ I of a legal entity's form: one sum in a line.
fn section_one(lines: &[Line]) -> impl Iterator<Item = FieldSpec> {
    lines
        .iter()
        .map(|&row| cell(&section_one_tag(row.0, "3"), row))
}

/// The tag of a line of the heading: рядок 091.1 is `R0911G3`.
pub(super) fn head_tag(line: &str, graph: &str) -> String {
    format!("R{}G{graph}", line.replace('.', ""))
}

/// The tag of a line of розділ I: рядок 3.2.1 is `R010321G3`.
pub(super) fn section_one_tag(line: &str, graph: &str) -> String {
    format!("R010{}G{graph}", line.replace('.', ""))
}

const NUMBER: Line = ("02", "Звітний (податковий) період: номер Розрахунку");
const MONTH_OF_QUARTER: Line = ("02", "Номер місяця у звітному кварталі");
const ANNEX_NUMBER: Line = ("02", "Номер додатка в Розрахунку ФОП / НПД");

/// The annexes the program builds: Д1, 4ДФ, Д5.
const ANNEXES: &[Line] = &[
    (
        "061",
        "Відомості про нарахування заробітної плати (доходу, грошового забезпечення) застрахованим особам",
    ),
    (
        "064",
        "Відомості про суми нарахованого доходу, утриманого та сплаченого податку на доходи фізичних осіб та військового збору",
    ),
    (
        "065",
        "Відомості про трудові відносини осіб та період проходження військової служби",
    ),
];

/// The annexes the program builds for an entrepreneur (the names of their schemas).
const FIZ_ANNEXES: &[Line] = &[
    (
        "061",
        "Додаток ФІЗ-Д1 «Відомості про нарахування заробітної плати (доходу) застрахованим особам»",
    ),
    (
        "062",
        "Додаток ФІЗ-4ДФ «Відомості про суми нарахованого доходу, утриманого та сплаченого податку на доходи фізичних осіб та військового збору»",
    ),
    (
        "063",
        "Додаток ФІЗ-Д5 «Відомості про трудові відносини осіб»",
    ),
];

/// Рядки 08, 09 and 11 of J0500111: the kind of the payer and the headcount.
const HEAD_243: &[Line] = &[
    ("081", "Роботодавець"),
    ("082", "Бюджетна установа"),
    ("083", ALL_UKRAINIAN_NGO),
    ("084", DISABLED_NGO),
    ("085", "Резидент Дія Сіті"),
    (
        "091",
        "Середньооблікова кількість штатних працівників за звітний період",
    ),
    (
        "091.1",
        "Кількість працівників, яким відповідно до чинного законодавства встановлено інвалідність",
    ),
    (
        "092",
        "Кількість працівників у звітному періоді, яким нараховано заробітну плату (крім осіб, яким у звітному періоді нараховано грошове забезпечення)",
    ),
    ("111", NEW_WORKPLACES),
];

/// Рядки 09 and 10 of J0500110 (101 and 103 are described with the package).
const HEAD_39: &[Line] = &[
    ("091", "Роботодавець"),
    ("092", "Бюджетна установа"),
    ("093", ALL_UKRAINIAN_NGO),
    ("094", DISABLED_NGO),
    ("095", "Резидент Дія Сіті"),
    (
        "101.1",
        "Працівників, яким відповідно до чинного законодавства встановлено інвалідність, осіб",
    ),
    ("102", "Облікова кількість штатних працівників"),
    ("106", "Жінок"),
    ("107", "Чоловіків"),
    ("108", NEW_WORKPLACES),
];

const PENALTY: &str = "Сума пені, яка нарахована платником єдиного внеску самостійно відповідно до частини другої статті 25 Закону України «Про збір та облік єдиного внеску на загальнообов'язкове державне соціальне страхування» що підлягає сплаті за звітний місяць";
const NEW_WORKPLACES: &str = "Кількість створених нових робочих місць у звітному періоді";

const ALL_UKRAINIAN_NGO: &str = "Підприємство, організація всеукраїнської громадської організації осіб з інвалідністю, зокрема Українського товариства глухих та Українського товариства сліпих (УТОГ та УТОС)";
const DISABLED_NGO: &str = "Підприємство, організація громадської організації осіб з інвалідністю";

/// Рядки 09 and 10 of F0500111 by the months of the quarter.
const FIZ_HEADCOUNT: &[Line] = &[
    (
        "091",
        "Середньооблікова кількість штатних працівників за звітний період",
    ),
    (
        "091.1",
        "Кількість працівників, яким відповідно до чинного закону встановлено інвалідність, осіб",
    ),
    (
        "092",
        "Кількість працівників у звітному періоді, яким нараховано заробітну плату",
    ),
    ("101", NEW_WORKPLACES),
];

/// Розділ I of J0500111 (1, 2, 3, 3.2.1 and 7 are described with the package).
const SECTION_ONE_243: &[Line] = &[
    ("1.1", "Сума нарахованої заробітної плати"),
    (
        "1.2",
        "Сума винагороди за договорами цивільно-правового характеру, гіг-контрактом",
    ),
    (
        "1.3",
        "Сума оплати перших 5 днів тимчасової непрацездатності, що здійснюється за рахунок коштів платника податків",
    ),
    (
        "1.4",
        "Сума допомоги по тимчасовій непрацездатності, яка виплачується за рахунок коштів Пенсійного фонду України",
    ),
    ("1.5", "Сума допомоги у зв'язку з вагітністю та пологами"),
    ("2.1", "Сума доходу, на яку нараховується 22 %"),
    (
        "2.2",
        "Сума доходу, на яку нараховується 8,41 % (за працюючих осіб з інвалідністю)",
    ),
    ("2.3", INCOME_SOCIETY),
    ("2.4", INCOME_NGO),
    ("2.5", "Додаткова база нарахування єдиного внеску (22 %)"),
    ("3.1", "Рядок 2.1 × 22 %"),
    ("3.2", "Рядок 2.2 × 8,41 %"),
    ("3.3", "Рядок 2.3 × 5,3 %"),
    ("3.3.1", "Рядок 2.3 × 22 % (інформаційно)"),
    ("3.4", "Рядок 2.4 × 5,5 %"),
    ("3.4.1", "Рядок 2.4 × 22 % (інформаційно)"),
    (
        "3.5",
        "На суми різниці між розміром мінімальної заробітної плати та фактично нарахованої заробітної плати роботодавцями (22 %)",
    ),
    (
        "4",
        "Донараховано та/або додатково утримано єдиного внеску у зв'язку з виправленням помилок, допущених в попередніх звітних періодах (рядок 4.1 + рядок 4.2)",
    ),
    ("4.1", ACCRUED_MORE),
    ("4.1.1", ACCRUED_MORE_DISABLED),
    ("4.1.2", ACCRUED_MORE_SOCIETY),
    ("4.1.3", ACCRUED_MORE_NGO),
    ("5", PENALTY),
    (
        "6",
        "Зменшено суму єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах (рядок 6.1 + рядок 6.2)",
    ),
    ("6.1", REDUCED),
    ("6.1.1", REDUCED_DISABLED),
    ("6.1.2", REDUCED_SOCIETY),
    ("6.1.3", REDUCED_NGO),
];

const ACCRUED_MORE: &str = "Донараховано єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах";
const ACCRUED_MORE_DISABLED: &str = "Донараховано єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах, з них: 8,41 %";
const ACCRUED_MORE_SOCIETY: &str = "Донараховано єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах, з них: 5,3 %";
const ACCRUED_MORE_NGO: &str = "Донараховано єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах, з них: 5,5 %";
const REDUCED_SOCIETY: &str = "Зменшено суму нарахованого єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах, з них: 5,3 %";
const REDUCED_NGO: &str = "Зменшено суму нарахованого єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах, з них: 5,5 %";
const INCOME_SOCIETY: &str =
    "Сума доходу, на яку нараховується 5,3 % (для УТОГ та УТОС, за наявності підстав)";
const INCOME_NGO: &str = "Сума доходу, на яку нараховується 5,5 % (за працюючих осіб з інвалідністю в підприємствах та організаціях громадських організацій осіб з інвалідністю, за наявності підстав)";
const REDUCED: &str = "Зменшено суму нарахованого єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах";
const REDUCED_DISABLED: &str = "Зменшено суму нарахованого єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах, з них: 8,41 %";

/// Розділ I of J0500110 (1, 2, 3 and 7 are described with the package).
const SECTION_ONE_39: &[Line] = &[
    ("1.1", "Сума нарахованої заробітної плати"),
    (
        "1.2",
        "Сума винагороди за договорами цивільно-правового характеру",
    ),
    (
        "1.3",
        "Сума оплати перших п'яти днів тимчасової непрацездатності, що здійснюється за рахунок коштів платника податків",
    ),
    (
        "1.4",
        "Сума допомоги по тимчасовій непрацездатності, яка виплачується за рахунок коштів Пенсійного фонду України",
    ),
    ("1.5", "Сума допомоги у зв'язку з вагітністю та пологами"),
    ("2.1", "Роботодавцями (22 %)"),
    (
        "2.2",
        "Підприємствами, установами і організаціями, фізичними особами - підприємцями, у тому числі тими, які обрали спрощену систему оподаткування, працюючим особам з інвалідністю (8,41 %)",
    ),
    (
        "2.3",
        "Підприємствами та організаціями всеукраїнських громадських організацій осіб з інвалідністю, зокрема товариств УТОГ та УТОС (5,3 %)",
    ),
    (
        "2.4",
        "Підприємствами та організаціями громадських організацій осіб з інвалідністю, працюючим особам з інвалідністю (5,5 %)",
    ),
    ("2.5", "Додаткова база нарахування єдиного внеску (22 %)"),
    (
        "3.3",
        "На суми заробітної плати, нарахованої підприємствами та організаціями всеукраїнських громадських організацій осіб з інвалідністю, зокрема товариствами УТОГ та УТОС (5,3 %)",
    ),
    (
        "3.4",
        "На суми заробітної плати, нарахованої підприємствами та організаціями громадських організацій осіб з інвалідністю, працюючим особам з інвалідністю (5,5 %)",
    ),
    (
        "3.1",
        "На суми нарахованої роботодавцями заробітної плати, винагороди за виконані роботи (надані послуги) за цивільно-правовими договорами, оплати допомоги по тимчасовій непрацездатності та допомоги у зв'язку з вагітністю та пологами (22 %)",
    ),
    (
        "3.2",
        "На суми заробітної плати, нарахованої підприємствами, установами і організаціями, у тому числі фізичними особами - підприємцями, у тому числі тими, які обрали спрощену систему оподаткування працюючим особам з інвалідністю (8,41 %)",
    ),
    (
        "3.5",
        "На суми різниці між розміром мінімальної заробітної плати та фактично нарахованої заробітної плати роботодавцями (22 %)",
    ),
    (
        "4",
        "Донараховано та/або доутримано єдиного внеску у зв'язку з виправленням помилок, допущених в попередніх звітних періодах (рядок 4.1 + рядок 4.2 + рядок 4.3)",
    ),
    ("4.1", ACCRUED_MORE),
    ("4.1.1", ACCRUED_MORE_DISABLED),
    ("4.1.2", ACCRUED_MORE_SOCIETY),
    ("4.1.3", ACCRUED_MORE_NGO),
    ("5", PENALTY),
    (
        "6",
        "Сума на яку зменшено суму нарахувань та/або утримань з єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах (рядок 6.1 + рядок 6.2 + рядок 6.3)",
    ),
    (
        "6.1",
        "Зменшено суму нарахувань з єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах",
    ),
    (
        "6.1.1",
        "Зменшено суму нарахувань з єдиного внеску у зв'язку з виправленням помилки, допущеної в попередніх звітних періодах, з них: 8,41 %",
    ),
    ("6.1.2", REDUCED_SOCIETY),
    ("6.1.3", REDUCED_NGO),
];

/// The accruals section of F0500111 (1, 3 and 7 are described with the package).
const FIZ_ACCRUALS: &[Line] = &[
    (
        "1.1",
        "Заробітна плата за видами виплат, які включають основну та додаткову заробітну плату, інші заохочувальні та компенсаційні виплати",
    ),
    (
        "1.2",
        "Сума винагороди за договорами цивільно-правового характеру",
    ),
    (
        "1.3",
        "Сума оплати перших 5 днів тимчасової непрацездатності, що здійснюється за рахунок коштів платника єдиного внеску",
    ),
    (
        "1.4",
        "Сума допомоги по тимчасовій непрацездатності, яка виплачується за рахунок коштів Пенсійного фонду України",
    ),
    ("1.5", "Сума допомоги у зв'язку з вагітністю та пологами"),
    ("2", "Сума рядків 2.1–2.3"),
    (
        "2.1",
        "Сума доходу, на яку відповідно до закону нараховується єдиний внесок у розмірі 22 %",
    ),
    (
        "2.2",
        "Сума доходу, на яку відповідно до закону нараховується єдиний внесок у розмірі 8,41 % (за працюючих осіб з інвалідністю)",
    ),
    (
        "2.3",
        "Різниця між розміром мінімальної заробітної плати та фактично нарахованою заробітною платою",
    ),
    ("3.1", "Рядок 2.1 × 22 %"),
    ("3.2", "Рядок 2.2 × 8,41 %"),
    ("3.2.1", "Рядок 2.2 × 22 % (інформаційно)"),
    (
        "3.3",
        "Сума єдиного внеску, нарахованого на суми різниці між розміром мінімальної заробітної плати та фактично нарахованої заробітної плати роботодавцями",
    ),
    ("4", "Сума рядків 4.1, 4.2"),
    ("4.1", ACCRUED_MORE),
    ("4.1.1", ACCRUED_MORE_DISABLED),
    ("5", PENALTY),
    ("6", "Сума рядків 6.1, 6.2"),
    ("6.1", REDUCED),
    ("6.1.1", REDUCED_DISABLED),
];

/// The accountant reads these reasons beside an empty cell of «Показники» and in `api.schema`.
const NO_FAX: &str = "у картці організації один телефон (він у полі «Телефон») і немає факсу";
const NO_DIVISIONS: &str = "окремих розрахунків за відокремлені підрозділи й філії програма не складає: розрахунок один на юридичну особу";
const SUCCESSOR: &str = "поле правонаступника, що подає «Уточнюючий» за ліквідованого платника: програма складає розрахунок лише за саму організацію";
const SUPPLEMENT: &str = "доповнення за п. 46.4 ПКУ платник складає в довільній формі: тексту доповнення програма не веде";
const CARERS: &str = "додаток Д2 подають органи, що виплачують допомогу, компенсацію чи грошове забезпечення особам, які доглядають за дитиною або хворим (Порядок № 4, розд. II підрозд. 2 п. 2), а не роботодавець";
const CONSCRIPTS: &str = "додаток Д3 подають платники, що нараховують внесок за осіб на строковій військовій службі (Порядок № 4, розд. II підрозд. 2 п. 3), а не роботодавець";
const SPECIAL_SERVICE: &str = "робочих місць, робота на яких зараховується до спеціального стажу, програма не обліковує, а без них додаток про такий стаж не подають (Порядок № 4, розд. II підрозд. 2 п. 6)";
/// Закон № 5067-VI.
const GUARANTEES: &str = "чи має працівник додаткові гарантії в сприянні працевлаштуванню (ст. 14 Закону «Про зайнятість населення»), у кадровому обліку не позначають";
/// ч. 3 ст. 119 КЗпП у ред. Закону № 2352-IX: the norm `hr.military_service_keeps_average`.
const MOBILISED: &str = "заробітної плати мобілізованим працівникам за час служби програма не нараховує: з 19.07.2022 закон зберігає за ними лише місце роботи й посаду (ч. 3 ст. 119 КЗпП)";
const WITHHELD: &str = "єдиного внеску з доходу застрахованих осіб не утримують: з 01.01.2016 (Закон № 909-VIII) увесь внесок нараховує роботодавець";
const PENALTY_CORRECTION: &str = "номер розрахунку, у якому пеню обчислено неправильно, вказують лише під час виправлення поданої пені: такого виправлення програма не складає";
const PAPER_PAGES: &str = "кількість сторінок паперового додатка: у файлі сторінок немає";
const FOSTER: &str = "грошового забезпечення патронатних вихователів, батьків-вихователів і прийомних батьків та внеску за непрацюючого з подружжя працівника дипломатичної служби програма не веде";
const RISK_CLASS: &str = "клас професійного ризику зазначають лише за періоди до 01.01.2016 (Порядок № 4 у ред. наказу № 39, рядок 08), а цю форму програма складає за періоди з січня 2025 року";
const LOTTERY: &str = "виграшів (призів) у лотерею програма не веде";
const PRISONERS: &str = "винагороди за працю військовополоненим програма не веде";
const OLD_LEVY: &str = "рядки лише для коригування розрахунків за періоди до 01.01.2021 (примітка до форми): за ці періоди програма форми не складає";
const GRANTS: &str = "бюджетних грантів фізичним особам (ознаки доходу 201–203) програма не веде";
