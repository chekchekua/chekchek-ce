//! Every call of the contract through the real host: a module written against `module-sdk` alone
//! asks for each reading and each command, and the use case behind it must accept the input that
//! the call carries. A test with a mock host cannot find a call whose input its method refuses.
//! The other tests pin what the contract declares and the host must not lose silently.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code: a failed step stops the test with its message; the rules guard \
              the production code"
)]

use module_host::testing::{TestApp, app, builder};
use module_sdk::decl::{
    AnalyticTypeDecl, AnalyticValues, CatalogDecl, EnumValue, FieldDecl, FieldKind, HelpPage,
    MethodDecl, Place, RegisterDecl, ReportDecl, SectionDecl,
};
use module_sdk::host::{
    ById, CatalogList, CommandCall, CostObjectHours, DraftDocument, Host, RateOnDate, ReadCall,
    ReadHost, RegisterRead, RegisterWrite, SaveItem,
};
use module_sdk::registrar::{
    CommandMethod, ExtensionModule, ModuleManifest, ReportHandler, params,
};
use module_sdk::report::{ColumnKind, ReportColumn, ReportTable};
use module_sdk::{ExtensionRegistrar, Id, NaiveDate, SdkError, SdkRequirement};
use serde::Deserialize;
use serde_json::{Map, Value, json};

fn field(code: &str, label: &str, kind: FieldKind, required: bool) -> FieldDecl {
    FieldDecl {
        code: code.parse().unwrap(),
        label: label.to_string(),
        kind,
        required,
    }
}

/// `caller.call.run {wire}`: runs the call given as its wire form (`{"call": …, "params": …}`) and
/// answers with what the host said: the answer, or the refusal as the module sees it.
struct RunCall;

#[derive(Deserialize)]
struct Wire {
    wire: String,
    command: bool,
}

impl CommandMethod for RunCall {
    fn call(&self, host: &mut dyn Host, p: Value) -> Result<Value, SdkError> {
        let p: Wire = params(&p)?;
        let answer = if p.command {
            host.command(serde_json::from_str(&p.wire)?)
        } else {
            host.read(serde_json::from_str(&p.wire)?)
        };
        Ok(match answer {
            Ok(v) => json!({"answer": v}),
            Err(e) => json!({"refused": format!("{e:?}")}),
        })
    }
}

/// A report with a message above its table and no row.
struct WithNotice;

impl ReportHandler for WithNotice {
    fn run(&self, _host: &mut dyn ReadHost, _p: &Value) -> Result<ReportTable, SdkError> {
        Ok(ReportTable {
            title: "Звіт з повідомленням".to_string(),
            subtitle: String::new(),
            columns: vec![ReportColumn {
                key: "object".to_string(),
                label: "Об'єкт".to_string(),
                kind: ColumnKind::String,
            }],
            rows: Vec::new(),
            totals: Map::new(),
            notices: vec!["Немає ставок за період".to_string()],
        })
    }
}

/// The module of these tests. `flagged`: it also declares an analytic type over its catalog that
/// may be a cost object.
struct Caller {
    code: &'static str,
    flagged: bool,
}

static CALLER: Caller = Caller {
    code: "caller",
    flagged: false,
};

