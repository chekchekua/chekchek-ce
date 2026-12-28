//! The attributes of the module's register movements that cannot be read are an error of what reads
//! them, not another meaning; an attribute that an older format did not write keeps its default.

use crate::common::*;
use module_sdk_ledger::prelude::*;
use pretty_assertions::assert_eq;

/// Rewrites the attributes of every movement of `register` past the guards of the ledger, as a
/// damaged file would have them.
fn set_attrs(f: &Fx, register: &str, attrs: &str) {
    let rows = module_sdk_ledger::testing::unguarded(|| {
        f.t.conn.execute(
            "UPDATE led_core_reg_movements SET attrs = ?1 WHERE register = ?2",
            [attrs, register],
        )
    })
    .unwrap();
    assert_eq!(rows, 1, "one movement of {register}");
}

fn schedule(
    f: &mut Fx,
    asset: Id,
) -> std::result::Result<Value, module_sdk_ledger::testing::RpcError> {
    f.t.call(
        "assets.depreciationSchedule.get",
        json!({"asset": asset, "date": "2026-02-28"}),
    )
}

/// The depreciation starts in the month after the commissioning (НП(С)БО 7 п. 29 абз. 3): with the
/// date unread, the schedule would start in another month.
#[test]
fn a_damaged_commissioning_date_is_an_error() {
    let mut f = fx();
    let asset = f.acquire("Сервер", json!({}), "36000", "2026-01-05", "2026-01-15");
    let rows = schedule(&mut f, asset).unwrap()["rows"].clone();
    assert_eq!(rows[0]["period"], "2026-02");

    set_attrs(&f, "assets.in_use", r#"{"commissionedOn": "січень"}"#);
    let err = schedule(&mut f, asset).expect_err("an unreadable date of commissioning");
    assert!(err.message.contains("commissionedOn"), "{}", err.message);
}

/// A movement of an older format has no date of its own: the asset was commissioned on the date of
/// the movement.
#[test]
fn a_commissioning_without_the_attribute_is_dated_by_its_movement() {
    let mut f = fx();
    let asset = f.acquire("Сервер", json!({}), "36000", "2026-01-05", "2026-01-15");
    let before = schedule(&mut f, asset).unwrap();
    set_attrs(&f, "assets.in_use", "{}");
    assert_eq!(schedule(&mut f, asset).unwrap(), before);
}

/// The refusal of a second suspension names the kind of the first one: with the kind unread, it
/// would name another.
#[test]
fn a_damaged_kind_of_suspension_is_an_error() {
    let mut f = fx();
    let asset = f.acquire("Сервер", json!({}), "36000", "2026-01-05", "2026-01-15");
    f.t.post_doc(
        "assets.state_change",
        f.org,
        "2026-02-10",
        json!({"kind": "CONSERVATION"}),
        json!({"assets": [{"asset": asset}]}),
    );

    for attrs in [r#"{"kind": 7}"#, "{}"] {
        set_attrs(&f, "assets.suspended", attrs);
        let err = schedule(&mut f, asset).expect_err("an unreadable kind of suspension");
        assert!(err.message.contains("kind"), "{attrs}: {}", err.message);
    }
}
