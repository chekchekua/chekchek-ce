//! The rules changed by the releases (`engine::rule_start::ChangedRules`): every rule of the code
//! is registered, says in words what it changes and names the forms its periods are given in. A
//! rule without them would keep a month on its former calculation and tell the accountant nothing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use engine::rule_start::{ChangedRule, ChangedRules};

/// The rules whose change is in no form and no report, so that there is no report to name: the
/// register «Витрати платника податку» of a legal entity is read by nothing and shown nowhere, and
/// what is withheld from the wages by writs is in no form.
const TOLD_BY_NO_FORM: [&str; 2] = ["fop.entrepreneur_expenses", "payroll.writ_protected_income"];

/// The rules registered in the application of the edition, and the codes of its forms.
fn registered() -> (Vec<ChangedRule>, BTreeSet<String>) {
    let app = crate::build_app(None).expect("the application of the edition");
    let conn = app.open_in_memory().expect("a database in memory");
    let ctx = engine::ReadCtx::new(&app, &conn);
    let forms = regforms::registry::all(&ctx)
        .iter()
        .flat_map(|f| std::iter::once(&f.package.code).chain(&f.package.annexes))
        .cloned()
        .collect();
    let rules = app
        .contributions::<ChangedRules>()
        .iter()
        .map(|c| *c.item())
        .collect();
    (rules, forms)
}

/// The rules declared in the sources: the codes after `ChangedRule {`.
fn declared(dir: &Path, out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).expect("a folder of the sources") {
        let path = entry.expect("an entry of the folder").path();
        if path.is_dir() {
            if !path.ends_with("target") && !path.ends_with("tests") {
                declared(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).expect("a source file");
            for part in text.split("ChangedRule {").skip(1) {
                let Some(code) = part.trim_start().strip_prefix("code: \"") else {
                    continue;
                };
                let code = code.split('"').next().expect("the code of the rule");
                out.insert(code.to_string());
            }
        }
    }
}

#[test]
fn every_rule_of_the_code_is_registered() {
    let ce = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut in_code = BTreeSet::new();
    declared(&ce.join("engine/crates"), &mut in_code);
    declared(&ce.join("modules"), &mut in_code);

    let (rules, _) = registered();
    let known: BTreeSet<String> = rules.iter().map(|r| r.code.to_string()).collect();
    assert!(in_code.len() > 20, "the rules of the code are not found");
    assert_eq!(in_code, known);
}

#[test]
fn every_rule_says_what_it_changes_and_where_it_is_given() {
    let (rules, forms) = registered();
    assert!(!rules.is_empty(), "no rule is registered");
    for rule in rules {
        let first = rule.change.chars().next();
        assert!(
            first.is_some_and(|c| !c.is_uppercase() || rule.change.starts_with("ПДВ")),
            "{}: опис зміни – кінець речення, з малої літери: «{}»",
            rule.code,
            rule.change
        );
        assert!(
            !rule.change.ends_with('.'),
            "{}: крапку ставить текст, у який входить опис",
            rule.code
        );
        assert_eq!(
            rule.given_in.is_empty(),
            TOLD_BY_NO_FORM.contains(&rule.code),
            "{}: форм не названо",
            rule.code
        );
        for kind in rule.given_in {
            for form in regforms::filing::forms_of(kind) {
                assert!(
                    forms.contains(*form),
                    "{}: форми {form} немає серед форм програми",
                    rule.code
                );
            }
        }
    }
}
