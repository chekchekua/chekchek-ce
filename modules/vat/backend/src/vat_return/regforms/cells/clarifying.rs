//! The cells of the clarifying calculation (J0217026 / F0217026), by the forms of the archive
//! `j0217026.arj` of the ДПС. The annexes Д1–Д5 are those of the return with the period being
//! clarified.

use module_sdk_ledger::xml::forms::FormCode;
use module_sdk_ledger::xml::{FieldSpec, FormPackage, schemas};

use super::super::j0200126::codes_of;
use super::super::j0217026::COLUMNS;
use super::{Line, NO_AUDIT_NOTICES, NO_MISUSED_IMPORT, NO_TAX_BILLS, annexes, d1, lines, total};
use crate::vat_return::domain::lines::{LINES, SEA_FIELD_LABEL};

/// The package of the calculation with every cell the program knows about.
pub(in crate::vat_return::regforms) fn with_cells(package: FormPackage, code: &str) -> FormPackage {
    let package = marks(package, code);
    let package = indicators(package, code);
    let package = penalty_and_registers(package, code);
    let package = left_empty(package, code);
    clarified_annexes(package, code)
}

const CLARIFIED_PERIOD: &[Line<'_>] = &[
    ("HZYP", "03", "Період, що уточнюється: рік"),
    ("HZMP", "03", "Період, що уточнюється: місяць"),
];

fn clarified_annexes(package: FormPackage, code: &str) -> FormPackage {
    let annex = codes_of(code);
    let package = d1::with_cells(package, annex.d1.as_str());
    let package = annexes::d2(package, annex.d2.as_str());
    let package = annexes::d3(package, annex.d3.as_str());
    let package = annexes::d4(package, annex.d4.as_str());
    let package = annexes::d5(package, annex.d5.as_str());
    [
        annex.d1.as_str(),
        annex.d2.as_str(),
        annex.d3.as_str(),
        annex.d4.as_str(),
        annex.d5.as_str(),
    ]
    .into_iter()
    .fold(package, |package, annex| {
        lines(annex, package, CLARIFIED_PERIOD)
    })
}

/// The period being clarified and the marks of the annexes.
fn marks(package: FormPackage, code: &str) -> FormPackage {
    let package = lines(code, package, CLARIFIED_PERIOD);
    let package = lines(
        code,
        package,
        &[(
            "HVPP",
            "031",
            "Показники цього періоду вже уточнювалися раніше",
        )],
    );
    let annex = codes_of(code);
    let marks = [
        ("HD1", "Д1", annex.d1.as_str()),
        ("HD2", "Д2", annex.d2.as_str()),
        ("HD3", "Д3", annex.d3.as_str()),
        ("HD4", "Д4", annex.d4.as_str()),
        ("HD5", "Д5", annex.d5.as_str()),
    ]
    .into_iter()
    .filter_map(|(tag, line, form)| {
        let form = schemas::embedded(form)?;
        Some(FieldSpec::new(tag, line, form.title))
    });
    package.fields_from(code, marks)
}

/// The lines of the return in the graphs 4–6. The form gives a line two rows («Колонка А», «Колонка
/// Б»), each with these graphs; here they are the graphs `А4`–`А6` and `Б4`–`Б6` of one line, so
/// the line is named once and its base stands next to its VAT.
fn indicators(package: FormPackage, code: &str) -> FormPackage {
    let package = package.graphs(
        code,
        &[
            ("А4", "Колонка А: показник, який уточнюється"),
            ("А5", "Колонка А: уточнений показник"),
            ("А6", "Колонка А: різниця"),
            ("Б4", "Колонка Б: показник, який уточнюється"),
            ("Б5", "Колонка Б: уточнений показник"),
            ("Б6", "Колонка Б: різниця"),
        ],
    );
    LINES.iter().fold(package, |package, def| {
        let Some((_, a, b)) = COLUMNS.iter().find(|(line, _, _)| *line == def.line) else {
            return package;
        };
        // Line 15 of the return is line 15.1 of the calculation (see `COLUMNS`).
        let line = match def.line.as_str() {
            "15" => "15.1",
            line => line,
        };
        let cells: Vec<(&str, &str)> = [(a, ["А4", "А5", "А6"]), (b, ["Б4", "Б5", "Б6"])]
            .into_iter()
            .filter_map(|(tags, graphs)| tags.as_ref().map(|tags| tags.iter().zip(graphs)))
            .flatten()
            .map(|(tag, graph)| (tag.name(), graph))
            .collect();
        total(code, package, (line, def.label), &cells)
    })
}

/// The lines that only the calculation has: 18.1, 18.2 and the sum of п. 200¹.3 ПКУ in 19.1.
fn penalty_and_registers(package: FormPackage, code: &str) -> FormPackage {
    let package = total(
        code,
        package,
        ("18.1", "Сума штрафу, нарахована платником самостійно"),
        &[("R181GB6", "Б6")],
    );
    let package = total(
        code,
        package,
        (
            "18.2",
            "Сума зменшення залишку податкових зобов'язань, не сплачених за період, який уточнюється",
        ),
        &[("R182GB6", "Б6")],
    );
    lines(
        code,
        package,
        &[
            (
                "R182G3",
                "18.2",
                "Залишок податкових зобов'язань, не сплачений за період, який уточнюється, на момент подання",
            ),
            ("R191G3", "19.1", SEA_FIELD_LABEL),
        ],
    )
}

fn left_empty(package: FormPackage, code: &str) -> FormPackage {
    package
        .leaves_empty(code, &["R80G*"], NO_MISUSED_IMPORT)
        .leaves_empty(code, &["R120G*"], NO_TAX_BILLS)
        .leaves_empty(
            code,
            &["R152G*"],
            "рядок 15.2 — про необоротні активи, придбані до 01.07.2015: програма уточнює лише декларації, складені в ній за періоди з жовтня 2024 року, а в декларації такого рядка вже немає",
        )
        .leaves_empty(code, &["R163G*", "R220G9", "T2*"], NO_AUDIT_NOTICES)
}
