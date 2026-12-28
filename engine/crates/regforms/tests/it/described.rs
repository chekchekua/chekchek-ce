//! The description of the cells a test form does not care about.

use regforms::blank::CellState;
use regforms::{FieldSpec, FormPackage, TableSpec};

/// The package with a description of every cell it says nothing about: a test describes the
/// cells it is about, and a registered form has no other ones (D10).
pub(crate) fn described(package: FormPackage) -> FormPackage {
    let codes: Vec<String> = std::iter::once(&package.code)
        .chain(&package.annexes)
        .cloned()
        .collect();
    codes.iter().fold(package, |package, code| {
        let cells = regforms::blank::cells(&package, code).expect("the XSD of the form");
        let (columns, lines): (Vec<_>, Vec<_>) = cells
            .into_iter()
            .filter(|(_, c)| c.state == CellState::Undescribed)
            .map(|(tag, c)| (tag, c.column))
            .partition(|(_, column)| *column);
        let package = package.fields_from(
            code,
            lines.iter().map(|(tag, _)| FieldSpec::new(tag, "0", tag)),
        );
        if columns.is_empty() {
            return package;
        }
        let table = columns.iter().fold(
            TableSpec::new("0", "Інші графи"),
            |table, (tag, _)| table.column(FieldSpec::column(tag, "0", tag)),
        );
        package.table_of(code, table)
    })
}
