//! Regulated reports in the OpenRPC document: every form the modules register becomes a component
//! `regform:<code>` (`api.schema {ref: "regform:J0200126"}`), which `api.search` finds as
//! `REGFORM`. The engine does not know this crate, so the composition root calls [`register_api`]
//! after the modules.
//!
//! A schema tells an agent what it needs to build the form: the extra `params` of the request (the
//! community of a local tax declaration…), the lines the module describes (`values`: the XSD tag
//! with its place and label, see [`titles`]) and, in `x-form`, the module, the norm, the periods,
//! the annexes and the methods to call. The lines of an annex are a component of their own,
//! `regform:<code>.<annex>`, which the form refers to.

use std::collections::{HashMap, HashSet};

use engine::app::CoreBuilder;
use engine::platform::api::openrpc::extensions::Ext;
use engine::platform::api::openrpc::{RegformSchema, bodies};
use kernel::{Period, TaxPeriodKind};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::document::FieldSpec;
use crate::package::FormPackage;
use crate::registry::RegForms;
use crate::schemas;

/// How the titles of `values` and `annexes` name a line, in the words of the response.
const LINE_NAME_RULE: &str = "назва рядка — біля його першої графи, далі лише місце (гр. — графа)";

/// A JSON Schema of an object, as far as a form needs it.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct ObjectSchema<'a> {
    #[serde(rename = "type")]
    kind: ObjectKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    properties: Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    required: Option<Vec<&'a str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    additional_properties: Option<Value>,
    #[serde(rename = "x-methods", skip_serializing_if = "Option::is_none")]
    methods: Option<[&'static str; 4]>,
    #[serde(rename = "x-form", skip_serializing_if = "Option::is_none")]
    form: Option<About<'a>>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
enum ObjectKind {
    #[default]
    Object,
}

/// What a form or an annex is (`x-form`); what it has not is left out.
#[derive(Serialize)]
#[serde(untagged)]
enum About<'a> {
    Form(AboutForm<'a>),
    Annex(AboutAnnex<'a>),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AboutForm<'a> {
    code: &'a str,
    module: &'a str,
    norm: &'a str,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    period_kinds: &'a [TaxPeriodKind],
    #[serde(skip_serializing_if = "Option::is_none")]
    valid_from: Option<Period>,
    #[serde(skip_serializing_if = "Option::is_none")]
    valid_to: Option<Period>,
    #[serde(skip_serializing_if = "Option::is_none")]
    per_document: Option<&'a str>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    annexes: &'a [String],
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    linked: &'a [String],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AboutAnnex<'a> {
    code: &'a str,
    module: &'a str,
    annex_of: &'a str,
}

/// The schema of one line: its title.
#[derive(Serialize)]
struct LineSchema {
    title: String,
}

/// A reference to a component of the document.
#[derive(Serialize)]
struct SchemaRef {
    #[serde(rename = "$ref")]
    to: String,
}

impl SchemaRef {
    fn of(component: &str) -> SchemaRef {
        SchemaRef {
            to: format!("#/components/schemas/{component}"),
        }
    }
}

/// The title of every described tag: the place on the form and the name («Рядок 1000, графа 3 —
/// Нематеріальні активи»).
///
/// A line with several graphs is named once, at its first graph, and the others give only the
/// place, shorter («Рядок 1000, гр. 4»): a form of notes has hundreds of cells, and the repeated
/// names doubled its schema. A line
/// whose cells have different names keeps every one of them, so a bare place always has exactly one
/// name to take, in whatever order the reader holds the tags.
fn titles(specs: &[FieldSpec]) -> Vec<String> {
    let mut names: HashMap<&str, HashSet<&str>> = HashMap::new();
    for f in specs {
        if let Some(line) = f.line() {
            names.entry(line).or_default().insert(&f.label);
        }
    }

    let mut named: HashSet<&str> = HashSet::new();
    specs
        .iter()
        .map(|f| {
            let place = capitalized(&f.place_text());
            let repeats = f
                .line()
                .is_some_and(|line| names[line].len() == 1 && !named.insert(line));

            if repeats {
                place.replace(", графа ", ", гр. ")
            } else {
                format!("{place} — {}", f.label)
            }
        })
        .collect()
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next();
    first
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(chars)
        .collect()
}

/// The lines a module describes, as the properties of `values`.
fn lines(specs: &[FieldSpec]) -> Map<String, Value> {
    specs
        .iter()
        .zip(titles(specs))
        .map(|(f, title)| (f.tag.clone(), json!(LineSchema { title })))
        .collect()
}

/// The values of one document of the package (the main form or an annex).
fn values<'a>(code: &str, specs: &[FieldSpec]) -> ObjectSchema<'a> {
    let title = schemas::embedded(code)
        .map(|e| e.title.to_string())
        // saturate: a form without an embedded schema has no title (the list shows the code)
        .unwrap_or_default();
    ObjectSchema {
        title: Some(format!("{code} {title}").trim().to_string()),
        description: Some("Значення полів за тегами XSD".into()),
        properties: lines(specs),
        additional_properties: Some(json!(SchemaRef::of("RegformFieldValue"))),
        ..ObjectSchema::default()
    }
}

/// The methods that read, show and export a form with its annexes.
const METHODS: [&str; 4] = [
    "regforms.values.get",
    "regforms.preview",
    "regforms.export",
    "regforms.submission.list",
];

/// The schemas of the annexes of a registered form by their codes: the `values` of each.
fn annexes(p: &FormPackage, module: &str) -> Vec<(String, Value)> {
    p.annexes
        .iter()
        .map(|code| {
            let schema = ObjectSchema {
                methods: Some(METHODS),
                form: Some(About::Annex(AboutAnnex {
                    code,
                    module,
                    annex_of: &p.code,
                })),
                ..values(code, p.specs(code))
            };
            (code.clone(), json!(schema))
        })
        .collect()
}

/// The extra params of the request of a form; `None` — it has none.
fn params(p: &FormPackage) -> Option<Value> {
    let fields: Map<String, Value> = p
        .params
        .iter()
        .map(|f| (f.name.clone(), bodies::field(f)))
        .collect();
    let required = p.params.iter().filter(|f| f.required);
    (!fields.is_empty()).then(|| {
        json!(ObjectSchema {
            properties: fields,
            required: Some(required.map(|f| f.name.as_str()).collect()),
            additional_properties: Some(true.into()),
            ..ObjectSchema::default()
        })
    })
}

/// The references of a form to the schemas of its annexes; `None` — it has none.
fn annex_refs(p: &FormPackage) -> Option<Value> {
    let refs: Map<String, Value> = p
        .annexes
        .iter()
        .map(|code| {
            let key = RegformSchema::annex_key(&p.code, code);
            (code.clone(), json!(SchemaRef::of(&key)))
        })
        .collect();
    (!refs.is_empty()).then(|| {
        json!(ObjectSchema {
            description: Some(format!(
                "Додатки: поля кожного — api.schema {{ref: \"regform:{}.<додаток>\"}}",
                p.code
            )),
            properties: refs,
            ..ObjectSchema::default()
        })
    })
}

/// The schema `regform:<code>` of a registered form.
fn schema(p: &FormPackage, module: &str) -> Value {
    let parts = [
        ("params", params(p)),
        ("values", Some(json!(values(&p.code, p.specs(&p.code))))),
        ("annexes", annex_refs(p)),
    ];
    let properties = parts
        .into_iter()
        .filter_map(|(key, part)| Some((key.to_string(), part?)))
        .collect();
    json!(ObjectSchema {
        title: Some(format!("{} — {}", p.code, p.title)),
        description: Some(format!(
            "Форма звітності: значення — regforms.values.get {{form: \"{}\", org, period}}, перегляд XML і помилок — regforms.preview, подання — regforms.export; params — додаткові параметри запиту; {LINE_NAME_RULE}",
            p.code
        )),
        properties,
        methods: Some(METHODS),
        form: Some(About::Form(about(p, module))),
        ..ObjectSchema::default()
    })
}

fn about<'a>(p: &'a FormPackage, module: &'a str) -> AboutForm<'a> {
    AboutForm {
        code: &p.code,
        module,
        norm: &p.norm,
        period_kinds: &p.period_kinds,
        valid_from: p.valid_from,
        valid_to: p.valid_to,
        per_document: p.per_document.as_deref(),
        annexes: &p.annexes,
        linked: &p.linked,
    }
}

/// Registers every form of the application being built in its [`engine::platform::api::openrpc::ApiCatalog`] (call after the
/// modules).
pub fn register_api(c: &mut CoreBuilder<'_>) {
    let forms: Vec<RegformSchema> = c
        .view()
        .contributions::<RegForms>()
        .iter()
        .map(|c| {
            let (f, module) = (c.item(), c.module().as_str());
            RegformSchema {
                code: f.package.code.clone(),
                title: f.package.title.clone(),
                module: module.to_string(),
                schema: schema(&f.package, module),
                annexes: annexes(&f.package, module),
            }
        })
        .collect();
    // `shown` of a target `REGFORM` of the interface: the rule of `regforms.form.list`
    c.regform_filing(crate::usecases::form_list::filing);
    let catalog = c.api_catalog();
    for form in forms {
        catalog.regform(form);
    }
}

/// The JSON Schema of the `params` of `regforms.values.get`, `regforms.preview`, `regforms.export`:
/// the request params of the form, published per form as `regform:<code>`.
pub struct FormParams;

impl engine::usecase::SchemaByMetadata for FormParams {
    const WHY: &'static str =
        "параметри запиту своєї форми за її метаданими, схема тіла — regform:<код>";
}

impl schemars::JsonSchema for FormParams {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "RegformParams".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "object",
            "title": "Параметри форми",
            "description": "Параметри запиту форми за її описом: api.schema {ref: \"regform:<form>\"}",
            (Ext::BodyRef.key()): "regform:{form}",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_named_at_its_first_graph() {
        let specs = [
            FieldSpec::new("R1000G3", "1000", "Активи").graph("3"),
            FieldSpec::new("R1005G3", "1005", "Інвестиції").graph("3"),
            FieldSpec::new("R1000G4", "1000", "Активи").graph("4"),
        ];

        assert_eq!(
            titles(&specs),
            [
                "Рядок 1000, графа 3 — Активи",
                "Рядок 1005, графа 3 — Інвестиції",
                "Рядок 1000, гр. 4",
            ]
        );
    }

    #[test]
    fn a_line_with_different_names_keeps_each_of_them() {
        let specs = [
            FieldSpec::new("A300_1", "300", "Усього: кількість").graph("1"),
            FieldSpec::new("A300_2", "300", "Усього: сума").graph("2"),
            FieldSpec::new("A300_3", "300", "Усього: кількість").graph("3"),
        ];

        assert_eq!(
            titles(&specs),
            [
                "Рядок 300, графа 1 — Усього: кількість",
                "Рядок 300, графа 2 — Усього: сума",
                "Рядок 300, графа 3 — Усього: кількість",
            ]
        );
    }

    #[test]
    fn a_column_of_a_table_always_has_its_name() {
        let specs = [
            FieldSpec::column("T1RXXXXG2", "2", "Назва"),
            FieldSpec::column("T2RXXXXG2", "2", "Назва"),
        ];

        assert!(titles(&specs).iter().all(|t| t.ends_with(" — Назва")));
    }
}
