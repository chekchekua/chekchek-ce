//! `regforms-xsd-coverage`: the cells of the registered DPS and Derzhstat forms that the official
//! form asks for and the program does not fill yet (`FormPackage::open_cells`). A cell nothing is
//! said about does not get here: a form with one does not register (D10). Which cells are open is
//! known only to the built application, because the descriptions are built from tables and catalogs
//! of lines. So the test `form_cells::` of the edition writes them to [`LEDGER`] and fails when the
//! file is not what the application says, and this rule counts them by module: a violation belongs
//! to the module that registers the form, at the first place where it names the code.

use std::collections::BTreeMap;

use super::{Gate, Pending, Rule, Violation};
use crate::lexer::Tok;
use crate::workspace::Input;

/// The open cells of the forms, relative to `ce/`: written by the test `form_cells::` of the
/// edition.
pub const LEDGER: &str = "engine/crates/regforms/open-cells.tsv";

pub const RULE: Rule = Rule {
    name: "regforms-xsd-coverage",
    guarantee: "T-FORMS",
    about: "A cell of a registered DPS or Derzhstat form that the official form asks for and the \
            program does not fill yet (FormPackage::open_cells); the list \
            engine/crates/regforms/open-cells.tsv is written by the test form_cells:: of the edition.",
    run,
    gate: Gate::AllBut(PENDING),
};

/// The figures of the forms.
const FILL: &str = "the cells of the forms the modules do not fill yet";

const PENDING: &[Pending] = &[
    Pending::zone("modules/closing/backend/", FILL),
    Pending::zone("modules/fop/backend/", FILL),
    Pending::zone("modules/payroll/backend/", FILL),
    Pending::zone("modules/statements/backend/", FILL),
    Pending::zone("modules/trade/backend/", FILL),
    Pending::zone("modules/vat/backend/", FILL),
];

/// A row of the ledger: a form of a module and its open cells.
struct Row<'a> {
    module: &'a str,
    form: &'a str,
    cells: Vec<&'a str>,
}

/// The rows of the ledger, `<module>\t<form>\t<tag> <tag>…` (`#`: a comment), or the line that is
/// not one.
fn rows(ledger: &str) -> impl Iterator<Item = (u32, Result<Row<'_>, &str>)> {
    (1u32..)
        .zip(ledger.lines())
        .filter(|(_, l)| !l.is_empty() && !l.starts_with('#'))
        .map(|(n, l)| {
            let row = match l.split('\t').collect::<Vec<_>>()[..] {
                [module, form, cells] if !cells.is_empty() => Ok(Row {
                    module,
                    form,
                    cells: cells.split(' ').collect(),
                }),
                _ => Err(l),
            };
            (n, row)
        })
}

pub fn run(input: &Input) -> Vec<Violation> {
    // The first place where a crate names a form.
    let mut named: BTreeMap<(&str, &str), (&str, u32)> = BTreeMap::new();
    for (krate, u) in super::units(input, super::is_product) {
        for t in &u.code {
            if let Tok::Str(s) = &t.tok {
                named
                    .entry((krate, s.as_str()))
                    .or_insert((u.path.as_str(), t.line));
            }
        }
    }

    let mut out = Vec::new();
    for (line, row) in rows(&input.open_form_cells) {
        let row = match row {
            Ok(row) => row,
            Err(text) => {
                out.push(Violation::new(LEDGER, line, format!("not a row: {text}")));
                continue;
            }
        };
        let krate = format!("mod-{}", row.module);
        // A code the module builds (`format!`) is shown at its row of the ledger.
        let (path, at) = match named.get(&(krate.as_str(), row.form)) {
            Some((path, at)) => ((*path).to_string(), *at),
            None => (format!("modules/{}/backend/", row.module), line),
        };
        for cell in row.cells {
            out.push(Violation::new(
                &path,
                at,
                format!("{}: {cell} is open", row.form),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::fake::input;

    fn found(ledger: &str) -> Vec<String> {
        let mut inp = input(&[(
            "mod-x",
            "modules/x/backend/src/regforms/f.rs",
            "fn a() {}\nconst CODE: &str = \"F0000001\";",
        )]);
        inp.open_form_cells = ledger.into();
        run(&inp)
            .into_iter()
            .map(|v| format!("{}:{} {}", v.path, v.line, v.what))
            .collect()
    }

    #[test]
    fn an_open_cell_belongs_to_the_module_where_it_names_the_form() {
        assert_eq!(
            found("# a comment\nx\tF0000001\tR01G3 R02G3\nx\tF0000002\tR01\n"),
            [
                "modules/x/backend/src/regforms/f.rs:2 F0000001: R01G3 is open",
                "modules/x/backend/src/regforms/f.rs:2 F0000001: R02G3 is open",
                "modules/x/backend/:3 F0000002: R01 is open",
            ]
        );
        assert!(found("# nothing is open\n").is_empty());
    }

    #[test]
    fn a_row_that_is_not_one_is_reported() {
        assert_eq!(
            found("x\tF0000001\n"),
            ["engine/crates/regforms/open-cells.tsv:1 not a row: x\tF0000001"]
        );
    }
}
