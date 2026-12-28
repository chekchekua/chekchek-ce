//! The row of a document whose item is a set written off by its parts: one row, several costing
//! requests, one per part. Each names the row it belongs to ([`SetRow`]), so whatever compares the
//! rows of a document with their cost (the cost columns, the minimum VAT base, a return of the
//! goods) takes the parts together as the cost of the set.
//!
//! The requests of a row are numbered as the parts of a row of a cost table
//! ([`super::cost_columns::cost_line`]): the first has the line of the row itself.

use kernel::{Id, Qty};
use serde::{Deserialize, Serialize};

use super::CostingRequest;
use crate::error::Result;
use crate::platform::ledger::attrs::Attr;

/// The row a request belongs to when it writes off a part of the set of the row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetRow {
    /// The set: the item of the row.
    pub item: Id,
    /// The quantity of the row, in sets.
    pub qty: Qty,
    /// The line of the row: the line of its first request.
    pub line: i64,
}

impl Attr for SetRow {
    const KEY: &'static str = "setRow";
}

/// What the row of a request sells: its item, its quantity and its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowGoods {
    pub item: Id,
    pub qty: Qty,
    pub line: i64,
}

impl CostingRequest {
    /// The goods of the row the request belongs to: those of the request itself, or the set whose
    /// part it writes off ([`SetRow`]).
    pub fn row_goods(&self) -> Result<RowGoods> {
        Ok(match self.attr::<SetRow>()? {
            Some(set) => RowGoods {
                item: set.item,
                qty: set.qty,
                line: set.line,
            },
            None => RowGoods {
                item: self.item,
                qty: self.qty,
                line: self.line_no,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn request() -> CostingRequest {
        CostingRequest::of_register(
            "stock",
            super::super::Loc::default(),
            Id::new(),
            Qty::from_int(4),
            "902",
            "281",
        )
        .line(3)
    }

    #[test]
    fn a_plain_request_is_its_own_row() {
        let goods = request().row_goods().unwrap();
        assert_eq!((goods.qty, goods.line), (Qty::from_int(4), 3));
    }

    #[test]
    fn a_part_belongs_to_the_row_of_its_set() {
        let set = SetRow {
            item: Id::new(),
            qty: Qty::from_int(1),
            line: 1,
        };
        let goods = request().with(&set).row_goods().unwrap();
        assert_eq!((goods.qty, goods.line), (Qty::from_int(1), 1));
    }

    #[test]
    fn a_damaged_mark_is_an_error() {
        let mut r = request();
        r.attrs = Some(json!({"setRow": "x"}));
        assert!(r.row_goods().is_err());
    }
}
