//! Table forms (form № 4, the sections of form № 5): exact values by row and column, row
//! formulas inside a column, computed columns (`10 = 3 + 4 + 5 + 6 + 7 − 8 − 9`) and the
//! rounding of every column by algorithm R ([`crate::domain::round`]).

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Amount;

use crate::domain::round::{RoundSpec, round};
use crate::model::edition::{LineKind, TableDef};

/// Exact values of a table: row → column → amount.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableValues {
    pub cells: BTreeMap<String, BTreeMap<String, Amount>>,
}

impl TableValues {
    pub fn add(&mut self, row: &str, col: &str, amount: Amount) {
        if amount.is_zero() {
            return;
        }
        *self
            .cells
            .entry(row.to_string())
            .or_default()
            .entry(col.to_string())
            .or_default() += amount;
    }

    pub fn set(&mut self, row: &str, col: &str, amount: Amount) {
        self.cells
            .entry(row.to_string())
            .or_default()
            .insert(col.to_string(), amount);
    }

    /// The value of a row of the form in the column `col`.
    pub fn line<F: module_sdk_ledger::kernel::Form>(
        &self,
        row: &module_sdk_ledger::kernel::FormLine<F>,
        col: &str,
    ) -> Amount {
        self.get(row.as_str(), col)
    }

    pub fn get(&self, row: &str, col: &str) -> Amount {
        self.cells
            .get(row)
            .and_then(|c| c.get(col))
            .copied()
            // saturate: a cell without a value is zero
            .unwrap_or_default()
    }

    /// Applies the row formulas in every data column, then the computed columns.
    pub fn apply(&mut self, def: &TableDef) {
        let data_cols: Vec<&str> = def
            .columns
            .iter()
            .filter(|c| c.formula.is_none())
            .map(|c| c.key.as_str())
            .collect();
        for col in &data_cols {
            let mut column: BTreeMap<String, Amount> = self
                .cells
                .iter()
                .filter_map(|(r, cs)| cs.get(*col).map(|v| (r.clone(), *v)))
                .collect();
            crate::domain::formulas::apply_formulas(&def.rows, &mut column);
            for (r, v) in column {
                self.set(&r, col, v);
            }
        }
        self.apply_columns(def);
    }

    /// Computed columns from the data columns of each row.
    pub fn apply_columns(&mut self, def: &TableDef) {
        for c in &def.columns {
            let Some(formula) = &c.formula else {
                continue;
            };
            for r in def.rows.iter().filter(|r| r.has_value()) {
                let v: Amount = formula
                    .terms()
                    .iter()
                    .map(|(k, key)| {
                        let x = self.get(&r.code, key);
                        if *k < 0 { -x } else { x }
                    })
                    .sum();
                self.set(&r.code, &c.key, v);
            }
        }
    }
}

/// Presented values of a table in units of the step.
pub type TableUnits = BTreeMap<String, BTreeMap<String, i64>>;

/// Rounds every data column of a table by algorithm R; computed columns are the sums of the rounded
/// cells. `preset` holds cells fixed in advance, (row, column) → units.
pub fn round_table(
    def: &TableDef,
    values: &TableValues,
    step: u32,
    preset: &BTreeMap<(String, String), i64>,
) -> (TableUnits, Vec<crate::domain::round::Residual>) {
    let mut out: TableUnits = BTreeMap::new();
    let mut residuals = Vec::new();
    let mut spec = RoundSpec {
        order: def
            .rows
            .iter()
            .filter(|r| r.has_value())
            .map(|r| r.code.clone())
            .collect(),
        roots: def.roots.clone(),
        protected: def.protected.iter().cloned().collect(),
        ..RoundSpec::default()
    };
    for r in &def.rows {
        if let Some(formula) = &r.formula {
            spec.formulas
                .insert(r.code.clone(), formula.terms().to_vec());
            if !r.others.is_empty() {
                spec.others.insert(r.code.clone(), r.others.clone());
            }
            if !r.last.is_empty() {
                spec.last.insert(r.code.clone(), r.last.clone());
            }
        }
        if r.kind == LineKind::Memo {
            spec.memos.push((r.code.clone(), r.parent.clone()));
        }
    }
    for c in def.columns.iter().filter(|c| c.formula.is_none()) {
        let exact: BTreeMap<String, Amount> = def
            .rows
            .iter()
            .filter(|r| r.has_value())
            .map(|r| (r.code.clone(), values.get(&r.code, &c.key)))
            .collect();
        let mut s = spec.clone();
        s.preset = preset
            .iter()
            .filter(|((_, col), _)| *col == c.key)
            .map(|((row, _), v)| (row.clone(), *v))
            .collect();
        // A total of preset cells is fixed too, so nothing is apportioned to the empty lines
        // beneath it (form 4: 4095 = 4000 + 4005 + 4010 + 4090).
        let (units, column_residuals) = round(&exact, &s, step).into_parts();
        residuals.extend(column_residuals.into_iter().map(|mut x| {
            x.line = format!("{} (графа {})", x.line, c.key);
            x
        }));
        for (row, v) in units {
            out.entry(row).or_default().insert(c.key.clone(), v);
        }
    }
    for c in &def.columns {
        let Some(formula) = &c.formula else {
            continue;
        };
        for r in def.rows.iter().filter(|r| r.has_value()) {
            let v: i64 = formula
                .terms()
                .iter()
                .map(|(k, key)| {
                    k * out
                        .get(&r.code)
                        .and_then(|m| m.get(key))
                        .copied()
                        // saturate: a cell without presented units is zero
                        .unwrap_or(0)
                })
                .sum();
            out.entry(r.code.clone())
                .or_default()
                .insert(c.key.clone(), v);
        }
    }
    (out, residuals)
}
