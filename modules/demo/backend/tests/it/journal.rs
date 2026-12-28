//! The change journal of the module's methods (the audit constants of the use cases).

use mod_demo::DemoModule;
use mod_demo::usecases::DemoSeed;
use module_sdk_ledger::testing::TestApp;

/// The journal group of every method of the module (`None`: not journaled): seeding and the next
/// steps of a volume database are operations of «База». The title of the seeding in the journal is
/// covered by an accounting scenario.
#[test]
fn the_journal_groups_of_the_methods() {
    let t = TestApp::builder().module(DemoModule).build();
    for (method, kind) in [
        ("demo.seed", Some(module_sdk_ledger::audit::AuditKind::Base)),
        (
            "demo.extend",
            Some(module_sdk_ledger::audit::AuditKind::Base),
        ),
        ("demo.template.list", None),
    ] {
        let info = module_sdk_ledger::usecase::info(&t.app, method).unwrap();
        let journaled =
            !info.ext.read_only && info.ext.audit != module_sdk_ledger::usecase::AuditPolicy::Skip;
        assert_eq!(
            journaled.then(|| info.ext.kind(&t.app, method)),
            kind,
            "{method}"
        );
    }
}

/// The journal title of the seeding: every step of its task is the same line «Заповнено
/// демо-даними» (`params.job` ties them together), regardless of the unit it runs. The journal
/// itself is covered by an accounting scenario.
#[test]
fn the_seeding_has_one_title() {
    let t = TestApp::builder().module(DemoModule).build();
    let input =
        module_sdk_ledger::usecase::validate_job_input::<DemoSeed>(&t.app, serde_json::json!({}))
            .unwrap();
    let story = serde_json::json!({
        "spec": {"mode": "STORY", "template": "demo_trade", "year": 2025, "through": 12, "midYear": false},
        "session": null, "calendar": false, "done": 7, "months": 0
    });
    let volume = serde_json::json!({
        "spec": {"mode": "VOLUME", "template": "demo_trade", "volume": "SMOKE", "through": "2025-03", "months": null},
        "session": null, "calendar": true, "done": 40, "months": 1
    });
    for at in [story, volume] {
        let at = serde_json::from_value(at).unwrap();
        assert_eq!(
            module_sdk_ledger::usecase::Job::step_title(&DemoSeed, &input, &at).as_deref(),
            Some("Заповнено демо-даними")
        );
    }
}
