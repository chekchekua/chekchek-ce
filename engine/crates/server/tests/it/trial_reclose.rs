//! The background trial re-closing of the server (`server::trial_reclose`). While a database is
//! free, the server dry-runs a re-closing of its stale closed months, one month per call. An
//! accountant's write that enters the database queue meanwhile gets the write connection after one
//! look of the trial, not after the month, and without 1009 (counted in the looks made while it
//! waited, `engine::platform::writers::most_looks_waited`). The trial gives way (1009 `GAVE_WAY`)
//! without writing anything, and the loop returns when the database is free again and finds every
//! month current.

use std::time::{Duration, Instant};

use crate::build_app;
use rusqlite::Connection;
use serde_json::{Value, json};
use server::OriginPolicy;
use server::app_mode::open_state;
use server::paths::Layout;
use server::trial_reclose::{TrialConfig, start};

use super::app_client::{Client, call, rpc};

const PORT: u16 = 17381;

fn result(v: Value) -> Value {
    assert!(v.get("error").is_none(), "unexpected error: {v:#}");
    v["result"].clone()
}

/// Waits for `done` at most `limit`.
async fn wait_for(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < limit, "{what}: not in {limit:?}");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_write_during_the_background_trial_waits_for_a_step_and_the_trial_comes_back() {
    let dir = tempfile::Builder::new()
        .prefix("oblik-trial-reclose-")
        .tempdir()
        .expect("a data directory");
    let c = Client::new(
        open_state(
            build_app(None).expect("app"),
            Layout::new(dir.path()),
            None,
            OriginPolicy::own_origin(PORT),
            PORT,
        )
        .expect("app mode state"),
    );
    let created = result(
        rpc(
            &c,
            "infobase.create",
            json!({"serverPassword": crate::app_client::ADMIN_PASSWORD, "name": "Виробництво",
                   "template": "demo_production", "year": 2026}),
        )
        .await,
    );
    let id = created["id"].as_str().expect("id").to_string();

    // Bypassing the server, every closed month is made stale with an older version of a step (as if
    // a release had changed it), so the loop has months to try.
    let file = dir.path().join("bases").join(&id).join("oblik.db");
    let raw = Connection::open(&file).expect("a raw connection");
    let (org, months, last): (String, i64, String) = raw
        .query_row(
            "SELECT org_id, COUNT(*), MAX(period) FROM pri_core_closing_periods
              WHERE state = 'CLOSED' GROUP BY org_id ORDER BY 2 DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("closed months of the demo base");
    assert!(months >= 6, "{months} closed months");
    let months = u64::try_from(months).expect("a count");
    raw.execute(
        "UPDATE pri_core_closing_periods
            SET versions = json_set(versions, '$.close_income_expense', 0)
          WHERE org_id = ?1 AND state = 'CLOSED'",
        [&org],
    )
    .expect("an older version of the step");
    let (contract, counterparty): (String, String) = raw
        .query_row(
            "SELECT id, json_extract(data, '$.counterparty') FROM pri_core_catalog_items
              WHERE type = 'contract' AND org_id = ?1
                AND json_extract(data, '$.kind') = 'PURCHASE' LIMIT 1",
            [&org],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("a purchase contract");
    drop(raw);
    // The accountant's document is dated after the closed months, so it makes none of them stale.
    let last: engine::kernel::Period = last.parse().expect("a period");
    let date = last.next().first_day().to_string();

    let config = TrialConfig {
        idle: Duration::from_millis(300),
        tick: Duration::from_millis(20),
        pause: Duration::from_millis(20),
    };
    let looping = start(&c, config);
    let mut writes = 0;
    for round in 0..20 {
        // Waits until a trial of the loop is under way (or the loop has tried every month).
        wait_for("a trial", Duration::from_secs(120), || {
            let s = looping.stats();
            s.trying || s.kept >= months
        })
        .await;
        if looping.stats().kept >= months {
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
        let saved = call(
            &c,
            "doc.save",
            json!({"post": true, "doc": {"type": "manual_operation", "org": org, "date": date,
                "comment": format!("Запис під час пробного перезакриття, {round}"),
                "tables": {"entries": [{"dr": "92", "cr": "631", "amount": "10",
                    "crSub1": counterparty, "crSub2": contract}]}}}),
        )
        .await;
        assert_eq!(result(saved)["status"], "POSTED");
        writes += 1;
        // Two writes that met a trial under way are enough.
        if looping.stats().deferred >= 2 {
            break;
        }
    }
    let waited = engine::platform::writers::most_looks_waited(&file);
    eprintln!(
        "{writes} writes, the most looks of a trial one waited for {waited}; {:?}",
        looping.stats()
    );
    // A write waits for one look of the trial, not for the month (`engine::platform::trial`). This
    // is counted in the looks made while it waited, not in seconds: a loaded machine stretches the
    // instructions between two looks, not their count. The look that saw the write stopped the
    // trial; a trial that did not give way would look again and again.
    assert!(waited <= 1, "a write waited for {waited} looks of a trial");
    assert!(
        looping.stats().deferred >= 1,
        "no write met a trial under way: {:?}",
        looping.stats()
    );

    // With the database free again, the loop returns and tries every month to the end.
    wait_for("every month tried", Duration::from_secs(300), || {
        looping.stats().kept >= months
    })
    .await;
    looping.stop();
    let stopping = looping.clone();
    tokio::task::spawn_blocking(move || assert!(stopping.wait_ended(Duration::from_secs(60))))
        .await
        .expect("join");
    let s = looping.stats();
    assert_eq!((s.kept, s.differs), (months, 0), "{s:?}");
    let left = result(call(&c, "closing.trial.step", json!({"org": org})).await);
    assert_eq!(left["did"], "NOTHING", "{left:#}");
}

/// A month whose closing would change only because a release changed a step (`DIFFERS`,
/// `program: true`) is not closed again by the background: it stays as it was closed, with the
/// cause «зміна програми» that the trial kept, and the loop goes on to the other months. Each is
/// tried once: a write of the accountant into an open month begins no trial again.
#[tokio::test(flavor = "multi_thread")]
async fn a_month_the_program_changed_is_left_with_its_cause_and_nothing_is_closed_again() {
    let dir = tempfile::Builder::new()
        .prefix("oblik-trial-program-")
        .tempdir()
        .expect("a data directory");
    let c = Client::new(
        open_state(
            build_app(None).expect("app"),
            Layout::new(dir.path()),
            None,
            OriginPolicy::own_origin(PORT),
            PORT,
        )
        .expect("app mode state"),
    );
    let created = result(
        rpc(
            &c,
            "infobase.create",
            json!({"serverPassword": crate::app_client::ADMIN_PASSWORD, "name": "Виробництво",
                   "template": "demo_production", "year": 2026}),
        )
        .await,
    );
    let id = created["id"].as_str().expect("id").to_string();
    let file = dir.path().join("bases").join(&id).join("oblik.db");
    let raw = Connection::open(&file).expect("a raw connection");
    // Every closed month gets an older version of a step (as if a release had changed it), and one
    // entry of the closing document of the last one differs from what the step writes now. The dry
    // run of that month differs, and the program is the only cause: the closing of a month is no
    // input of the month itself. It is an input of the later months, so the entry is of the last
    // closed month: an entry of an earlier one would be a change of the data for the months after
    // it.
    let (org, doc, last): (String, String, String) = raw
        .query_row(
            "SELECT org_id, (SELECT doc_id FROM pri_core_closing_periods p
                     WHERE p.org_id = c.org_id AND p.state = 'CLOSED'
                     ORDER BY period DESC LIMIT 1),
                    MAX(period)
               FROM pri_core_closing_periods c WHERE state = 'CLOSED'
              GROUP BY org_id ORDER BY COUNT(*) DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("closed months of the demo base");
    raw.execute(
        "UPDATE pri_core_closing_periods
            SET versions = json_set(versions, '$.close_income_expense', 0)
          WHERE org_id = ?1 AND state = 'CLOSED'",
        [&org],
    )
    .expect("an older version of the step");
    let (entry, amount): (i64, i64) = raw
        .query_row(
            "SELECT id, amount FROM led_core_gl_entries WHERE recorder_id = ?1 ORDER BY id LIMIT 1",
            [&doc],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("an entry of the closing of the month");
    raw.execute(
        "UPDATE led_core_gl_entries SET amount = amount + 100 WHERE id = ?1",
        [entry],
    )
    .expect("an entry the step does not write now");
    let states = |raw: &Connection| -> Vec<(String, String)> {
        let mut st = raw
            .prepare(
                "SELECT period, state FROM pri_core_closing_periods WHERE org_id = ?1 ORDER BY 1",
            )
            .expect("the months");
        st.query_map([&org], |r| Ok((r.get(0)?, r.get(1)?)))
            .expect("the months")
            .collect::<Result<_, _>>()
            .expect("the months")
    };
    let before = states(&raw);
    let (contract, counterparty): (String, String) = raw
        .query_row(
            "SELECT id, json_extract(data, '$.counterparty') FROM pri_core_catalog_items
              WHERE type = 'contract' AND org_id = ?1
                AND json_extract(data, '$.kind') = 'PURCHASE' LIMIT 1",
            [&org],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("a purchase contract");
    drop(raw);
    // The totals follow the altered entry: a balance of an earlier month is counted back from
    // them, so totals that disagree with the entries would fail the closing of that month.
    result(rpc(&c, "infobase.derived.rebuild", json!({"id": id})).await);
    let last_period: engine::kernel::Period = last.parse().expect("a period");
    let date = last_period.next().first_day().to_string();

    let config = TrialConfig {
        idle: Duration::from_millis(300),
        tick: Duration::from_millis(20),
        pause: Duration::from_millis(20),
    };
    let looping = start(&c, config);
    let tried = || {
        let s = looping.stats();
        s.kept + s.differs
    };
    // A whole year of a production base is tried: each month has its own time, so a busy machine
    // makes the test long, and a loop that stands still fails it.
    let all = u64::try_from(before.len()).expect("a count");
    while tried() < all {
        let already = tried();
        let what = format!("a trial after {already} of {all} ({:?})", looping.stats());
        wait_for(&what, Duration::from_secs(120), || tried() > already).await;
    }
    let s = looping.stats();
    assert_eq!((s.kept, s.differs), (all - 1, 1), "{s:?}");

    // The cause is kept with the month: the program (the version of a step), not the accountant.
    let raw = Connection::open(&file).expect("a raw connection");
    let trial: String = raw
        .query_row(
            "SELECT trial FROM pri_core_closing_periods WHERE org_id = ?1 AND period = ?2",
            [&org, &last],
            |r| r.get(0),
        )
        .expect("the kept trial of the month");
    assert!(
        trial.contains("STEP_VERSION") && !trial.contains("INPUT_CHANGED"),
        "{trial}"
    );
    // Nothing is closed again: the months are unchanged, and the entry of the old closing is still
    // there.
    assert_eq!(states(&raw), before);
    let now: i64 = raw
        .query_row(
            "SELECT amount FROM led_core_gl_entries WHERE id = ?1",
            [entry],
            |r| r.get(0),
        )
        .expect("the entry of the old closing");
    assert_eq!(now, amount + 100, "the month was closed again");

    // An accountant's write does not wait for a re-closing: while it waits, the trial makes one
    // look at most (a count, not seconds). After it there is nothing to try, and still nothing is
    // closed again.
    let tried_before = tried();
    let saved = call(
        &c,
        "doc.save",
        json!({"post": true, "doc": {"type": "manual_operation", "org": org, "date": date,
            "comment": "Запис після пробного перезакриття, що лишило місяць бухгалтерові",
            "tables": {"entries": [{"dr": "92", "cr": "631", "amount": "10",
                "crSub1": counterparty, "crSub2": contract}]}}}),
    )
    .await;
    assert_eq!(result(saved)["status"], "POSTED");
    let waited = engine::platform::writers::most_looks_waited(&file);
    assert!(
        waited <= 1,
        "the write waited for {waited} looks of a trial"
    );
    let next = result(call(&c, "closing.trial.step", json!({"org": org})).await);
    assert_eq!(next["did"], "NOTHING", "{next:#}");
    assert_eq!(tried(), tried_before);
    looping.stop();
    let stopping = looping.clone();
    tokio::task::spawn_blocking(move || assert!(stopping.wait_ended(Duration::from_secs(60))))
        .await
        .expect("join");
    assert_eq!(states(&raw), before);
}
