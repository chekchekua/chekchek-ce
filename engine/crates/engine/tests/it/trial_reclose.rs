//! Trial re-closing of a stale closed month (`engine::closing::trial`, `closing.trial.step`,
//! `closing.afterUpdate.step`): a new step version that writes the same rows gives a new mark, one
//! that writes other rows leaves the months closed with the difference, and a change by the
//! accountant stays attributed to the accountant, with its cause named.
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};

use engine::prelude::*;
use engine::testing::TestApp;
use serde_json::{Value, json};

/// A closing step whose version and amount the test sets, to simulate a release that changes the
/// version of a step, with or without a change of what it writes.
struct VersionedStep {
    version: Arc<AtomicU32>,
    amount: Arc<AtomicI64>,
    /// The month (1–12) the step stops with an error; 0: none.
    fails_in: Arc<AtomicU32>,
}

impl ClosingStep for VersionedStep {
    fn version(&self) -> u32 {
        self.version.load(Ordering::SeqCst)
    }
    fn code(&self) -> &str {
        "test_versioned"
    }
    fn label(&self) -> &str {
        "Тестовий крок із версією"
    }
    fn order(&self) -> u32 {
        44
    }
    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }
    fn posts_to(&self) -> &[&str] {
        &["92", "471"]
    }
    fn run(&self, _tx: &mut StepCtx<'_, '_>, _org: &Id, period: Period) -> Result<StepOutcome> {
        let mut out = StepOutcome::default();
        if period.month() == self.fails_in.load(Ordering::SeqCst) {
            return Err(Error::business(
                "Податки в документі «Нарахування НЗ-000001» застаріли",
            ));
        }
        let amount = Amount::from_int(self.amount.load(Ordering::SeqCst));
        out.movements
            .entry(GlEntry::new("92", "471", amount).content("Тестова проводка"));
        Ok(out)
    }
}

struct Setup {
    t: TestApp,
    org: Id,
    version: Arc<AtomicU32>,
    amount: Arc<AtomicI64>,
    fails_in: Arc<AtomicU32>,
}

/// January and February closed by version 1 of the step, 100,00 a month.
fn setup() -> Setup {
    let version = Arc::new(AtomicU32::new(1));
    let amount = Arc::new(AtomicI64::new(100));
    let fails_in = Arc::new(AtomicU32::new(0));
    let (v, a, f) = (version.clone(), amount.clone(), fails_in.clone());
    let mut t = TestApp::builder()
        .today(kernel::parse_date("2026-03-20").unwrap())
        .configure(move |m| {
            m.closing_step(VersionedStep {
                version: v.clone(),
                amount: a.clone(),
                fails_in: f.clone(),
            });
        })
        .build();
    let org = t.org("ТОВ «Версії»");
    for period in ["2026-01", "2026-02"] {
        let r = t.close_month(json!({"org": org, "period": period, "lock": false}));
        assert_eq!(r["closed"], true, "{r:#}");
    }
    Setup {
        t,
        org,
        version,
        amount,
        fails_in,
    }
}

fn statuses(t: &mut TestApp, org: Id) -> Vec<String> {
    t.ok("closing.month.list", json!({"org": org, "year": 2026}))["months"]
        .as_array()
        .unwrap()
        .iter()
        .take(2)
        .map(|m| m["status"].as_str().unwrap().to_string())
        .collect()
}

/// The closing documents of the months, in order.
fn documents(t: &mut TestApp, org: Id) -> Vec<Value> {
    t.ok("closing.month.list", json!({"org": org, "year": 2026}))["months"]
        .as_array()
        .unwrap()
        .iter()
        .take(2)
        .map(|m| m["docId"].clone())
        .collect()
}

/// The calls of `closing.afterUpdate.step` until `more: false`: `did` and `period` of each.
fn after_update(t: &mut TestApp, org: Id) -> Vec<(String, Value)> {
    steps_until_done(t, org, false)
}

/// [`after_update`]; `all`: as the seeding of a demo database calls it.
fn steps_until_done(t: &mut TestApp, org: Id, all: bool) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for _ in 0..20 {
        let r = t.ok("closing.afterUpdate.step", json!({"org": org, "all": all}));
        out.push((r["did"].as_str().unwrap().to_string(), r["period"].clone()));
        if r["more"] != true {
            return out;
        }
    }
    panic!("the chain does not end: {out:?}");
}

fn kept_records(t: &TestApp) -> i64 {
    t.read(|ctx| {
        Ok(ctx.test_conn().query_row(
            "SELECT COUNT(*) FROM pri_core_audit_entries WHERE entity = 'PERIOD' AND action = 'TRIAL_KEPT'",
            [],
            |r| r.get(0),
        )?)
    })
}

