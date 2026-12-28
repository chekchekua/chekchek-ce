//! The ledger of the open cells of the DPS and Derzhstat forms of this edition,
//! `engine/crates/regforms/open-cells.tsv` (T-FORMS): the cells that the official form asks for and
//! the program does not fill yet (`FormPackage::open_cells`). The rule `regforms-xsd-coverage` of
//! `cargo xtask` counts them by module. A cell nothing is said about is not here: a form with one
//! does not register (D10).
//!
//! The ledger is written from the built application, never by hand: a cell the module starts to fill
//! leaves it.
//!
//! ```text
//! cargo test -p edition-community --test product -- form_cells::
//! FORM_CELLS_UPDATE=1 cargo test -p edition-community --test product -- form_cells::   # write it
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use regforms::blank::open_xsd;

const HEADER: &str = "\
# The open cells of the forms: the official form asks for them and the program does not fill them
# yet (FormPackage::open_cells). Written by the test `form_cells::` of the edition; do not edit.
# module\tform\tcells
";

fn path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../engine/crates/regforms/open-cells.tsv")
}

/// Calls `take` with every form of the edition — a main form or an annex — its module and package.
fn for_each_form(mut take: impl FnMut(&str, &regforms::FormPackage, &str)) {
    let app = crate::build_app(None).expect("the application of the edition");
    let conn = app.open_in_memory().expect("a database in memory");
    let ctx = engine::ReadCtx::new(&app, &conn);
    for f in regforms::registry::all(&ctx) {
        let p = &f.package;
        for code in std::iter::once(&p.code).chain(&p.annexes) {
            take(&f.module, p, code);
        }
    }
}

/// The ledger as the application says it: a row per form with open cells.
fn ledger() -> String {
    let mut rows: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for_each_form(|module, p, code| {
        let open = open_xsd(p, code).unwrap_or_else(|e| panic!("{code}: {e}"));
        if !open.is_empty() {
            // An annex may belong to two packages.
            rows.entry((module.to_string(), code.to_string()))
                .or_default()
                .extend(open);
        }
    });
    let rows: String = rows
        .into_iter()
        .map(|((module, form), cells)| {
            let cells: Vec<String> = cells.into_iter().collect();
            format!("{module}\t{form}\t{}\n", cells.join(" "))
        })
        .collect();
    format!("{HEADER}{rows}")
}

#[test]
fn the_ledger_of_the_open_cells_is_what_the_forms_say() {
    let now = ledger();
    if std::env::var_os("FORM_CELLS_UPDATE").is_some() {
        std::fs::write(path(), &now).expect("the ledger is written");
        return;
    }
    let committed = std::fs::read_to_string(path()).expect("the ledger is read");
    let committed: Vec<&str> = committed.lines().collect();
    let differ: Vec<&str> = now
        .lines()
        .filter(|l| !committed.contains(l))
        .chain(
            committed
                .iter()
                .copied()
                .filter(|l| !now.lines().any(|n| n == *l)),
        )
        .collect();
    assert!(
        differ.is_empty(),
        "engine/crates/regforms/open-cells.tsv is not what the forms say; write it again with \
         FORM_CELLS_UPDATE=1. Rows that differ:\n{}",
        differ.join("\n")
    );
}
