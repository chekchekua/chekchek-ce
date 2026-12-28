//! The cells of S0400124 (№ 1-підприємництво): the sections 1–9, named by the lines and the columns
//! of the report ([`crate::queries::survey::form::names`]), and the cells the program leaves empty,
//! each group with its reason. The names and the places of the fields are checked against the
//! electronic template of Derzhstat.

use module_sdk_ledger::xml::blank::grid;
use module_sdk_ledger::xml::{FieldSpec, FormPackage, TableSpec};

use super::s0400124::{EDITION, table_tag, tag_of};
use crate::queries::survey::form::names::{self, Named};

/// The code of the form.
const CODE: &str = "S0400124";

/// The package of the form with every cell the program knows about.
pub(super) fn with_cells(package: FormPackage) -> FormPackage {
    let package = head(package);
    let package = figures(package);
    let package = activities(package);
    let package = assets(package);
    left_empty(package)
}

/// The identification and «Інформація щодо відсутності даних».
fn head(package: FormPackage) -> FormPackage {
    const HEAD: &[Named] = &[
        ("EDRPOUF", "Ідентифікаційний код ЄДРПОУ"),
        ("YY", "Звітний рік"),
        (
            "ZERO_ZVIT",
            "Інформація щодо відсутності даних: позначка – V",
        ),
        (
            "REASON",
            "Інформація щодо відсутності даних: причина відсутності даних",
        ),
    ];
    package.fields_from(
        CODE,
        HEAD.iter()
            .map(|(tag, label)| FieldSpec::new(tag, "заголовок", label)),
    )
}

/// The sections 1, 2 and 4–7: one figure, a mark or a date in a line.
fn figures(package: FormPackage) -> FormPackage {
    let Some(edition) = names::edition(EDITION) else {
        return package;
    };
    let specs = names::figures(&edition)
        .iter()
        .flat_map(|(line, label)| figure(line, label))
        .collect::<Vec<_>>();
    package.fields_from(CODE, specs)
}

/// The cells of one line of the sections 1, 2 and 4–7.
fn figure(line: &str, label: &str) -> Vec<FieldSpec> {
    let of = |graphs: &[Named]| -> Vec<FieldSpec> {
        graphs
            .iter()
            .map(|(graph, name)| {
                FieldSpec::new(
                    &format!("A{line}_{graph}"),
                    line,
                    &format!("{label}: {name}"),
                )
                .graph(graph)
            })
            .collect()
    };
    match line {
        "100" => vec![FieldSpec::new("N1", line, label)],
        "101" | "102" | "103" | "104" => of(&[("1", "число"), ("2", "місяць")]),
        "105" | "106" | "107" => of(&[("1", "позначка")]),
        "200" | "201" => of(&[("1", "так"), ("2", "ні")]),
        "700" => of(names::STOCK_COLUMNS),
        // Left empty: the taxes on the turnover are not told from the rest ([`is_open`]).
        "506" => Vec::new(),
        _ => tag_of(4, line, "1")
            .map(|tag| FieldSpec::new(&tag, line, label))
            .into_iter()
            .collect(),
    }
}

/// Section 3: the line 300 of the enterprise and the lines by КВЕД, which the template splits into
/// two tables with the same rows (columns 1–5 and 6–17).
fn activities(package: FormPackage) -> FormPackage {
    const TITLE: &str = "Розділ 3. Розподіл основних показників за видами економічної діяльності";
    let columns = names::activity_columns();
    let (first, second) = columns.split_at(5);

    let total = columns
        .iter()
        .filter_map(|(graph, label)| {
            let tag = tag_of(3, "300", graph)?;
            let name = format!("Усього по підприємству: {label}");
            Some(FieldSpec::new(&tag, "300", &name).graph(graph))
        })
        .collect::<Vec<_>>();
    let figures = |table: TableSpec, prefix: &str, from: usize, columns: &[Named]| {
        (from..)
            .zip(columns)
            .fold(table, |table, (n, (graph, label))| {
                table.column(FieldSpec::column(&format!("{prefix}{n}"), graph, label))
            })
    };

    package
        .fields_from(CODE, total)
        .table(figures(
            TableSpec::new("3", TITLE).columns(&[
                ("T1RXXXXG1S", "А", "Код за КВЕД на рівні класу"),
                ("T1RXXXXG2S", "Б", "Назва виду економічної діяльності"),
            ]),
            "T1RXXXXG",
            3,
            first,
        ))
        .table(figures(
            TableSpec::new("3 продовження", &format!("{TITLE} (продовження)")).columns(&[(
                "T2RXXXXG1S",
                "А",
                "Код за КВЕД на рівні класу",
            )]),
            "T2RXXXXG",
            2,
            second,
        ))
}

