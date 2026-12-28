//! The next steps of a document: which document usually follows which. One table for the whole
//! program ([`NextSteps`]), whose rows name both documents by their capabilities, so that a module
//! joins it by declaring what its type is and never names a type of another module.
//!
//! The menu «Ввести на підставі» (`ReadCtx::based_on_options`) begins with the next steps of its
//! document, in the order of the rows. Whether a step is needed for the document at hand is the
//! answer of the type that is entered ([`crate::document::DocumentType::based_on_check`]): the
//! table only says that it can be.
//!
//! `App::build` keeps the table complete ([`check`]): when an application has both documents of a
//! row, the second one can be entered «на підставі» the first.

use crate::platform::app::{AppBuilder, Many, Point};
use crate::platform::meta::DocumentTypeMeta;
use crate::platform::meta::capabilities::Capability;

/// The rows of the table, in the order of the menu.
pub struct NextSteps;

// surface: the point NextSteps: which document usually follows which, by their capabilities
impl Point for NextSteps {
    type Item = NextStep;
    type Arity = Many;
    const NAME: &'static str = "next_steps";
}

/// A row of the table: a document with the capability `after` is usually followed by one with the
/// capability `step`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextStep {
    /// The name of the row, for the author of a module (an error of the build names it).
    pub code: &'static str,
    pub after: Capability,
    pub step: Capability,
    /// Why the step follows: the law or the practice of the books.
    pub because: &'static str,
}

impl NextStep {
    fn is_step(&self, after: &DocumentTypeMeta, step: &DocumentTypeMeta) -> bool {
        after.has_capability(self.after.clone()) && step.has_capability(self.step.clone())
    }
}

/// The place of the type `step` among the next steps of a document of the type `after`; `None` if
/// it is not one of them.
pub fn place<'a>(
    rows: impl IntoIterator<Item = &'a NextStep>,
    after: &DocumentTypeMeta,
    step: &DocumentTypeMeta,
) -> Option<usize> {
    rows.into_iter().position(|row| row.is_step(after, step))
}

/// The rows of the table that the registered types do not follow: the type of the step cannot be
/// entered «на підставі» the type it follows. The bases of the types are already resolved.
pub(crate) fn check(app: &AppBuilder, errors: &mut Vec<String>) {
    let types = || app.documents.values().map(|e| &e.meta);
    for row in app.contributed::<NextSteps>() {
        let row = row.item();
        for after in types().filter(|m| m.has_capability(row.after.clone())) {
            for step in types().filter(|m| row.is_step(after, m)) {
                if !step.based_on.contains(&after.code) {
                    errors.push(missing(row, after, step));
                }
            }
        }
    }
}

fn missing(row: &NextStep, after: &DocumentTypeMeta, step: &DocumentTypeMeta) -> String {
    format!(
        "next step `{}` ({}): document `{}` «{}» ({}) cannot be entered «на підставі» `{}` «{}» ({}). Add to `{}` the metadata `.based_on_capability({})` and a factory `FromBasis<ByCap<…>>` registered with `.based_on::<…>()`; see docs/modules.md, «Наступний крок»",
        row.code,
        row.because,
        step.code,
        step.label,
        row.step,
        after.code,
        after.label,
        row.after,
        step.code,
        row.after,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> NextStep {
        NextStep {
            code: "sale_paid",
            after: Capability::new("SALE"),
            step: Capability::new("RECEIPT"),
            because: "the buyer pays",
        }
    }

    fn meta(code: &str, cap: &'static str) -> DocumentTypeMeta {
        DocumentTypeMeta::of(code, code, code).capability(Capability::new(cap))
    }

    #[test]
    fn a_step_is_found_by_the_capabilities_of_both_documents() {
        let rows = [
            NextStep {
                code: "other",
                after: Capability::new("PURCHASE"),
                ..row()
            },
            row(),
        ];
        let (sale, receipt) = (meta("shop.sale", "SALE"), meta("bank.receipt", "RECEIPT"));
        assert_eq!(place(&rows, &sale, &receipt), Some(1));
        assert_eq!(place(&rows, &receipt, &sale), None);
    }

    #[test]
    fn the_error_names_the_row_and_both_types() {
        let text = missing(
            &row(),
            &meta("shop.sale", "SALE"),
            &meta("bank.receipt", "RECEIPT"),
        );
        for part in [
            "`sale_paid`",
            "the buyer pays",
            "`shop.sale`",
            "`bank.receipt`",
            "based_on_capability(SALE)",
        ] {
            assert!(text.contains(part), "{part} is not named in: {text}");
        }
    }
}
