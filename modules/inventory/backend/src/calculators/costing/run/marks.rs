//! Attributes of the movements of a costing pass: `{key: value}`, and where the goods of a transfer
//! went and came from (a warehouse of `stock`, or a place in another valued register).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{PROVISIONAL, TRANSFER_TO};

use crate::domain::costing::{Positions, StockKey, TRANSFER_FROM, Tag, issue_ref, place_of};

/// The attributes `{key: value}` of a movement.
pub(super) fn attr(key: &str, value: Value) -> Value {
    let mut a = Row::new();
    a.insert(key.to_string(), value);
    Value::Object(a)
}

/// The mark of a lot received from an issue with provisional units: each of its `qty` units carries
/// a share of their cost, and the issue is the source of the lot (`domain::costing::chain`). The
/// moment its chain ends is stamped when the rows are written ([`super::cover::stamp_until`]).
pub(super) fn product_tag(req: &StoredCostingRequest, qty: Qty) -> Result<Value> {
    let tag = Tag {
        source: issue_ref(req),
        positions: Positions::span(qty),
        whole: true,
        until: None,
    };
    let tags = serde_json::to_value(vec![tag])
        .map_err(|e| Error::internal(format!("«{PROVISIONAL}» продукції: {e}")))?;
    Ok(attr(PROVISIONAL, tags))
}

/// The place of a key in the attributes of a transfer: the warehouse of `stock` between two
/// warehouses, else the place of the valued register (`{"register", "location"}`).
fn place_attr(from: &StockKey, to: &StockKey, key: &StockKey) -> Value {
    if from.is_stock() && to.is_stock() {
        json!(key.location.values().first())
    } else {
        place_of(key)
    }
}

/// Attributes of a transfer's expense: where the goods went (a warehouse of `stock`, or a place in
/// another valued register).
pub(super) fn transfer_mark(from: &StockKey, to: &StockKey) -> Value {
    attr(TRANSFER_TO, place_attr(from, to, to))
}

/// Attributes of a transfer's receipt: where the goods came from.
pub(super) fn transfer_origin(from: &StockKey, to: &StockKey) -> Value {
    attr(TRANSFER_FROM, place_attr(from, to, from))
}