/// The rows of section 9.1 for which there is no kind of an asset.
const OPEN_ROWS: &[&str] = &["2111", "2201", "2322", "2501"];

/// The cells the books do not tell from the others: the taxes on the turnover (506), graph 8 of
/// section 8 (the losses from dangerous events), graph 5 of section 9.1 (the capital repairs are in
/// graph 4 with the improvements) and [`OPEN_ROWS`]. The file leaves them empty.
pub(super) fn is_open(section: usize, line: &str, graph: &str) -> bool {
    match section {
        5 => line == "506",
        8 => graph == "8",
        9 => OPEN_ROWS.contains(&line) || (graph == "5" && !line.starts_with('5')),
        _ => false,
    }
}

/// The sections 8 and 9: the assets and the capital investments by kind, without the cells left
/// empty ([`is_open`]).
fn assets(package: FormPackage) -> FormPackage {
    let part = |rows: &[Named], columns: &[Named], open: Option<&str>| {
        let rows = rows.iter().filter(|(line, _)| !OPEN_ROWS.contains(line));
        let graphs: Vec<&str> = columns
            .iter()
            .map(|(graph, _)| *graph)
            .filter(|graph| Some(*graph) != open)
            .collect();
        grid(CODE, rows.copied(), &graphs, table_tag)
    };

    package
        .fields_from(
            CODE,
            part(names::ASSET_ROWS, names::ASSET_COLUMNS, Some("8")),
        )
        .fields_from(
            CODE,
            part(names::CAPEX_ROWS, names::CAPEX_COLUMNS, Some("5")),
        )
        .fields_from(CODE, part(&names::vat_rows(), names::VAT_COLUMNS, None))
}

fn left_empty(package: FormPackage) -> FormPackage {
    package
        .leaves_empty(
            CODE,
            &["A506"],
            "податків і зборів, пов'язаних з обсягом реалізації, програма не відрізняє від пов'язаних з виробництвом (рядок 505): якщо вони були, упишіть їх",
        )
        .leaves_empty(
            CODE,
            &["A1*_8"],
            "програма не відрізняє вибуття активів унаслідок небезпечних подій від іншої ліквідації (графа 7): якщо вони були, упишіть їх",
        )
        .leaves_empty(
            CODE,
            &["A2*_5"],
            "капітальний ремонт, віднесений на капітальні інвестиції, стоїть у графі 4 разом з поліпшенням: якщо він був, перенесіть його частину",
        )
        .leaves_empty(
            CODE,
            &["A2111_*", "A2201_*", "A2322_*", "A2501_*"],
            "виду активу для цього рядка в картці немає: якщо такі капітальні інвестиції були, упишіть їх",
        )
        .leaves_empty(
            CODE,
            &["REASON_KOD"],
            "код причини відсутності даних ставить Кабінет респондента за обраною причиною: довідника кодів Держстат не публікує",
        )
        .leaves_empty(
            CODE,
            &[
                "NAZV", "IKMO", "IND", "OBLAST", "RAYON", "PUNKT", "RAYONMT", "VYLUTSA", "BUD",
                "KORP", "KVARTYRA", "TER_GROM", "KATOTTG_2", "B1000_*", "T4RXXXXG*", "T5RXXXXG*",
            ],
            "розділ 10 заповнює підприємство з двома й більше місцевими одиницями: програма не веде показників за місцевими одиницями, а для одного місця діяльності розділ порожній",
        )
}
