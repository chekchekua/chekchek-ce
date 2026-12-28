//! The cells of the statement forms that the form asks for and the program does not fill yet, named
//! as on the form, each group with a note on what is missing ([`FormPackage::open_cells`]). A cell
//! the program starts to fill moves to the edition of its form ([`super::cells`]).

use module_sdk_ledger::xml::blank::grid;
use module_sdk_ledger::xml::{FieldSpec, FormPackage};

use crate::model::edition::Edition;

/// A line of a form: its code and its name.
type Named<'a> = (&'a str, &'a str);

/// Forms № 1, № 2 and № 3-н.
pub(super) fn of_lines(package: FormPackage, code: &str) -> FormPackage {
    const OPEN: &[(&str, &str, Named<'static>, &[&str])] = &[
        (
            "J0900108",
            "залишку рахунку 483 «Благодійна допомога» програма окремо не показує",
            ("1526", "Благодійна допомога"),
            &["4"],
        ),
        (
            "J0901602",
            "рядка 3522 програма не заповнює",
            (
                "3522",
                "Зміна вартості активів, які оцінюються за справедливою вартістю, та дохід (витрати) від первісного визнання",
            ),
            &["3", "4"],
        ),
    ];
    OPEN.iter().filter(|(form, _, _, _)| *form == code).fold(
        package,
        |package, (_, note, line, graphs)| {
            let cells = grid(code, [*line], graphs, |line, graph| {
                format!("R{line}G{graph}")
            });
            package.open_cells(code, note, cells)
        },
    )
}

/// Form № 5.
pub(super) fn of_notes(package: FormPackage, code: &str, ed: &Edition) -> FormPackage {
    let package = intangible(package, code, ed);
    let package = leased(package, code, ed);
    let package = assets_for_reference(package, code);
    let package = investments(package, code);
    let package = use_of_depreciation(package, code);
    package
        .open_lines(
            code,
            "вартості запасів, відображених за чистою вартістю реалізації, програма не показує",
            &[(
                "R0921G3",
                "921",
                "З рядка 920 графа 3 «Балансова вартість запасів»: відображених за чистою вартістю реалізації",
            )],
        )
}

/// The cells of the row `line` in the graphs that the first table of the edition names.
fn row_of_table(ed: &Edition, line: &str, name: &str) -> Vec<FieldSpec> {
    ed.tables
        .iter()
        .take(1)
        .flat_map(|t| &t.columns)
        .map(|column| {
            FieldSpec::new(
                &format!("R{line:0>4}G{}", column.key),
                line,
                &format!("{name}: {}", column.label),
            )
            .graph(&column.key)
        })
        .collect()
}

/// Section I: the goodwill and the intangible assets made by the enterprise.
fn intangible(package: FormPackage, code: &str, ed: &Edition) -> FormPackage {
    package
        .open_cells(
            code,
            "гудвілу (рахунок 19) у примітках програма не показує",
            row_of_table(ed, "090", "Гудвіл"),
        )
        .open_lines(
            code,
            "вартості створених підприємством нематеріальних активів програма не показує",
            &[(
                "R0083G3",
                "083",
                "З рядка 080 графа 14: вартість створених підприємством нематеріальних активів",
            )],
        )
}

/// Section II, graphs 16–19: the leased assets by their groups.
fn leased(package: FormPackage, code: &str, ed: &Edition) -> FormPackage {
    const GRAPHS: &[Named<'static>] = &[
        (
            "16",
            "одержані за фінансовою орендою, первісна (переоцінена) вартість",
        ),
        ("17", "одержані за фінансовою орендою, знос"),
        (
            "18",
            "передані в оперативну оренду, первісна (переоцінена) вартість",
        ),
        ("19", "передані в оперативну оренду, знос"),
    ];
    // Section II is the second table of the edition.
    let cells = ed
        .tables
        .iter()
        .skip(1)
        .take(1)
        .flat_map(|t| &t.rows)
        .filter(|row| row.has_value() && row.code.len() == 3 && row.code.as_str() <= "260")
        .flat_map(|row| {
            GRAPHS.iter().map(|(graph, name)| {
                FieldSpec::new(
                    &format!("R{:0>4}G{graph}", row.code),
                    &row.code,
                    &format!("{}: {name}", row.label),
                )
                .graph(graph)
            })
        });
    package.open_cells(
        code,
        "граф 16–19 (одержані за фінансовою орендою, передані в оперативну оренду) програма не заповнює",
        cells,
    )
}

/// Section II: the lines «З рядка 260».
fn assets_for_reference(package: FormPackage, code: &str) -> FormPackage {
    package
        .open_lines(
            code,
            "законсервованих і повністю амортизованих основних засобів та втрат від надзвичайних подій програма у примітках не показує",
            &[
                (
                    "R0263G3",
                    "263",
                    "З рядка 260 графа 14: залишкова вартість основних засобів, що тимчасово не використовуються (консервація, реконструкція тощо)",
                ),
                (
                    "R0264G3",
                    "264",
                    "З рядка 260 графа 14: первісна (переоцінена) вартість повністю амортизованих основних засобів",
                ),
                (
                    "R0265G3",
                    "265",
                    "Первісна (переоцінена) вартість повністю амортизованих основних засобів (рядок 265 має на бланку ДПС ту саму назву, що й рядок 264)",
                ),
                (
                    "R02651G3",
                    "265.1",
                    "Залишкова вартість основних засобів, утрачених унаслідок надзвичайних подій",
                ),
            ],
        )
        .open_lines(
            code,
            "вартості орендованих основних засобів (рахунок 01) програма у примітках не показує",
            &[(
                "R0267G3",
                "267",
                "Вартість основних засобів, що взяті в операційну оренду",
            )],
        )
}

/// Section IV «Фінансові інвестиції».
fn investments(package: FormPackage, code: &str) -> FormPackage {
    const NOTE: &str = "розділу IV «Фінансові інвестиції» програма не заповнює";
    const ROWS: &[Named<'static>] = &[
        (
            "350",
            "Фінансові інвестиції за методом участі в капіталі в асоційовані підприємства",
        ),
        (
            "360",
            "Фінансові інвестиції за методом участі в капіталі в дочірні підприємства",
        ),
        (
            "370",
            "Фінансові інвестиції за методом участі в капіталі в спільну діяльність",
        ),
        (
            "380",
            "Інші фінансові інвестиції в частки і паї у статутному капіталі інших підприємств",
        ),
        ("390", "Інші фінансові інвестиції в акції"),
        ("400", "Інші фінансові інвестиції в облігації"),
        ("410", "Інші фінансові інвестиції: інші"),
        ("420", "Разом (розд. А + розд. Б)"),
    ];
    const GRAPHS: &[Named<'static>] = &[
        ("3", "за рік"),
        ("4", "на кінець року, довгострокові"),
        ("5", "на кінець року, поточні"),
    ];

    let rows = ROWS.iter().flat_map(|(line, name)| {
        GRAPHS.iter().map(move |(graph, of)| {
            FieldSpec::new(&format!("R0{line}G{graph}"), line, &format!("{name}: {of}"))
                .graph(graph)
        })
    });

    package.open_cells(code, NOTE, rows).open_lines(
        code,
        NOTE,
        &[
            (
                "R0421G3",
                "421",
                "Інші довгострокові фінансові інвестиції (рядок 045 графа 4 Балансу) відображені за собівартістю",
            ),
            (
                "R0422G3",
                "422",
                "Інші довгострокові фінансові інвестиції (рядок 045 графа 4 Балансу) відображені за справедливою вартістю",
            ),
            (
                "R0423G3",
                "423",
                "Інші довгострокові фінансові інвестиції (рядок 045 графа 4 Балансу) відображені за амортизованою вартістю",
            ),
            (
                "R0424G3",
                "424",
                "Поточні фінансові інвестиції (рядок 220 графа 4 Балансу) відображені за собівартістю",
            ),
            (
                "R0425G3",
                "425",
                "Поточні фінансові інвестиції (рядок 220 графа 4 Балансу) відображені за справедливою вартістю",
            ),
            (
                "R0426G3",
                "426",
                "Поточні фінансові інвестиції (рядок 220 графа 4 Балансу) відображені за амортизованою собівартістю",
            ),
        ],
    )
}

/// Section XIII: the use of the depreciation charged in the year.
fn use_of_depreciation(package: FormPackage, code: &str) -> FormPackage {
    package.open_lines(
        code,
        "використання амортизаційних відрахувань (рядки 1310–1317) програма не веде",
        &[
            ("R1310G3", "1310", "Використано за рік - усього"),
            (
                "R1311G3",
                "1311",
                "Використано за рік, в тому числі на: будівництво об'єктів",
            ),
            (
                "R1312G3",
                "1312",
                "Використано за рік, в тому числі на: придбання (виготовлення) та поліпшення основних засобів",
            ),
            (
                "R1313G3",
                "1313",
                "Використано за рік, в тому числі на: з них машини та обладнання",
            ),
            (
                "R1314G3",
                "1314",
                "Використано за рік, в тому числі на: придбання (створення) нематеріальних активів",
            ),
            (
                "R1315G3",
                "1315",
                "Використано за рік, в тому числі на: погашення отриманих на капітальні інвестиції позик",
            ),
            (
                "R1316G1S",
                "1316",
                "Використано за рік: назва вписуваного рядка 1316",
            ),
            (
                "R1316G3",
                "1316",
                "Використано за рік: вписуваний рядок 1316",
            ),
            (
                "R1317G1S",
                "1317",
                "Використано за рік: назва вписуваного рядка 1317",
            ),
            (
                "R1317G3",
                "1317",
                "Використано за рік: вписуваний рядок 1317",
            ),
        ],
    )
}
