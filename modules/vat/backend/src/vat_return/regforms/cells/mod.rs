//! The cells of the VAT return and its annexes (J0200126 / F0200126 and the annexes of
//! [`super::j0200126`]): the cells the program fills, named as the official form names them, and
//! the cells it leaves empty, each group with its reason. The names are those of the forms in the
//! archive `j0200126.arj` of the ДПС (наказ Мінфіну від 28.01.2016 № 21 у ред. наказу № 400).
//!
//! A cell the program should fill but does not (the data are in the books, the form asks for them)
//! has no reason here: it is named in [`open`].

mod annexes;
pub(super) mod clarifying;
mod d1;
mod open;

use module_sdk_ledger::xml::forms::FormCode;
use module_sdk_ledger::xml::{FieldSpec, FormPackage};

use super::j0200126::Codes;

/// A line of a form: the tag, the number and the name on the form.
type Line<'a> = (&'a str, &'a str, &'a str);

/// The applications of a payer that is reorganized and of its successor (Д2, Д3).
const NO_REORGANIZATION: &str = "реорганізації платника й правонаступництва програма не веде: заяв про передачу від'ємного значення чи реєстраційної суми та рядків правонаступника немає";

/// Findings of a tax audit: line 16.3 of the return and of the clarifying calculation, with the
/// table of the notices.
pub(super) const NO_AUDIT_NOTICES: &str = "податкових повідомлень-рішень за перевірками програма не веде, тож немає ні рядка 16.3, ні таблиці з їх даними";

/// Line 12 of the return and of the clarifying calculation.
pub(super) const NO_TAX_BILLS: &str =
    "податкових векселів (підрозділ 3 розд. XX ПКУ) програма не веде";

/// Line 8 of the return and of the clarifying calculation.
pub(super) const NO_MISUSED_IMPORT: &str = "цільового використання товарів, ввезених зі звільненням від ПДВ, програма не відстежує, тож і зобов'язань за нецільове не нараховує";

/// The package of the return with every cell the program knows about.
pub(super) fn with_cells(package: FormPackage, c: &Codes) -> FormPackage {
    let package = return_left_empty(package, c.form.as_str());
    let package = lines(
        c.form.as_str(),
        package,
        &[(
            "HA",
            "заголовок",
            "Відмітка про подання за останній звітний (податковий) період у разі анулювання реєстрації платником податку",
        )],
    );
    let package = d1::with_cells(package, c.d1.as_str());
    let package = annexes::with_cells(package, c);
    [c.d1.as_str(), c.d2.as_str(), c.d3.as_str(), c.d4.as_str(), c.d5.as_str()]
        .into_iter()
        .fold(package, |package, annex| {
            package.leaves_empty(
                annex,
                &["HZYP", "HZMP"],
                "період, що уточнюється, має лише додаток до уточнюючого розрахунку: у додатку до декларації його немає",
            )
        })
}

/// The cells of the return for operations the program does not keep.
fn return_left_empty(package: FormPackage, code: &str) -> FormPackage {
    package
        .leaves_empty(
            code,
            &["HK"],
            "касового методу (п. 187.10 ПКУ) програма не веде: зобов'язання й кредит виникають за першою подією",
        )
        .leaves_empty(
            code,
            &["HD2P"],
            "повідомлення про делегування філіям права складати податкові накладні програма не готує: переліку філій з їхніми номерами в обліку немає",
        )
        .leaves_empty(
            code,
            &["HVMD"],
            "ознаки, що товар вивезено за паперовою митною декларацією, в обліку немає, тож кількості таких декларацій програма не знає",
        )
        .leaves_empty(
            code,
            &["HJAR", "T1RXXXXG2S"],
            "доповнення довільної форми до декларації (п. 46.4 ПКУ) програма не готує",
        )
        .leaves_empty(code, &["R80GA", "R80GB"], NO_MISUSED_IMPORT)
        .leaves_empty(code, &["R120GA", "R120GB"], NO_TAX_BILLS)
        .leaves_empty(
            code,
            &[
                "R163GB",
                "R220G9",
                "T2RXXXXG5D",
                "T2RXXXXG6S",
                "T2RXXXXG7*",
                "T2RXXXXG8",
                "T2RXXXXG9",
            ],
            NO_AUDIT_NOTICES,
        )
}

/// Describes single cells, each on a line of its own.
fn lines(code: &str, package: FormPackage, lines: &[Line<'_>]) -> FormPackage {
    let specs = lines
        .iter()
        .map(|(tag, line, label)| FieldSpec::new(tag, line, label));
    package.fields_from(code, specs)
}

/// Describes a line of the form with its cells `(tag, graph)`, as the total of a table.
fn total(
    code: &str,
    package: FormPackage,
    (line, label): (&str, &str),
    cells: &[(&str, &str)],
) -> FormPackage {
    let specs = cells
        .iter()
        .map(|(tag, graph)| FieldSpec::new(tag, line, label).graph(graph));
    package.fields_from(code, specs)
}
