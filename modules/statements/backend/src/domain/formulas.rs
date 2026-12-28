//! Computes the formula and result lines of a form from its other lines (pure, no `ctx`). The
//! queries of the statements and the tables of the notes call it on the values they read.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::thousands::units_decimal;
use module_sdk_ledger::kernel::{Exact, Thousands};
use module_sdk_ledger::prelude::*;

use crate::model::edition::{LineDef, LineKind, Term};

/// The value of the line `code`; a line without a value is zero.
fn value_of(values: &BTreeMap<String, Amount>, code: &str) -> Amount {
    // saturate: a line without a value is zero
    values.get(code).copied().unwrap_or_default()
}

/// Formula and result lines computed from the other lines (in any order of definition).
pub fn apply_formulas(lines: &[LineDef], values: &mut BTreeMap<String, Amount>) {
    apply_formulas_around(lines, values, &BTreeSet::new());
}

/// Like [`apply_formulas`], but a total named in `entered` keeps its value: the accountant copied it
/// from a filed statement, and the totals above it are computed from it.
pub fn apply_formulas_around(
    lines: &[LineDef],
    values: &mut BTreeMap<String, Amount>,
    entered: &BTreeSet<String>,
) {
    let formulas: BTreeMap<&str, &[Term]> = lines
        .iter()
        .filter(|l| matches!(l.kind, LineKind::Formula | LineKind::Result))
        .filter_map(|l| Some((l.code.as_str(), l.formula.as_ref()?.terms())))
        .collect();
    fn evaluate(
        code: &str,
        formulas: &BTreeMap<&str, &[Term]>,
        values: &mut BTreeMap<String, Amount>,
        done: &mut BTreeSet<String>,
        depth: usize,
    ) -> Amount {
        let formula = formulas
            .get(code)
            .filter(|_| !done.contains(code) && depth <= 64);
        let Some(terms) = formula else {
            return value_of(values, code);
        };
        let mut sum = Amount::ZERO;
        for (k, c) in *terms {
            let v = evaluate(c, formulas, values, done, depth + 1);
            if *k < 0 {
                sum -= v;
            } else {
                sum += v;
            }
        }
        values.insert(code.to_string(), sum);
        done.insert(code.to_string());
        sum
    }
    let mut done = entered.clone();
    for code in formulas.keys() {
        #[expect(
            unused_must_use,
            reason = "the value of the line is written into `values`"
        )]
        evaluate(code, &formulas, values, &mut done, 0);
    }
}

/// An entered total that is not the sum of its lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotalMismatch {
    pub code: String,
    pub entered: Amount,
    /// What the lines of its formula give.
    pub computed: Amount,
    /// The lines of its formula.
    pub parts: Vec<String>,
}

/// The totals of `entered` that differ from the sum of the lines of their formulas by more than the
/// rounding of a filed statement: half of the unit `step` (in hryvnias) for the total and for each
/// of its lines.
pub fn total_mismatches(
    lines: &[LineDef],
    values: &BTreeMap<String, Amount>,
    entered: &BTreeSet<String>,
    step: u32,
) -> Vec<TotalMismatch> {
    let mut out = Vec::new();
    for l in lines.iter().filter(|l| entered.contains(&l.code)) {
        let Some(terms) = l.formula.as_ref().map(|f| f.terms()) else {
            continue;
        };
        let value = |code: &str| value_of(values, code);
        let computed: Amount = terms
            .iter()
            .map(|(sign, c)| if *sign < 0 { -value(c) } else { value(c) })
            .sum();
        // Half of the unit for every presented value, so twice the difference is compared with units.
        let presented = terms.iter().map(|_| 1).sum::<i64>() + 1;
        let units = Thousands::as_filed(units_decimal(presented, step)).hryvnias();
        let difference = Exact::from((value(&l.code) - computed).abs());
        if difference + difference > units {
            out.push(TotalMismatch {
                code: l.code.clone(),
                entered: value(&l.code),
                computed,
                parts: terms.iter().map(|(_, c)| c.clone()).collect(),
            });
        }
    }
    out
}

/// Whether the entered lines `given` say anything about `code`: the line itself or a line its
/// formula adds up, at any depth.
pub fn is_known(lines: &[LineDef], code: &str, given: &BTreeSet<String>) -> bool {
    fn known(lines: &[LineDef], code: &str, given: &BTreeSet<String>, depth: usize) -> bool {
        given.contains(code)
            || depth <= 64
                && lines
                    .iter()
                    .find(|l| l.code == code)
                    .and_then(|l| l.formula.as_ref())
                    .is_some_and(|f| {
                        f.terms()
                            .iter()
                            .any(|(_, c)| known(lines, c, given, depth + 1))
                    })
    }
    known(lines, code, given, 0)
}
