//! JSON and text views of a form for the use cases, the reports, the print forms and the XML:
//! exact values (hryvnias with kopecks), presented values (thousands of hryvnias in the step of
//! the form), the profit / loss pairs, the brackets.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::Diagnostic;
use module_sdk_ledger::kernel::{Amount, Thousands};
use serde::Serialize;

use crate::domain::eps::EpsValue;
use crate::model::edition::{FormKind, Framework, LineDef, LineFill, LineKind};
use crate::queries::run::{
    ColumnSource, ControlResult, FormRun, RunTable, StatementPeriod, units_decimal,
};

/// A printable line of a line form: a result line is split into the profit and the loss lines.
#[derive(Debug, Clone)]
pub struct ViewLine<'a> {
    pub code: String,
    pub label: String,
    pub def: &'a LineDef,
    /// The loss part of a result line (value = −signed value when negative).
    pub loss: bool,
}

/// Lines of a form in order, the result lines split into their profit and loss lines.
pub fn view_lines(run: &FormRun) -> Vec<ViewLine<'_>> {
    let mut out = Vec::new();
    for l in &run.edition.lines {
        if l.fill == LineFill::Hidden {
            continue;
        }
        out.push(ViewLine {
            code: l.code.clone(),
            label: l.label.clone(),
            def: l,
            loss: false,
        });
        if l.kind == LineKind::Result
            && let Some(loss) = &l.loss
        {
            out.push(ViewLine {
                code: loss.clone(),
                // saturate: a line without a loss label gets «збиток»
                label: l.loss_label.clone().unwrap_or_else(|| "збиток".into()),
                def: l,
                loss: true,
            });
        }
    }
    out
}

impl ViewLine<'_> {
    /// Exact value shown on the line (a result line: the profit or the loss, positive).
    pub fn exact(&self, run: &FormRun, column: &str) -> module_sdk_ledger::kernel::Amount {
        let v = run.exact(column, &self.def.code);
        if self.def.kind == LineKind::Result {
            if self.loss {
                if v.is_negative() { -v } else { Amount::ZERO }
            } else if v.is_positive() {
                v
            } else {
                Amount::ZERO
            }
        } else {
            v
        }
    }

    /// Presented units shown on the line.
    pub fn units(&self, run: &FormRun, column: &str) -> i64 {
        let v = run.units(column, &self.def.code);
        if self.def.kind == LineKind::Result {
            if self.loss { (-v).max(0) } else { v.max(0) }
        } else {
            v
        }
    }

    /// The value is printed in parentheses (an expense, a loss, a negative signed line).
    pub fn in_brackets(&self, units: i64) -> bool {
        if units == 0 {
            return false;
        }
        if self.loss {
            return true;
        }
        if self.def.bracket {
            return units > 0;
        }
        units < 0
    }
}

/// Presented units as a decimal number of thousands (the text of a cell).
pub use crate::queries::run::units_decimal as thousands;

/// Text of a presented value on a printed form: blank for zero, `120,0` / `120`, in
/// parentheses when `brackets` (the absolute value).
pub fn presented_text(units: i64, step: u32, brackets: bool) -> String {
    if units == 0 {
        return String::new();
    }
    let v = units_decimal(units.abs(), step);
    let text = number_text(v, if step == 100 { 1 } else { 0 });
    if brackets {
        format!("({text})")
    } else if units < 0 {
        format!("-{text}")
    } else {
        text
    }
}

/// `1234.5` → `1 234,5` with the given number of decimals.
pub fn number_text(v: rust_decimal::Decimal, decimals: u32) -> String {
    let mut v = v.round_dp_with_strategy(
        decimals,
        rust_decimal::RoundingStrategy::MidpointAwayFromZero,
    );
    v.rescale(decimals);
    let s = v.abs().to_string();
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i.to_string(), Some(f.to_string())),
        None => (s, None),
    };
    let mut grouped = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            grouped.push(' ');
        }
        grouped.push(ch);
    }
    let sign = if v.is_sign_negative() && !v.is_zero() {
        "-"
    } else {
        ""
    };
    match frac {
        Some(f) => format!("{sign}{grouped},{f}"),
        None => format!("{sign}{grouped}"),
    }
}

