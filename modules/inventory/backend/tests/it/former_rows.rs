//! Bases that an earlier version wrote: the rows of a correction that says the same stay as they are,
//! byte for byte, whatever is posted, recalculated or checked after the update.

use module_sdk_ledger::prelude::*;
use pretty_assertions::assert_eq;

use crate::common::{Fx, a, fx_with, q};

/// How many steps of a way are listed one by one (`domain::costing::chain::LISTED_STEPS`).
const LISTED_STEPS: usize = 64;

/// A derived movement as it is stored, without its id.
pub type Stored = (
    String,
    i64,
    String,
    i64,
    i64,
    String,
    i64,
    i64,
    Option<String>,
);

impl Fx {
    /// The derived movements of the stock up to `through`, as they are stored.
    pub fn stored(&self, through: &str) -> Vec<Stored> {
        let mut stmt = self
            .t
            .conn
            .prepare(
                "SELECT recorder_id, line_no, date, seq, sign, d1 || ' ' || d2, r1, r2, attrs
                 FROM led_core_reg_movements
                 WHERE source = 'inventory.costing' AND date <= ?1 ORDER BY recorder_id, line_no, id",
            )
            .unwrap();
        let rows = stmt.query_map([through], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        });
        rows.unwrap().map(Result::unwrap).collect()
    }

    /// Lists the steps of the long ways of the stored corrections one by one, as an earlier version
    /// did. Returns how many rows that changed.
    pub fn as_former_version(&mut self) -> usize {
        let rows: Vec<(i64, String)> = {
            let mut stmt = self
                .t
                .conn
                .prepare(
                    "SELECT id, attrs FROM led_core_reg_movements
                     WHERE source = 'inventory.costing' AND attrs LIKE '%coverUnits%'",
                )
                .unwrap();
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
            rows.unwrap().map(Result::unwrap).collect()
        };
        let mut changed = 0;
        for (id, attrs) in rows {
            let mut attrs: Value = serde_json::from_str(&attrs).unwrap();
            let Some(path) = attrs["coverUnits"].get_mut("path") else {
                continue;
            };
            if !list_steps(path.as_array_mut().unwrap()) {
                continue;
            }
            module_sdk_ledger::testing::unguarded(|| {
                self.t.conn.execute(
                    "UPDATE led_core_reg_movements SET attrs = ?2 WHERE id = ?1",
                    module_sdk_ledger::testing::sql::params![id, attrs.to_string()],
                )
            })
            .unwrap();
            changed += 1;
        }
        changed
    }

    /// Saves every document of `docs` again without changes.
    pub fn repost(&mut self, docs: &[Id]) {
        for &doc in docs {
            self.edit(doc, |_| {});
        }
    }
}

/// The rows are the same, byte for byte. Shows the first that is not: a diff of all the ways of a
/// ring takes minutes.
pub fn assert_same_rows(now: &[Stored], before: &[Stored]) {
    let first = now
        .iter()
        .zip(before)
        .position(|(now, before)| now != before);
    if let Some(i) = first {
        let short = |row: &Stored| format!("{row:?}").chars().take(900).collect::<String>();
        panic!("row {i}:\n{}\nwas\n{}", short(&now[i]), short(&before[i]));
    }
    assert_eq!(now.len(), before.len(), "the number of rows");
}

/// The rows without their attributes: the document and line, the moment, the place, the quantity and
/// the amount.
fn figures(rows: Vec<Stored>) -> Vec<Stored> {
    let figure = |mut row: Stored| {
        row.8 = None;
        row
    };
    rows.into_iter().map(figure).collect()
}

/// An end of a range of positions in thousandths.
fn end(range: &Value, i: usize) -> i64 {
    range[i]
        .as_str()
        .unwrap()
        .parse::<Qty>()
        .unwrap()
        .to_scaled()
}

/// Splits the positions that the first entry of an issue has gathered in a long way into steps of
/// their own. Returns whether there were any.
fn list_steps(path: &mut Vec<Value>) -> bool {
    if path.len() < LISTED_STEPS {
        return false;
    }
    let mut steps = Vec::new();
    let mut seen: Vec<Value> = Vec::new();
    for entry in path.iter_mut().take(LISTED_STEPS) {
        let ranges = entry["positions"].as_array().unwrap().clone();
        if ranges.is_empty() || seen.contains(&entry["issue"]) {
            continue;
        }
        seen.push(entry["issue"].clone());
        let (first, rest) = halves(&ranges);
        entry["positions"] = json!([first]);
        steps.extend(
            rest.into_iter()
                .map(|range| json!({"issue": entry["issue"], "positions": [range]})),
        );
    }
    let found = !steps.is_empty();
    path.extend(steps);
    found
}