/// `closing.trial.step`: `did` and `period`.
fn trial(t: &mut TestApp, org: Id) -> (String, Value) {
    let s = t.ok("closing.trial.step", json!({"org": org}));
    (s["did"].as_str().unwrap().to_string(), s["period"].clone())
}

/// Whether an upgrade left the organization something to close again: what the refill of a demo
/// base asks before its next month.
fn pending(t: &TestApp, org: Id) -> bool {
    t.read(|ctx| engine::closing::after_update::pending(ctx, &org))
}

fn did(d: &str, p: Value) -> (String, Value) {
    (d.to_string(), p)
}

/// A release changes a step's version but not what it writes, so the closed months are marked
/// «потребують перезакриття», with that step named. The trial re-closes each of them as a dry run
/// within the call's transaction and finds its closing identical row for row. The month gets a new
/// mark: it stays closed rather than reopened, the closing documents are the same, and the journal
/// says «зміни не впливають на закриття».
#[test]
fn a_new_version_of_a_step_that_changes_nothing_gives_a_new_mark() {
    let Setup {
        mut t,
        org,
        version,
        ..
    } = setup();
    let docs = documents(&mut t, org);
    assert!(!pending(&t, org));
    version.store(2, Ordering::SeqCst);
    assert_eq!(statuses(&mut t, org), ["NEEDS_RECLOSE", "NEEDS_RECLOSE"]);
    assert!(pending(&t, org));
    let impact = t.ok("closing.impact.start", json!({"org": org, "months": 1}));
    let reason = &impact["months"][0]["reasons"][0];
    assert_eq!(reason["kind"], "STEP", "{impact:#}");
    assert_eq!(
        reason["text"],
        "Оновлення програми змінило розрахунок кроку «Тестовий крок із версією» (версія 1 → 2)"
    );
    assert_eq!(trial(&mut t, org), did("KEPT", json!("2026-01")));
    // The step after an update runs the trial too.
    assert_eq!(
        after_update(&mut t, org),
        [
            ("KEPT".to_string(), json!("2026-02")),
            ("NOTHING".to_string(), Value::Null)
        ]
    );
    assert_eq!(trial(&mut t, org), did("NOTHING", Value::Null));
    assert_eq!(statuses(&mut t, org), ["CLOSED", "CLOSED"]);
    assert!(!pending(&t, org));
    assert_eq!(documents(&mut t, org), docs);
    assert_eq!(kept_records(&t), 2);
    let impact = t.ok("closing.impact.start", json!({"org": org}));
    assert_eq!(impact["upToDate"], true, "{impact:#}");
}