/// Text of an exact value: `1 234,56`, blank for zero, parentheses as for presented values.
pub fn exact_text(a: module_sdk_ledger::kernel::Amount, brackets: bool) -> String {
    if a.is_zero() {
        return String::new();
    }
    let text = number_text(a.abs().decimal(), 2);
    if brackets {
        format!("({text})")
    } else if a.is_negative() {
        format!("-{text}")
    } else {
        text
    }
}

/// The view of a form for the use cases (`statements.form.get`, `statements.package.get`): the
/// edition of the form, the period, the columns, the lines and the tables with their exact values
/// (hryvnias with kopecks) and presented values (thousands of hryvnias in the step of the form, by
/// column key), the diagnostics and the control relations. The data of a form's edition
/// (`statements.edition.list`) define which lines and columns it has, so the values of a line and
/// of a row are objects keyed by the codes of the columns.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "StatementsFormView")]
pub struct FormView {
    /// Code of the form: `1-м`, `2-м`, `1`, `2`, `3`, `3-н`, `4`, `5`, …
    pub form: &'static str,
    /// Code of the edition: `2026.1`, `2027.1`, `2013.1`.
    pub edition: &'static str,
    /// `<form>@<edition>`.
    pub id: String,
    pub title: &'static str,
    pub kind: FormKind,
    pub framework: Framework,
    /// Code by ДКУД.
    pub dkud: &'static str,
    /// Presentation step in hryvnias (100 or 1000).
    pub step: u32,
    pub unit: &'static str,
    pub verified: bool,
    pub notes: &'static [String],
    pub period: StatementPeriod,
    pub columns: Vec<ViewColumn>,
    pub lines: Vec<LineView>,
    /// The tables of a table form (forms 4 and 5).
    pub tables: Vec<ViewTable>,
    pub diagnostics: Vec<Diagnostic>,
    pub controls: Vec<ControlResult>,
}

/// A column of a form view.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsFormColumn")]
pub struct ViewColumn {
    /// `begin` / `end` of the balance sheet, `current` / `previous` of the other forms.
    pub key: &'static str,
    pub label: &'static str,
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Where the values come from.
    pub source: ColumnSource,
}

/// A presented value of a cell of the view: the units of the step of the form, read as thousands of
/// hryvnias (`42.5`, `204`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentedValue {
    pub units: i64,
    pub step: u32,
}

impl Serialize for PresentedValue {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Serialize::serialize(&units_decimal(self.units, self.step), serializer)
    }
}