/// The first range of positions and the others; a single range of several positions in two.
fn halves(ranges: &[Value]) -> (Value, Vec<Value>) {
    if let [only] = ranges {
        let (lo, hi) = (end(only, 0), end(only, 1));
        if hi - lo > 1 {
            let middle = Qty::from_scaled(lo + (hi - lo) / 2);
            return (json!([only[0], middle]), vec![json!([middle, only[1]])]);
        }
    }
    (ranges[0].clone(), ranges[1..].to_vec())
}

impl Fx {
    /// A transfer of `first` from `x` to `y` and of `second` back in one document.
    fn swap(&mut self, on: &str, x: Id, y: Id, first: &str, second: &str) -> Id {
        let item = self.sugar;
        self.t.post_doc(
            "test_swap",
            self.org,
            on,
            json!({}),
            json!({"goods": [
                {"from": x, "to": y, "item": item, "qty": first},
                {"from": y, "to": x, "item": item, "qty": second}
            ]}),
        )
    }

    /// The answer of the check that posts the documents of the year again on trial.
    pub fn repost_check(&mut self) -> Value {
        self.t.ok(
            "integrity.repost.start",
            json!({"org": self.org, "from": "2026-01-01", "to": "2026-12-31"}),
        )
    }

    /// The program finds nothing wrong with the cost: against a recalculation of its own, by the
    /// rule of the engine that compares the rows byte by byte and by a trial repost.
    fn assert_right(&mut self) {
        self.assert_verified();
        let reposted = self.repost_check();
        assert_eq!(reposted["ok"], true, "{reposted}");
        let found = self.t.ok("integrity.start", json!({})).to_string();
        assert!(
            !found.contains("inventory.costing.incremental_equals_full"),
            "{found}"
        );
    }
}

/// Three swaps of two warehouses beyond the stock, then the only receipt: 2 for 61,11. The longest
/// way of a correction has 79 steps. The rows are those of an earlier version: every step in an
/// entry of its own. January ends with 0,5 and 1,5 in stock.
fn long_ring() -> (Fx, Vec<Id>) {
    let mut f = fx_with(InventoryMethod::Average, true);
    let (w1, w2, sugar) = (f.wh1, f.wh2, f.sugar);
    let docs = vec![
        f.swap("2026-01-01", w2, w1, "2", "3"),
        f.swap("2026-01-11", w1, w2, "1.5", "2"),
        f.swap("2026-01-21", w1, w2, "2", "3"),
        f.receipt("2026-01-21", w2, sugar, "2", "61.11"),
    ];
    assert!(
        f.as_former_version() > 0,
        "a way is longer than the listed steps"
    );
    (f, docs)
}

/// A full recalculation, the checks and the documents saved again leave the rows byte for byte.
#[test]
fn rows_of_an_earlier_version_stay_as_they_are() {
    let (mut f, docs) = long_ring();
    let before = f.stored("2026-12-31");
    let r =
        f.t.ok("inventory.costing.recalculate", json!({"org": f.org}));
    assert_eq!(r["changedEntries"], 0, "recalculate: {r}");
    f.assert_right();
    assert_same_rows(&f.stored("2026-12-31"), &before);
    f.repost(&docs);
    f.assert_right();
    assert_same_rows(&f.stored("2026-12-31"), &before);
}

/// The whole cost is that of the only receipt, 61,11, before and after a change of a document whose
/// rows the earlier version wrote.
#[test]
fn a_document_of_an_earlier_version_can_be_changed_and_put_back() {
    let (mut f, docs) = long_ring();
    let before = f.stored("2026-12-31");
    let total = |f: &Fx| {
        let of = |w| f.stock(w, f.sugar, "2026-12-31");
        let (x, y) = (of(f.wh1), of(f.wh2));
        (x.0 + y.0, x.1 + y.1)
    };
    assert_eq!(total(&f), (q("2"), a("61.11")));
    f.edit(docs[2], |v| v["tables"]["goods"][0]["qty"] = json!("1.5"));
    f.assert_right();
    assert_eq!(total(&f), (q("2"), a("61.11")));
    f.edit(docs[2], |v| v["tables"]["goods"][0]["qty"] = json!("2"));
    f.assert_right();
    assert_eq!(total(&f), (q("2"), a("61.11")));
    assert_eq!(figures(f.stored("2026-12-31")), figures(before));
}

