//! Entries of «Уцінка запасів» through a write-down, a partial sale and a restoration. The amounts
//! are computed by hand from НП(С)БО 9: the stock is carried at the lower of the cost and the net
//! realizable value (п. 24, 25), and a restoration returns no more than the write-down that is
//! still on the stock (п. 28).

use module_sdk_ledger::prelude::*;
use pretty_assertions::assert_eq;

use crate::common::{Fx, a, fx, q};

/// Posts «Уцінка запасів» of the whole stock of sugar at a net realizable value per unit.
fn revalue(f: &mut Fx, on: &str, qty: &str, nrv: &str) -> Id {
    f.t.post_doc(
        "inventory.writedown",
        f.org,
        on,
        json!({"warehouse": f.wh1}),
        json!({"goods": [{"item": f.sugar, "qty": qty, "nrvPrice": nrv}]}),
    )
}

fn entries(f: &Fx, doc: Id) -> Vec<(String, String, Amount)> {
    f.t.entry_triples(doc)
}

fn entry(dr: &str, cr: &str, amount: &str) -> (String, String, Amount) {
    (dr.to_string(), cr.to_string(), a(amount))
}

#[test]
fn a_restoration_returns_only_the_write_down_left_on_the_stock() {
    let mut f = fx();
    let (wh, sugar) = (f.wh1, f.sugar);
    // 100 units at 200,00.
    f.receipt("2026-01-10", wh, sugar, "100", "20000");

    // 100 × 150,00 = 15 000,00; 20 000,00 − 15 000,00 = 5 000,00 (Інструкція № 291: рах. 946).
    let down = revalue(&mut f, "2026-03-31", "100", "150");
    assert_eq!(entries(&f, down), vec![entry("946", "281", "5000")]);
    assert_eq!(f.stock(wh, sugar, "2026-03-31"), (q("100"), a("15000")));

    // 60 units leave at the written-down 150,00: 9 000,00, and 60 % of the write-down with them.
    let sale = f.sale("2026-04-15", wh, sugar, "60");
    assert_eq!(entries(&f, sale), vec![entry("902", "281", "9000")]);

    // The value rose to 210,00, above the cost. 40 × 50,00 = 2 000,00 of the write-down is left, so
    // the stock returns to its cost 40 × 200,00 = 8 000,00, not to 40 × 210,00 = 8 400,00.
    let up = revalue(&mut f, "2026-06-30", "40", "210");
    assert_eq!(entries(&f, up), vec![entry("281", "719", "2000")]);
    assert_eq!(f.stock(wh, sugar, "2026-06-30"), (q("40"), a("8000")));
}
