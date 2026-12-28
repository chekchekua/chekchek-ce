//! The cells of the returns of the module: the ones the program fills, by the line (field) and the
//! name of the official form, and the ones it leaves empty, each group with its reason. The names
//! are those of the forms in the archives of the DPS (`engine/crates/regforms/xsd/README.md`,
//! «Форми місцевих податків»), one file here per return.

pub(super) mod j0302006;
pub(super) mod j0302108;
pub(super) mod j0303604;
pub(super) mod j0602008;
pub(super) mod j0800108;

use module_sdk_ledger::xml::{FieldSpec, FormPackage};

/// A line of a form: the tag, the number and the name on the form.
type Line = (&'static str, &'static str, &'static str);

/// п. 46.4 ПКУ: «у разі необхідності платник податків може подати … доповнення».
const SUPPLEMENT: &str = "доповнення до декларації за довільною формою платник складає сам, коли має що пояснити (п. 46.4 ПКУ): програма такого тексту не веде";

const PHONE_CODE: &str = "у картці організації телефон — одне поле, разом з міжміським кодом: він весь у рядку «телефон»";

const FAX: &str =
    "факс на бланку — за бажанням платника, а в картці організації номера факсу немає";

fn lines(package: FormPackage, code: &str, lines: &[Line]) -> FormPackage {
    let specs = lines
        .iter()
        .map(|(tag, line, label)| FieldSpec::new(tag, line, label));
    package.fields_from(code, specs)
}

/// The tag of a cell of a form by its line and graph: `("5.1", "3")` → `R051G3`.
fn cell_tag(line: &str, graph: &str) -> String {
    format!("R0{}G{graph}", line.replace('.', ""))
}