/// What the closings wrote: the amount of the test step in each month, in kopecks.
fn amounts(t: &TestApp) -> Vec<i64> {
    t.read(|ctx| {
        let mut stmt = ctx.test_conn().prepare(
            "SELECT amount FROM led_core_gl_entries WHERE source = 'test_versioned' ORDER BY date",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

/// A release changes both a step's version and what it writes (100,00 → 150,00). The trial finds
/// that the program alone changed the closings. The months stay closed with their entries, say what
/// changed and by how much, and hold up nothing: March closes, by the new calculation. A second
/// trial of the same state does nothing. Only the seeding of a demo database closes them again.
#[test]
fn a_new_version_of_a_step_that_changes_the_rows_leaves_the_months_closed() {
    let Setup {
        mut t,
        org,
        version,
        amount,
        ..
    } = setup();
    amount.store(150, Ordering::SeqCst);
    version.store(2, Ordering::SeqCst);
    let before = closing_state(&t, org);
    let tried = t.ok("closing.trial.step", json!({"org": org}));
    assert_eq!(tried["did"], "DIFFERS", "{tried:#}");
    assert_eq!(tried["period"], "2026-01");
    assert_eq!(tried["program"], true);
    assert_eq!(tried["more"], true);
    assert_eq!(tried["causes"][0]["kind"], "STEP_VERSION");
    assert_eq!(tried["causes"][0]["from"], 1);
    assert_eq!(tried["causes"][0]["to"], 2);
    let r = t.ok("closing.afterUpdate.step", json!({"org": org}));
    assert_eq!(
        (&r["did"], &r["period"], &r["more"]),
        (&json!("LEFT"), &json!("2026-02"), &json!(true)),
        "{r:#}"
    );
    assert_eq!(
        after_update(&mut t, org),
        [("NOTHING".to_string(), Value::Null)]
    );
    assert_eq!(trial(&mut t, org), did("NOTHING", Value::Null));
    assert_eq!(closing_state(&t, org), before);
    let list = t.ok("closing.month.list", json!({"org": org, "year": 2026}));
    assert_eq!(list["counts"]["left"], 2, "{:#}", list["counts"]);
    assert_eq!(list["counts"]["needsReclose"], 0);
    for m in [0, 1] {
        let month = &list["months"][m];
        assert_eq!(month["left"], true, "{month:#}");
        assert_eq!(month["note"]["short"], "Закрито за попереднім розрахунком");
        let text = month["note"]["text"].as_str().unwrap();
        assert!(
            text.starts_with("Оновлення програми змінило розрахунок кроку «Тестовий крок із версією» (версія 1 → 2). ")
                && text.contains(
                    "«Тестовий крок із версією»: Дт 92 Кт 471 — 100,00, а було б 150,00 (+50,00)"
                ),
            "{text}"
        );
    }
    let r = t.close_month(json!({"org": org, "period": "2026-03", "lock": false}));
    assert_eq!(r["closed"], true, "{r:#}");
    assert_eq!(amounts(&t), [10000, 10000, 15000]);

    let steps = steps_until_done(&mut t, org, true);
    let did: Vec<&str> = steps.iter().map(|(d, _)| d.as_str()).collect();
    assert_eq!(
        did,
        [
            "REOPENED", "REOPENED", "REOPENED", "CLOSED", "CLOSED", "CLOSED"
        ],
        "{steps:?}"
    );
    assert_eq!(statuses(&mut t, org), ["CLOSED", "CLOSED"]);
    assert_eq!(amounts(&t), [15000, 15000, 15000]);
}

/// The accountant posts a back-dated expense into a closed January, and the trial finds its closing
/// changed by the accountant's data. The step after an update does nothing with it, and
/// the month keeps the named document as its cause.
#[test]
fn a_change_of_the_accountant_that_changes_the_closing_keeps_its_cause() {
    let Setup { mut t, org, .. } = setup();
    t.manual(org, "2026-01-20", &[("92", "631", "40")]);
    assert_eq!(statuses(&mut t, org), ["NEEDS_RECLOSE", "NEEDS_RECLOSE"]);
    let tried = t.ok("closing.trial.step", json!({"org": org}));
    assert_eq!(tried["did"], "DIFFERS", "{tried:#}");
    assert_eq!(tried["program"], false);
    assert_eq!(tried["causes"][0]["input"]["kind"], "DOCUMENT", "{tried:#}");
    assert_eq!(
        after_update(&mut t, org),
        [("NOTHING".to_string(), Value::Null)]
    );
    assert_eq!(statuses(&mut t, org), ["NEEDS_RECLOSE", "NEEDS_RECLOSE"]);
    let impact = t.ok("closing.impact.start", json!({"org": org, "months": 1}));
    let reason = &impact["months"][0]["reasons"][0];
    assert_eq!(reason["kind"], "INPUT", "{impact:#}");
    assert!(
        reason["text"]
            .as_str()
            .unwrap_or_default()
            .contains("проведено після закриття"),
        "{impact:#}"
    );
}

/// `checking` of January and February in `closing.month.list`, and its counts of the year:
/// `needsReclose` and `checking`.
fn checking(t: &mut TestApp, org: Id) -> (Vec<bool>, i64, i64) {
    let list = t.ok("closing.month.list", json!({"org": org, "year": 2026}));
    let months = list["months"]
        .as_array()
        .unwrap()
        .iter()
        .take(2)
        .map(|m| m["checking"] == true)
        .collect();
    let count = |code: &str| list["counts"][code].as_i64().unwrap_or(0);
    (months, count("needsReclose"), count("checking"))
}

/// After an update that changes the rows, a month says that the program checks it until its own
/// trial ends; then it asks for nothing. The trial tells the screens to read the months again.
#[test]
fn a_month_is_checked_by_the_program_until_its_trial_ends() {
    let Setup {
        mut t,
        org,
        version,
        amount,
        ..
    } = setup();
    assert_eq!(checking(&mut t, org), (vec![false, false], 0, 0));
    amount.store(150, Ordering::SeqCst);
    version.store(2, Ordering::SeqCst);
    assert_eq!(statuses(&mut t, org), ["NEEDS_RECLOSE", "NEEDS_RECLOSE"]);
    assert_eq!(checking(&mut t, org), (vec![true, true], 0, 2));
    assert_eq!(trial(&mut t, org), did("DIFFERS", json!("2026-01")));
    assert_eq!(checking(&mut t, org), (vec![false, true], 0, 1));
    // February holds the next month up until it is tried.
    let r = t.err(
        "closing.month.close",
        json!({"org": org, "period": "2026-03", "lock": false}),
    );
    assert!(r.message.contains("Лютий 2026"), "{}", r.message);
    assert_eq!(trial(&mut t, org), did("DIFFERS", json!("2026-02")));
    assert_eq!(checking(&mut t, org), (vec![false, false], 0, 0));
    // The next release: the months are to be tried again.
    version.store(3, Ordering::SeqCst);
    assert_eq!(checking(&mut t, org), (vec![true, true], 0, 2));
}

/// A change of the accountant is told at once, also when an update changed the month too.
#[test]
fn a_month_the_accountant_changed_is_not_said_to_be_checked() {
    let Setup {
        mut t,
        org,
        version,
        ..
    } = setup();
    version.store(2, Ordering::SeqCst);
    t.manual(org, "2026-02-20", &[("92", "631", "40")]);
    // January is the program's, February has the document of the accountant.
    assert_eq!(checking(&mut t, org), (vec![true, false], 1, 1));
}

/// The background leaves the months of a stopped closing plan alone, so they are not said to be
/// checked: nothing would ever end the check.
#[test]
fn a_month_under_a_closing_plan_is_not_said_to_be_checked() {
    let Setup {
        mut t,
        org,
        version,
        ..
    } = setup();
    version.store(2, Ordering::SeqCst);
    assert_eq!(checking(&mut t, org).0, [true, true]);
    engine::testing::unguarded(|| {
        t.conn.execute(
            "INSERT INTO sys_core_base_meta (key, value) VALUES (?1, ?2)",
            rusqlite::params![
                format!("closing.plan.{org}"),
                json!({"goal": "CLOSE", "period": "2026-02", "label": "Закрити місяць",
                       "total": 3, "done": 1})
                .to_string()
            ],
        )
    })
    .unwrap();
    assert_eq!(checking(&mut t, org), (vec![false, false], 2, 0));
}

/// The closing records, the closing entries and the lock date: what must stay as it was.
fn closing_state(t: &TestApp, org: Id) -> Vec<String> {
    t.read(|ctx| {
        let mut out: Vec<String> = Vec::new();
        for sql in [
            "SELECT period || state || ran_at || fingerprint || versions || steps || locked || snapshot
               FROM pri_core_closing_periods WHERE org_id = ?1 ORDER BY period",
            "SELECT id || date || dr_account || cr_account || amount FROM led_core_gl_entries
              WHERE source = 'test_versioned' AND org_id = ?1 ORDER BY id",
            "SELECT lock_date FROM pri_core_period_locks WHERE org_id = ?1",
        ] {
            let mut stmt = ctx.test_conn().prepare(sql)?;
            let rows = stmt.query_map([org], |r| r.get::<_, String>(0))?;
            out.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        Ok(out)
    })
}

fn notes(t: &mut TestApp, org: Id) -> Vec<Value> {
    t.ok("closing.month.list", json!({"org": org, "year": 2026}))["months"]
        .as_array()
        .unwrap()
        .iter()
        .take(2)
        .map(|m| m["note"].clone())
        .collect()
}

/// The closing of a month can no longer pass: an employee's card changed after the closing, which
/// is not an input of the month, so only the program seems to have changed. The month stays closed
/// exactly as it was, and the screen names the step and the document; the other month is judged by
/// itself. The next release tries the months again.
#[test]
fn a_month_whose_trial_fails_stays_closed_with_the_reason() {
    for (failing, other) in [(0, 1), (1, 0)] {
        let Setup {
            mut t,
            org,
            version,
            amount,
            fails_in,
        } = setup();
        amount.store(150, Ordering::SeqCst);
        version.store(2, Ordering::SeqCst);
        fails_in.store(failing + 1, Ordering::SeqCst);
        let before = closing_state(&t, org);
        assert_eq!(
            after_update(&mut t, org),
            [
                ("LEFT".to_string(), json!("2026-01")),
                ("LEFT".to_string(), json!("2026-02")),
                ("NOTHING".to_string(), Value::Null)
            ]
        );
        assert_eq!(closing_state(&t, org), before);
        // The check has ended, and the months ask for nothing.
        assert_eq!(checking(&mut t, org), (vec![false, false], 0, 0));
        let text = |t: &mut TestApp, month: u32| {
            let month = usize::try_from(month).unwrap();
            notes(t, org)[month]["text"].as_str().unwrap().to_string()
        };
        let reason = text(&mut t, failing);
        for part in [
            "Під час перевірки закрити місяць ще раз не вийшло",
            "«Тестовий крок із версією»",
            "Податки в документі «Нарахування НЗ-000001» застаріли",
            "лишається закритим",
        ] {
            assert!(reason.contains(part), "{part}: {reason}");
        }
        assert!(text(&mut t, other).contains("(+50,00)"));

        // The accountant removed the obstacle, and the next release tries the months again.
        fails_in.store(0, Ordering::SeqCst);
        version.store(3, Ordering::SeqCst);
        assert_eq!(after_update(&mut t, org).len(), 3);
        assert!(text(&mut t, failing).contains("(+50,00)"));
        assert_eq!(closing_state(&t, org), before);
    }
}

/// A chain that an earlier release began by itself has opened the months already: the step after an
/// update closes them again, although it begins no such chain itself.
#[test]
fn a_chain_of_an_earlier_release_goes_on_to_its_end() {
    let Setup {
        mut t,
        org,
        version,
        amount,
        ..
    } = setup();
    amount.store(150, Ordering::SeqCst);
    version.store(2, Ordering::SeqCst);
    let r = t.ok("closing.afterUpdate.step", json!({"org": org, "all": true}));
    assert_eq!(r["did"], "REOPENED", "{r:#}");
    let steps = after_update(&mut t, org);
    let did: Vec<&str> = steps.iter().map(|(d, _)| d.as_str()).collect();
    assert_eq!(did, ["REOPENED", "CLOSED", "CLOSED"], "{steps:?}");
    assert_eq!(statuses(&mut t, org), ["CLOSED", "CLOSED"]);
    assert_eq!(amounts(&t), [15000, 15000]);
}

/// The accountant may close again a month that an update left closed. The plan has that month alone:
/// the ones left before it are not to be closed first.
#[test]
fn a_left_month_is_closed_again_at_will() {
    let Setup {
        mut t,
        org,
        version,
        amount,
        ..
    } = setup();
    amount.store(150, Ordering::SeqCst);
    version.store(2, Ordering::SeqCst);
    assert_eq!(after_update(&mut t, org).len(), 3);
    let plan = t.ok(
        "closing.plan.get",
        json!({"org": org, "period": "2026-02", "goal": "CLOSE"}),
    );
    assert_eq!(plan["feasible"], true, "{plan:#}");
    let steps: Vec<(&str, &str)> = plan["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["kind"].as_str().unwrap(), s["period"].as_str().unwrap()))
        .collect();
    assert_eq!(
        steps,
        [("RECLOSE", "2026-02")],
        "January is not touched: {plan:#}"
    );
    assert_eq!(
        plan["text"],
        "Лютий 2026 лишено закритим після оновлення програми: його буде закрито ще раз за новим розрахунком."
    );
}

/// The data changed while a chain was closing the months again: the months that stay open say
/// that the program opened them after an update and what to do. A database in which 0.24.0 left the
/// months open says the same: the note is read from the journal of changes.
#[test]
fn a_month_the_program_opened_and_did_not_close_says_so() {
    let Setup {
        mut t,
        org,
        version,
        amount,
        fails_in,
    } = setup();
    amount.store(150, Ordering::SeqCst);
    version.store(2, Ordering::SeqCst);
    let r = t.ok("closing.afterUpdate.step", json!({"org": org, "all": true}));
    assert_eq!(r["did"], "REOPENED", "{r:#}");
    fails_in.store(1, Ordering::SeqCst);
    let did: Vec<String> = after_update(&mut t, org)
        .into_iter()
        .map(|(d, _)| d)
        .collect();
    assert_eq!(did, ["REOPENED", "FAILED"]);
    assert_eq!(statuses(&mut t, org), ["OPEN", "OPEN"]);
    for note in notes(&mut t, org) {
        assert_eq!(note["short"], "Відкрила програма", "{note:#}");
        let text = note["text"].as_str().unwrap();
        assert!(
            text.contains("після оновлення") && text.contains("січень 2026"),
            "{text}"
        );
    }
    // The accountant closes January: February still waits, and once closed it has no note.
    fails_in.store(0, Ordering::SeqCst);
    for (period, left) in [("2026-01", 1), ("2026-02", 0)] {
        let r = t.close_month(json!({"org": org, "period": period, "lock": false}));
        assert_eq!(r["closed"], true, "{r:#}");
        let open = notes(&mut t, org).iter().filter(|n| !n.is_null()).count();
        assert_eq!(open, left);
    }
}