/// January is closed; what February receives and moves leaves its rows as they are.
#[test]
fn a_closed_month_of_an_earlier_version_stays_as_it_is() {
    let (mut f, _) = long_ring();
    let january = f.stored("2026-01-31");
    f.t.ok(
        "period.lock.set",
        json!({"org": f.org, "date": "2026-01-31"}),
    );
    let (w1, w2, sugar) = (f.wh1, f.wh2, f.sugar);
    for w in [w1, w2] {
        f.receipt("2026-02-14", w, sugar, "30", "900");
    }
    f.transfer("2026-02-15", w1, w2, sugar, "3");
    assert_same_rows(&f.stored("2026-01-31"), &january);
    f.assert_right();
}

/// The way of a short ring as an earlier version wrote it: the transfer 05.01 А → Б passed two sets of
/// its positions on, with a step of another transfer between them. The form is a part of the books
/// (the period lock compares the rows), so it must not change.
#[test]
fn a_short_way_is_written_as_before() {
    let mut f = fx_with(InventoryMethod::Average, true);
    let (w1, w2, sugar) = (f.wh1, f.wh2, f.sugar);
    f.transfer("2026-01-10", w1, w2, sugar, "5");
    f.transfer("2026-01-20", w2, w1, sugar, "4");
    f.receipt("2026-01-10", w1, sugar, "2", "116");
    let fourth = f.transfer("2026-01-05", w2, w1, sugar, "3");
    f.receipt("2026-01-20", w2, sugar, "4", "224");
    f.transfer("2026-01-20", w1, w2, sugar, "5");
    let seventh = f.transfer("2026-01-05", w2, w1, sugar, "5");
    f.transfer("2026-01-05", w1, w2, sugar, "1");

    let entry = |doc: Id, seq: i64, lo: &str, hi: &str| {
        json!({
            "issue": {"recorder": doc, "line": 1, "moment": {"date": "2026-01-05", "seq": seq}},
            "positions": [[lo, hi]]
        })
    };
    let ways: Vec<Value> = f
        .stored("2026-01-31")
        .into_iter()
        .filter_map(|row| {
            serde_json::from_str::<Value>(&row.8?).unwrap()["coverUnits"]
                .get("path")
                .cloned()
        })
        .collect();
    let expected = json!([
        entry(fourth, 4, "1.625", "2.375"),
        entry(seventh, 7, "0.500", "1.125"),
        entry(fourth, 4, "1.125", "1.625"),
    ]);
    assert!(ways.contains(&expected), "{ways:#?}");

    let january = f.stored("2026-01-31");
    f.t.ok(
        "period.lock.set",
        json!({"org": f.org, "date": "2026-01-31"}),
    );
    f.receipt("2026-02-14", w1, sugar, "3", "90");
    assert_same_rows(&f.stored("2026-01-31"), &january);
    f.assert_right();
}

/// Only the form of a way is no difference: a kopeck, a thousandth of a unit or another
/// attribute of the same row is found, by the check of the cost, by the rule of the engine and by a
/// trial repost.
#[test]
fn a_difference_in_a_row_of_an_earlier_version_is_seen() {
    let long = format!(
        "source = 'inventory.costing' AND json_array_length(attrs, '$.coverUnits.path') > {LISTED_STEPS}"
    );
    for damage in [
        "r2 = r2 + 1",
        "r1 = r1 + 1",
        "attrs = json_set(attrs, '$.coverUnits.depth', 1)",
    ] {
        let (mut f, _) = long_ring();
        f.assert_right();
        let sql = format!(
            "UPDATE led_core_reg_movements SET {damage}
             WHERE id = (SELECT MIN(id) FROM led_core_reg_movements WHERE {long})"
        );
        let n = module_sdk_ledger::testing::unguarded(|| f.t.conn.execute(&sql, [])).unwrap();
        assert_eq!(n, 1, "{damage}");
        let r = f.t.ok("inventory.costing.check", json!({"org": f.org}));
        assert_eq!(r["ok"], false, "{damage}: {r}");
        let found = f.t.ok("integrity.start", json!({})).to_string();
        assert!(
            found.contains("inventory.costing.incremental_equals_full"),
            "{damage}: {found}"
        );
        let reposted = f.repost_check();
        assert_eq!(reposted["ok"], false, "{damage}: {reposted}");
    }
}