/// A line of a form view.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsFormLine")]
pub struct LineView {
    /// Code of the line; empty for a header.
    pub code: String,
    pub label: String,
    pub kind: LineKind,
    pub level: u8,
    /// The value is shown in parentheses (a deduction or a loss).
    pub bracket: bool,
    /// The exact values by column key; absent for a line without a value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<BTreeMap<&'static str, Amount>>,
    /// The presented values by column key; absent for a line without a value.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<BTreeMap<String, Thousands>>")]
    pub presented: Option<BTreeMap<&'static str, PresentedValue>>,
    /// The values of section IV (earnings per share) by column key; only for its lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<BTreeMap<String, rust_decimal::Decimal>>")]
    pub values: Option<BTreeMap<String, EpsValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A table in the view of a table form.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsFormTable")]
pub struct ViewTable {
    /// Code of the table (form 5: the section `I`, `II`, …).
    pub code: String,
    pub title: &'static str,
    pub columns: Vec<ViewTableColumn>,
    pub rows: Vec<ViewRow>,
}

/// A table column in a form view.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsFormTableColumn")]
pub struct ViewTableColumn {
    pub key: &'static str,
    pub label: &'static str,
}

/// A table row in a form view.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsFormRow")]
pub struct ViewRow {
    pub code: &'static str,
    pub label: &'static str,
    pub level: u8,
    /// The exact values by column key.
    pub exact: BTreeMap<&'static str, Amount>,
    /// The presented values by column key.
    #[schemars(with = "BTreeMap<String, Thousands>")]
    pub presented: BTreeMap<&'static str, PresentedValue>,
}

/// The JSON view of a form (use cases `statements.form.get` and `statements.package.get`).
pub fn form_json(run: &FormRun) -> FormView {
    let ed = run.edition;
    FormView {
        form: &ed.form,
        edition: &ed.edition,
        id: ed.id(),
        title: &ed.title,
        kind: ed.kind,
        framework: ed.framework,
        dkud: &ed.dkud,
        step: ed.step,
        unit: &ed.unit,
        verified: ed.verified,
        notes: &ed.notes,
        period: run.period,
        columns: run
            .columns
            .iter()
            .map(|c| ViewColumn {
                key: c.key,
                label: c.label,
                from: c.from,
                to: c.to,
                source: c.source,
            })
            .collect(),
        lines: view_lines(run).iter().map(|v| line_view(run, v)).collect(),
        tables: run
            .tables
            .iter()
            .filter_map(|t| table_view(run, t))
            .collect(),
        diagnostics: run.diagnostics.clone(),
        controls: run.controls.clone(),
    }
}

fn line_view(run: &FormRun, v: &ViewLine<'_>) -> LineView {
    let of_shares = v.def.section == "eps";
    let mut exact = BTreeMap::new();
    let mut presented = BTreeMap::new();
    for c in run.columns.iter().filter(|_| !of_shares) {
        exact.insert(c.key, v.exact(run, c.key));
        presented.insert(
            c.key,
            PresentedValue {
                units: v.units(run, c.key),
                step: run.edition.step,
            },
        );
    }
    let values = of_shares.then(|| {
        run.eps
            .iter()
            .map(|(col, e)| (col.clone(), e.value_of(&v.code)))
            .collect()
    });
    let has_value = v.def.has_value();
    LineView {
        code: v.code.clone(),
        label: v.label.clone(),
        kind: if v.loss { LineKind::Result } else { v.def.kind },
        level: v.def.level,
        bracket: v.def.bracket || v.loss,
        exact: has_value.then_some(exact),
        presented: has_value.then_some(presented),
        values,
        note: v.def.note.clone(),
    }
}

fn table_view(run: &FormRun, t: &RunTable) -> Option<ViewTable> {
    let def = run.edition.table(&t.code)?;
    let row = |r: &'static LineDef| {
        let mut exact = BTreeMap::new();
        let mut presented = BTreeMap::new();
        for c in &def.columns {
            exact.insert(c.key.as_str(), t.exact.get(&r.code, &c.key));
            presented.insert(
                c.key.as_str(),
                PresentedValue {
                    units: t.units(&r.code, &c.key),
                    step: run.edition.step,
                },
            );
        }
        ViewRow {
            code: &r.code,
            label: &r.label,
            level: r.level,
            exact,
            presented,
        }
    };
    Some(ViewTable {
        code: t.code.clone(),
        title: &def.title,
        columns: def
            .columns
            .iter()
            .map(|c| ViewTableColumn {
                key: &c.key,
                label: &c.label,
            })
            .collect(),
        rows: def.rows.iter().filter(|r| r.has_value()).map(row).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn texts() {
        assert_eq!(presented_text(2038, 100, false), "203,8");
        assert_eq!(presented_text(420, 100, true), "(42,0)");
        assert_eq!(presented_text(204, 1000, false), "204");
        assert_eq!(presented_text(-12345, 1000, false), "-12 345");
        assert_eq!(presented_text(0, 100, true), "");
        assert_eq!(number_text(dec!(1234567.5), 1), "1 234 567,5");
        assert_eq!(number_text(dec!(0.05), 2), "0,05");
        assert_eq!(
            exact_text(
                module_sdk_ledger::kernel::Amount::new(dec!(36250.55)),
                false
            ),
            "36 250,55"
        );
        assert_eq!(
            exact_text(module_sdk_ledger::kernel::Amount::new(dec!(42000)), true),
            "(42 000,00)"
        );
    }
}
