//! What a repost changes in the books of one recorder, as the accountant reads it: the accounts of
//! an entry or the register of a movement, the analytics, and the figure before and after
//! (`integrity.repost.start`). The digests say that the rows differ; these lines say how.
//!
//! The rows of a recorder are added up by what they name ([`BookLines`]), so an order of the rows or
//! an entry split in two is not a change. A row whose text or marks alone differ changes no figure
//! and gives no line.

use std::collections::BTreeMap;

use kernel::{Amount, Id, Qty};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::catalog::Names;
use crate::ctx::ReadCtx;
use crate::error::Result;
use crate::platform::analytics::DimSetKey;
use crate::platform::analytics::side::side_values;
use crate::platform::ledger::gl::GlEntry;
use crate::platform::ledger::registers::{ResValue, ResourceKind, StoredMovement};

/// The lines of one document an answer names; the others are counted.
const LINES_SHOWN: usize = 20;

/// A figure of the books of a document that a repost changes: the turnover of an entry `(Дт, Кт)` or
/// a resource of a register, by its analytics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "IntegrityRepostChange")]
pub struct RepostChange {
    /// The debit account; absent for a movement of a register.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dr: Option<String>,
    /// The credit account; absent for a movement of a register.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cr: Option<String>,
    /// The code of the register; absent for an entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub register: Option<String>,
    /// «Перша подія з ПДВ».
    #[serde(rename = "register$", default, skip_serializing_if = "Option::is_none")]
    pub register_title: Option<String>,
    /// The names of the analytics: «Дт Цукор, Основний склад; Кт ТОВ «Постач»».
    pub analytics: String,
    /// What is counted: «Сума», «Кількість», a resource of the register.
    pub measure: String,
    pub kind: ResourceKind,
    /// The figure now, a decimal; an expense of a register is negative.
    pub before: String,
    /// The figure after the repost.
    pub after: String,
    pub delta: String,
}

/// What the rows of a figure name: the same key before and after is the same line.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum LineKey {
    Entry {
        dr: String,
        cr: String,
        analytics: Vec<Option<String>>,
        measure: Measure,
    },
    Movement {
        register: String,
        dims: Vec<Option<String>>,
        resource: usize,
    },
}

/// The figure of an entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Measure {
    Amount,
    Quantity,
    Currency(String),
}

/// The names and the total of the rows of one key.
#[derive(Debug, Clone)]
struct Line {
    register_title: Option<String>,
    analytics: String,
    measure: String,
    total: ResValue,
}

/// The books of a recorder by what the rows name.
#[derive(Debug, Default)]
pub(super) struct BookLines(BTreeMap<LineKey, Line>);