impl ExtensionModule for Caller {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            code: self.code.parse().unwrap(),
            label: format!("Перевірка {}", self.code),
            summary: "Виклики контракту".to_string(),
            version: "0.1.0".to_string(),
            sdk: SdkRequirement::parse("2.x").unwrap(),
        }
    }

    fn register(&self, r: &mut ExtensionRegistrar) {
        let own = |name: &str| format!("{}.{name}", self.code);
        r.section(SectionDecl {
            code: own("main").parse().unwrap(),
            label: "Перевірка викликів".to_string(),
            order: 950,
        });
        r.catalog(CatalogDecl {
            code: own("role").parse().unwrap(),
            label: "Роль".to_string(),
            label_plural: "Ролі".to_string(),
            hierarchical: false,
            org_scoped: false,
            fields: vec![field("note", "Примітка", FieldKind::String, false)],
            place: None,
        });
        r.register(RegisterDecl {
            code: own("rates").parse().unwrap(),
            label: "Ставки".to_string(),
            periodic: true,
            dimensions: vec![field(
                "role",
                "Роль",
                FieldKind::Ref {
                    catalog: own("role"),
                },
                true,
            )],
            resources: vec![
                field("amount", "Ставка", FieldKind::Amount, false),
                field("until", "Діє до", FieldKind::Date, false),
                field(
                    "unit",
                    "За що",
                    FieldKind::Enum {
                        values: vec![EnumValue {
                            code: "HOUR".parse().unwrap(),
                            label: "за годину".to_string(),
                        }],
                    },
                    false,
                ),
            ],
        });
        r.register(RegisterDecl {
            code: own("grade").parse().unwrap(),
            label: "Розряди".to_string(),
            periodic: false,
            dimensions: vec![field(
                "role",
                "Роль",
                FieldKind::Ref {
                    catalog: own("role"),
                },
                true,
            )],
            resources: vec![field("amount", "Надбавка", FieldKind::Amount, false)],
        });
        if self.flagged {
            r.analytic_type(AnalyticTypeDecl {
                code: own("person").parse().unwrap(),
                label: "Роль працівника".to_string(),
                values: AnalyticValues::Catalog {
                    catalog: own("role").parse().unwrap(),
                },
                cost_object: true,
                hierarchy: true,
                place: None,
            });
        }
        r.report(
            ReportDecl {
                code: own("notice").parse().unwrap(),
                label: "Звіт з повідомленням".to_string(),
                params: Vec::new(),
                // a report outside the menu gives nobody the right to open it: the build refuses it
                place: Some(Place {
                    section: own("main"),
                    order: 10,
                }),
            },
            WithNotice,
        );
        r.command(
            MethodDecl {
                name: own("call.run").parse().unwrap(),
                label: "Виклик контракту".to_string(),
                params: vec![
                    field("wire", "Виклик", FieldKind::Text, true),
                    field("command", "Команда", FieldKind::Bool, true),
                ],
            },
            RunCall,
        );
        r.help_page(HelpPage {
            slug: "caller".parse().unwrap(),
            title: "Перевірка викликів".to_string(),
            markdown: "# Перевірка\n\n## Як перевірити результат\n\n—\n\n## Обмеження\n\n—\n"
                .to_string(),
        });
    }
}

fn read(t: &mut TestApp, call: &ReadCall) -> Value {
    run(t, false, serde_json::to_string(call).unwrap())
}

fn command(t: &mut TestApp, call: &CommandCall) -> Value {
    run(t, true, serde_json::to_string(call).unwrap())
}

fn run(t: &mut TestApp, command: bool, wire: String) -> Value {
    t.ok("caller.call.run", json!({"wire": wire, "command": command}))
}

