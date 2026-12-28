//! The control relations of the edition on the columns of a form.

use super::*;
use crate::model::edition::{ControlDef, Term};

impl Builder<'_, '_> {
    /// Checks the control relations of the edition on the exact and the presented values.
    pub(super) fn controls(&self, run: &mut FormRun) -> Result<()> {
        for def in &run.edition.controls {
            let relation = Relation::parse(&def.expr)?;
            for c in &run.columns {
                let result = relation.on(def, c);
                if !result.exact_ok || !result.presented_ok {
                    run.diagnostics
                        .push(relation.broken(run.edition, def, c, &result));
                }
                run.controls.push(result);
            }
        }
        run.diagnostics.extend(negative_assets(run));
        Ok(())
    }
}

/// A control relation: two sums of lines and the comparison between them.
struct Relation {
    left: Vec<Term>,
    op: Op,
    right: Vec<Term>,
}

impl Relation {
    fn parse(expr: &str) -> Result<Self> {
        let (left, op, right) = parse_control(expr).map_err(Error::internal)?;
        Ok(Relation { left, op, right })
    }

    fn holds<T: PartialOrd>(&self, a: T, b: T) -> bool {
        match self.op {
            Op::Eq => a == b,
            Op::Ge => a >= b,
            Op::Le => a <= b,
        }
    }

    /// The relation on a column. Comparatives entered by hand are checked on the values that were
    /// entered.
    fn on(&self, def: &ControlDef, c: &RunColumn) -> ControlResult {
        let (left, right) = (sum_exact(&self.left, c), sum_exact(&self.right, c));
        ControlResult {
            id: def.id.clone(),
            severity: def.severity,
            label: def.label.clone(),
            column: c.key.to_string(),
            exact_ok: self.holds(left, right),
            presented_ok: self.holds(sum_units(&self.left, c), sum_units(&self.right, c)),
            left,
            right,
        }
    }

    fn broken(
        &self,
        ed: &Edition,
        def: &ControlDef,
        c: &RunColumn,
        result: &ControlResult,
    ) -> Diagnostic {
        let sign = match self.op {
            Op::Eq => "≠",
            Op::Ge => "<",
            Op::Le => ">",
        };
        let (left, right) = (money(result.left), money(result.right));
        // The relation is broken only after the rounding: the accountant sees the presented values
        // (НП(С)БО 1, п. 3 розд. I — тис. грн), not the exact ones, which are equal.
        let values = if result.exact_ok {
            format!(
                "{} {sign} {} {} (порушено лише на поданих значеннях після округлення; точні суми {left} і {right})",
                presented_sum_text(sum_units(&self.left, c), ed.step),
                presented_sum_text(sum_units(&self.right, c), ed.step),
                if ed.step == 100 {
                    "тис. грн з одним десятковим знаком"
                } else {
                    "тис. грн"
                },
            )
        } else {
            format!("{left} {sign} {right}")
        };
        let text = format!(
            "Контроль {} ({}, {}): {} — не виконується: {values}",
            def.id,
            ed.display(),
            c.label.to_lowercase(),
            def.label,
        );
        Notice::new(code_of(def.severity, c.source), text).into()
    }
}

/// An error blocks only in a column that comes from the ledger. In an entered or imported one, or in
/// a snapshot, it is a warning; so is a control that only warns or informs (the editions have none,
/// every control is an error).
fn code_of(severity: ControlSeverity, source: ColumnSource) -> N {
    match severity {
        ControlSeverity::Error
            if matches!(source, ColumnSource::Ledger | ColumnSource::Opening) =>
        {
            N::ControlFailed
        }
        ControlSeverity::Error | ControlSeverity::Warning | ControlSeverity::Info => {
            N::ControlFailedEntered
        }
    }
}

fn sum_exact(terms: &[Term], c: &RunColumn) -> Amount {
    terms
        .iter()
        .map(|(sign, line)| {
            let value = c.exact.value(line);
            if *sign < 0 { -value } else { value }
        })
        .sum()
}

fn sum_units(terms: &[Term], c: &RunColumn) -> i64 {
    terms.iter().map(|(sign, line)| sign * c.units(line)).sum()
}

/// The asset lines of the ledger that came out negative (38 more than the receivables …).
fn negative_assets(run: &FormRun) -> Vec<Diagnostic> {
    let ed = run.edition;
    if ed.kind != FormKind::Balance {
        return Vec::new();
    }
    let mut out = Vec::new();
    for c in run
        .columns
        .iter()
        .filter(|c| c.source == ColumnSource::Ledger)
    {
        let negative = ed.value_lines().filter(|l| {
            l.section == "assets"
                && l.kind == LineKind::Accounts
                && !l.any_sign
                && l.fill != LineFill::Hidden
                && c.exact.value(&l.code).is_negative()
        });
        for l in negative {
            let n = Notice::new(
                N::NegativeLine,
                format!(
                    "{} ({}): рядок {} «{}» від'ємний: {}",
                    ed.display(),
                    c.label.to_lowercase(),
                    l.code,
                    l.label,
                    money(c.exact.value(&l.code))
                ),
            );
            let n = if l.code == "1125" {
                n.cause(
                    "Резерв сумнівних боргів (38) більший за дебіторську заборгованість покупців",
                )
            } else {
                n
            };
            out.push(n.into());
        }
    }
    out
}