impl BookLines {
    /// The entries and movements of `recorder` as `ctx` reads them now.
    pub(super) fn of(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<BookLines> {
        let mut lines = BookLines::default();
        let names = ctx.names();

        for stored in ctx.recorder_entries(recorder)? {
            lines.entry(ctx, &names, &stored.entry)?;
        }
        for movement in ctx.recorder_movements(recorder)? {
            lines.movement(ctx, &names, &movement)?;
        }

        Ok(lines)
    }

    fn add(&mut self, key: LineKey, line: Line) {
        match self.0.get_mut(&key) {
            Some(seen) => seen.total = sum(seen.total, line.total),
            None => {
                self.0.insert(key, line);
            }
        }
    }

    fn entry(&mut self, ctx: &ReadCtx<'_>, names: &Names<'_>, e: &GlEntry) -> Result<()> {
        let dr = Side::of(ctx, names, &e.dr_sub, e.dr_carrier, e.dr_dims.as_ref())?;
        let cr = Side::of(ctx, names, &e.cr_sub, e.cr_carrier, e.cr_dims.as_ref())?;
        let (mut ids, mut shown) = (dr.ids, Vec::new());
        ids.extend(cr.ids);
        shown.extend(dr.names.map(|n| format!("Дт {n}")));
        shown.extend(cr.names.map(|n| format!("Кт {n}")));
        // The function account of an expense by element (class 8).
        if let Some(o) = &e.origin {
            let side = Side::of(ctx, names, &o.sub, o.carrier, o.dims.as_ref())?;
            ids.push(Some(o.account.to_string()));
            ids.extend(side.ids);
            shown.push(match side.names {
                Some(n) => format!("рахунок {} {n}", o.account),
                None => format!("рахунок {}", o.account),
            });
        }

        let mut put = |measure: Measure, label: String, total: ResValue| {
            let key = LineKey::Entry {
                dr: e.dr.to_string(),
                cr: e.cr.to_string(),
                analytics: ids.clone(),
                measure,
            };
            let line = Line {
                register_title: None,
                analytics: shown.join("; "),
                measure: label,
                total,
            };
            self.add(key, line);
        };
        put(Measure::Amount, "Сума".into(), ResValue::Amount(e.amount));
        if let Some(qty) = e.dr_qty.or(e.cr_qty) {
            put(Measure::Quantity, "Кількість".into(), ResValue::Qty(qty));
        }
        if let Some(cur) = e.dr_cur.or(e.cr_cur) {
            let code = cur.currency().to_string();
            let label = format!("Сума, {code}");
            put(
                Measure::Currency(code),
                label,
                ResValue::Amount(cur.amount()),
            );
        }
        Ok(())
    }

    fn movement(&mut self, ctx: &ReadCtx<'_>, names: &Names<'_>, m: &StoredMovement) -> Result<()> {
        let def = ctx.app().register_def(&m.register)?;
        let dims: Vec<Option<String>> = def
            .dims
            .iter()
            .map(|d| m.row.dim(&d.name).map(str::to_string))
            .collect();
        let shown: Vec<String> = def
            .dims
            .iter()
            .filter_map(|d| {
                let value = m.row.dim(&d.name)?;
                Some(match &d.ref_type {
                    Some(_) => names.get(value),
                    None => d.value_label(value).to_string(),
                })
            })
            .collect();

        for (resource, r) in def.resources.iter().enumerate() {
            // A rate does not add up.
            if r.basis_points {
                continue;
            }
            let Some((_, value)) = m.row.values.iter().find(|(name, _)| *name == r.name) else {
                continue;
            };
            let key = LineKey::Movement {
                register: m.register.clone(),
                dims: dims.clone(),
                resource,
            };
            let line = Line {
                register_title: Some(def.label.clone()),
                analytics: shown.join(", "),
                measure: r.label.clone(),
                total: if m.sign < 0 { negated(*value) } else { *value },
            };
            self.add(key, line);
        }
        Ok(())
    }

    /// The figures that `after` changes, at most [`LINES_SHOWN`], and how many there are in all.
    pub(super) fn changes(&self, after: &BookLines) -> (Vec<RepostChange>, usize) {
        let mut out: Vec<RepostChange> = self
            .0
            .iter()
            .filter_map(|(key, line)| {
                let then = after.0.get(key).map(|l| l.total);
                change(key, line, Some(line.total), then)
            })
            .collect();
        out.extend(
            after
                .0
                .iter()
                .filter(|(key, _)| !self.0.contains_key(key))
                .filter_map(|(key, line)| change(key, line, None, Some(line.total))),
        );
        // The entries first, by their accounts, then the registers; the old line beside the new one.
        out.sort_by(|a, b| {
            let order = |c: &RepostChange| (c.register.clone(), c.dr.clone(), c.cr.clone());
            order(a).cmp(&order(b))
        });
        let total = out.len();
        out.truncate(LINES_SHOWN);
        (out, total)
    }
}

/// A side of an entry: the ids of its analytics and their names.
struct Side {
    ids: Vec<Option<String>>,
    names: Option<String>,
}

impl Side {
    fn of(
        ctx: &ReadCtx<'_>,
        names: &Names<'_>,
        sub: &[Option<String>; 3],
        carrier: Option<Id>,
        dims: Option<&DimSetKey>,
    ) -> Result<Side> {
        let mut ids = sub.to_vec();
        let mut shown: Vec<String> = sub.iter().flatten().map(|v| names.get(v)).collect();
        let values = side_values(ctx, carrier.as_ref(), dims)?;
        ids.push(carrier.map(|c| c.to_string()));
        for v in values.0 {
            if !v.cost_object {
                ids.push(Some(v.value.to_string()));
            }
            shown.push(v.value_repr);
        }
        Ok(Side {
            ids,
            names: (!shown.is_empty()).then(|| shown.join(", ")),
        })
    }
}

/// The change of a line, `None` if its figure stays. A line without rows on one side is zero there.
fn change(
    key: &LineKey,
    line: &Line,
    before: Option<ResValue>,
    after: Option<ResValue>,
) -> Option<RepostChange> {
    let turnover = |side: Option<ResValue>| match side {
        Some(v) => v,
        None => zero_of(line.total),
    };
    let (before, after) = (turnover(before), turnover(after));
    if before == after {
        return None;
    }
    let (dr, cr, register) = match key {
        LineKey::Entry { dr, cr, .. } => (Some(dr.clone()), Some(cr.clone()), None),
        LineKey::Movement { register, .. } => (None, None, Some(register.clone())),
    };
    Some(RepostChange {
        dr,
        cr,
        register,
        register_title: line.register_title.clone(),
        analytics: line.analytics.clone(),
        measure: line.measure.clone(),
        kind: kind_of(line.total),
        before: text(before),
        after: text(after),
        delta: text(sum(after, negated(before))),
    })
}

fn kind_of(v: ResValue) -> ResourceKind {
    match v {
        ResValue::Amount(_) => ResourceKind::Amount,
        ResValue::Qty(_) => ResourceKind::Qty,
        ResValue::Int(_) => ResourceKind::Int,
    }
}

fn zero_of(v: ResValue) -> ResValue {
    match v {
        ResValue::Amount(_) => ResValue::Amount(Amount::ZERO),
        ResValue::Qty(_) => ResValue::Qty(Qty::ZERO),
        ResValue::Int(_) => ResValue::Int(0),
    }
}

fn negated(v: ResValue) -> ResValue {
    match v {
        ResValue::Amount(a) => ResValue::Amount(-a),
        ResValue::Qty(q) => ResValue::Qty(-q),
        // A counter of a register is far from the limits of `i64`
        ResValue::Int(i) => ResValue::Int(i.saturating_neg()),
    }
}

/// The sum of two values of one resource: they are of one kind, the kind of the resource.
fn sum(a: ResValue, b: ResValue) -> ResValue {
    match (a, b) {
        (ResValue::Amount(x), ResValue::Amount(y)) => ResValue::Amount(x + y),
        (ResValue::Qty(x), ResValue::Qty(y)) => ResValue::Qty(x + y),
        // A counter of a register is far from the limits of `i64`
        (ResValue::Int(x), ResValue::Int(y)) => ResValue::Int(x.saturating_add(y)),
        (x, ResValue::Amount(_) | ResValue::Qty(_) | ResValue::Int(_)) => x,
    }
}

fn text(v: ResValue) -> String {
    match v {
        ResValue::Amount(a) => a.to_string(),
        ResValue::Qty(q) => q.to_string(),
        ResValue::Int(i) => i.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(dr: &str, whom: &str) -> LineKey {
        LineKey::Entry {
            dr: dr.into(),
            cr: "631".into(),
            analytics: vec![Some(whom.into())],
            measure: Measure::Amount,
        }
    }

    fn line(whom: &str, amount: i64) -> Line {
        Line {
            register_title: None,
            analytics: whom.into(),
            measure: "Сума".into(),
            total: ResValue::Amount(Amount::from_int(amount)),
        }
    }

    fn lines(rows: &[(&str, &str, i64)]) -> BookLines {
        let mut out = BookLines::default();
        for (dr, whom, amount) in rows {
            out.add(entry(dr, whom), line(whom, *amount));
        }
        out
    }

    #[test]
    fn a_moved_amount_leaves_one_account_and_comes_to_another() {
        let (changes, total) = lines(&[("92", "Оренда", 100), ("281", "Цукор", 50)])
            .changes(&lines(&[("93", "Оренда", 100), ("281", "Цукор", 50)]));
        assert_eq!(total, 2);
        let of = |c: &RepostChange| {
            (
                c.dr.clone().unwrap_or_default(),
                c.before.clone(),
                c.after.clone(),
                c.delta.clone(),
            )
        };
        assert_eq!(
            of(&changes[0]),
            (
                "92".into(),
                "100.00".into(),
                "0.00".into(),
                "-100.00".into()
            )
        );
        assert_eq!(
            of(&changes[1]),
            ("93".into(), "0.00".into(), "100.00".into(), "100.00".into())
        );
    }

    #[test]
    fn rows_split_otherwise_are_not_a_change() {
        let (changes, total) = lines(&[("92", "Оренда", 60), ("92", "Оренда", 40)])
            .changes(&lines(&[("92", "Оренда", 100)]));
        assert_eq!((changes.len(), total), (0, 0));
    }

    #[test]
    fn a_long_list_is_cut_and_counted() {
        let names: Vec<String> = (0..LINES_SHOWN + 5).map(|i| format!("Товар {i}")).collect();
        let rows: Vec<(&str, &str, i64)> = names.iter().map(|n| ("281", n.as_str(), 10)).collect();
        let (changes, total) = lines(&rows).changes(&BookLines::default());
        assert_eq!((changes.len(), total), (LINES_SHOWN, LINES_SHOWN + 5));
    }
}