fn object(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

/// What the answer of each reading call must hold. The match names every variant and has no `_`:
/// a call added to the contract does not compile here until it has its answer, and then its
/// example stands in [`every_reading_call_is_served_by_the_core`].
fn answers_reading(call: &ReadCall, answer: &Value) -> bool {
    match call {
        ReadCall::LedgerQuery(_) => answer["rows"] == json!([["100.00"]]),
        ReadCall::CatalogList(_) => answer["items"][0]["name"] == "Аналітик",
        ReadCall::CatalogGet(by) => answer["id"] == json!(by.id) && answer["name"] == "Аналітик",
        ReadCall::DocumentGet(by) => answer["id"] == json!(by.id),
        ReadCall::Rate(_) => answer.to_string().contains("42.1234"),
        // This build has no «Кадри», the owner of the method: the call is refused.
        ReadCall::CostObjectHours(_) => answer.is_null(),
        ReadCall::RegisterRead(_) => answer[0]["resources"]["amount"] == "100.00",
    }
}

/// The same for the writing calls ([`every_writing_call_is_served_by_the_core`]).
fn answers_writing(call: &CommandCall, answer: &Value) -> bool {
    match call {
        CommandCall::DraftDocument(_) => answer["status"] == "DRAFT",
        CommandCall::SaveItem(_) => answer["name"] == "Тестувальник",
        CommandCall::RegisterWrite(_) => answer["written"] == true,
    }
}

fn rate_of(role: Id) -> RegisterWrite {
    RegisterWrite {
        register: "caller.rates".parse().unwrap(),
        date: NaiveDate::from_ymd_opt(2026, 1, 1),
        dimensions: object(json!({"role": role})),
        resources: object(json!({"amount": "100"})),
    }
}

/// The input of every reading call is accepted by the use case behind it, and the answer holds
/// what the call asked for.
#[test]
fn every_reading_call_is_served_by_the_core() {
    let mut t = app(&CALLER);
    let org = t.org("ТОВ «Виклики»");
    let doc = t.manual(org, "2026-01-20", &[("23", "631", "100")]);
    let role = t.catalog("caller.role", "Аналітик", json!({}));
    t.set_rate("USD", "2026-01-20", "42.1234");
    command(&mut t, &CommandCall::RegisterWrite(rate_of(role)));
    let january = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();

    let calls = [
        ReadCall::LedgerQuery(
            serde_json::from_value(json!({
                "relation": "SIDES", "org": org, "from": "2026-01-01", "to": "2026-01-31",
                "filter": [{"col": "acc", "op": "EQ", "values": ["23"]}],
                "measures": [{"sum": "dr"}],
            }))
            .unwrap(),
        ),
        ReadCall::CatalogList(CatalogList {
            catalog: "caller.role".to_string(),
            org: None,
            subtype: None,
            search: Some("Анал".to_string()),
            limit: Some(5),
        }),
        ReadCall::CatalogGet(ById { id: role }),
        ReadCall::DocumentGet(ById { id: doc }),
        ReadCall::Rate(RateOnDate {
            currency: "USD".to_string(),
            date: january(20),
        }),
        ReadCall::CostObjectHours(CostObjectHours {
            org,
            from: january(1),
            to: january(31),
            worked: false,
        }),
        ReadCall::RegisterRead(RegisterRead {
            register: "caller.rates".parse().unwrap(),
            on: Some(january(31)),
            dimensions: object(json!({"role": role})),
        }),
    ];

    let mut wrong = Vec::new();
    for call in calls {
        let said = read(&mut t, &call);
        if !answers_reading(&call, &said["answer"]) {
            wrong.push(format!("{call:?}: {said}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The same for the writing calls: the input is accepted and the write is done.
#[test]
fn every_writing_call_is_served_by_the_core() {
    let mut t = app(&CALLER);
    let org = t.org("ТОВ «Виклики»");
    let role = t.catalog("caller.role", "Аналітик", json!({}));

    let calls = [
        CommandCall::DraftDocument(DraftDocument {
            doc: object(json!({
                "type": "manual_operation", "org": org, "date": "2026-01-21", "header": {},
                "tables": {"entries": [{"dr": "23", "cr": "631", "amount": "5"}]},
            })),
        }),
        CommandCall::SaveItem(SaveItem {
            catalog: "caller.role".parse().unwrap(),
            item: object(json!({"name": "Тестувальник", "data": {}})),
        }),
        CommandCall::RegisterWrite(rate_of(role)),
    ];

    let mut wrong = Vec::new();
    for call in calls {
        let said = command(&mut t, &call);
        if !answers_writing(&call, &said["answer"]) {
            wrong.push(format!("{call:?}: {said}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The contract publishes `ReportTable::notices` («messages shown above the table»), so a report
/// that gives one is shown.
#[test]
fn a_report_with_a_notice_is_shown() {
    let mut t = app(&CALLER);
    let r = t.ok("report.run", json!({"code": "caller.notice", "params": {}}));
    let note = &r["notices"][0];
    assert_eq!(note["code"], "engine.module_report_note", "{r:#}");
    assert_eq!(
        note["message"], "Модуль «Перевірка caller»: Немає ставок за період",
        "{r:#}"
    );
}

/// A cost object or a hierarchy needs an own list of values. The host does not lose the flags of a
/// type over a catalog silently: the build names the declaration.
#[test]
fn a_flag_that_a_type_over_a_catalog_cannot_have_is_a_finding_of_the_build() {
    static FLAGGED: Caller = Caller {
        code: "caller",
        flagged: true,
    };
    let e = builder(&[&FLAGGED]).build_error();
    for said in ["caller.person", "cost_object", "hierarchy"] {
        assert!(e.contains(said), "the build does not say «{said}»: {e}");
    }
}

/// A value that does not fit the declared kind of its field is refused, as the parameters of a
/// method are, and every error is named at once.
#[test]
fn a_register_takes_only_values_of_the_declared_kinds() {
    let mut t = app(&CALLER);
    let role = t.catalog("caller.role", "Аналітик", json!({}));

    let mut taken = Vec::new();
    for (dimensions, resources, path) in [
        (
            json!({"role": role}),
            json!({"amount": "abc"}),
            "resources.amount",
        ),
        (
            json!({"role": role}),
            json!({"until": "31.02.2026"}),
            "resources.until",
        ),
        (
            json!({"role": role}),
            json!({"unit": "DAY"}),
            "resources.unit",
        ),
        (
            json!({"role": role}),
            json!({"price": "1.00"}),
            "resources.price",
        ),
        (
            json!({"role": "не посилання"}),
            json!({"amount": "1.00"}),
            "dimensions.role",
        ),
        (json!({}), json!({"amount": "1.00"}), "dimensions.role"),
    ] {
        let write = CommandCall::RegisterWrite(RegisterWrite {
            dimensions: object(dimensions),
            resources: object(resources),
            ..rate_of(role)
        });
        let said = command(&mut t, &write);
        if !said["refused"].as_str().is_some_and(|r| r.contains(path)) {
            taken.push(format!("{path}: {said}"));
        }
    }
    assert!(taken.is_empty(), "stored malformed values: {taken:#?}");
}

/// A reading by a dimension gives the records of its value alone, and a value of another kind is
/// refused rather than answered with an empty list.
#[test]
fn a_register_is_read_by_the_values_of_its_dimensions() {
    let mut t = app(&CALLER);
    let analyst = t.catalog("caller.role", "Аналітик", json!({}));
    let tester = t.catalog("caller.role", "Тестувальник", json!({}));
    for role in [analyst, tester] {
        command(&mut t, &CommandCall::RegisterWrite(rate_of(role)));
    }
    let by = |dimensions: Value| {
        ReadCall::RegisterRead(RegisterRead {
            register: "caller.rates".parse().unwrap(),
            on: None,
            dimensions: object(dimensions),
        })
    };

    let all = read(&mut t, &by(json!({})));
    assert_eq!(all["answer"].as_array().unwrap().len(), 2, "{all:#}");
    let one = read(&mut t, &by(json!({"role": tester})));
    let one = one["answer"].as_array().unwrap();
    assert_eq!(one.len(), 1, "{one:#?}");
    assert_eq!(one[0]["dimensions"]["role"], json!(tester));

    for dimensions in [
        json!({"role": "Аналітик"}),
        json!({"role": null}),
        json!({"rank": "1"}),
    ] {
        let said = read(&mut t, &by(dimensions));
        assert!(said["refused"].is_string(), "{said:#}");
    }
}

/// A register without periods has no dates of records: a date is refused, not lost.
#[test]
fn a_register_without_periods_refuses_a_date() {
    let mut t = app(&CALLER);
    let role = t.catalog("caller.role", "Аналітик", json!({}));
    let write = |date| {
        CommandCall::RegisterWrite(RegisterWrite {
            register: "caller.grade".parse().unwrap(),
            date,
            dimensions: object(json!({"role": role})),
            resources: object(json!({"amount": "7"})),
        })
    };

    let said = command(&mut t, &write(NaiveDate::from_ymd_opt(2026, 1, 1)));
    assert!(
        said["refused"].as_str().unwrap().contains("date"),
        "{said:#}"
    );
    let said = command(&mut t, &write(None));
    assert_eq!(said["answer"]["written"], true, "{said:#}");
}
