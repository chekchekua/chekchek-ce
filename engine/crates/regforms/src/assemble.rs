//! Turns filled data into the files of a package: standard fields, numbering, file names,
//! `LINKED_DOCS` in both directions, serialization in XSD order, XSD validation of every generated
//! file and arithmetic controls. It is pure (no database), so every step is unit-tested.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Serialize;

use crate::checks::Scope;
use crate::document::{
    self, DocState, FieldSpec, FormData, Head, Issue, IssueSource, LinkedDoc, Severity, field_title,
};
use crate::package::{FillRequest, Filled, FormPackage};
use crate::xsd::Schema;
use crate::{autofill, cp1251, schemas, xml, xsd};

/// Role of a file in the package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema, engine::CodeEnum)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schemars(rename = "RegformRole")]
pub enum Role {
    #[value(code = "MAIN")]
    Main,
    #[value(code = "ANNEX")]
    Annex,
    /// A registered form filed together with the main one (financial statements with the profit
    /// tax return).
    #[value(code = "LINKED")]
    Linked,
}

/// A generated file.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformBuiltFile")]
pub struct BuiltFile {
    pub form: String,
    pub title: String,
    pub role: Role,
    pub file_name: String,
    pub c_doc_type: u32,
    pub c_doc_cnt: u32,
    pub state: DocState,
    /// The XML (Unicode text; the file is its windows-1251 encoding).
    pub xml: String,
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// Values of the fields after the standard ones were added.
    pub data: FormData,
    /// The type of every field of `data`: a code (`TEXT`, `INTEGER`) is shown as is, a sum (`KOP`,
    /// `INT_UAH`…) with thousands separators.
    // From the XSD and the module's overrides.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub field_types: BTreeMap<String, crate::values::FieldType>,
    /// The fields of `data` that are header details, each with its name.
    // The program fills them from the card and the request
    // ([`crate::blank::is_header_requisite`]); «Показники» shows them apart from the lines of the
    // official form.
    pub requisites: Vec<crate::blank::Requisite>,
}

/// Result of assembling: files (even when there are problems, for preview) and problems.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformAssembled")]
pub struct Assembled {
    pub files: Vec<BuiltFile>,
    pub issues: Vec<Issue>,
}

impl Assembled {
    /// Whether the package passed: files and no error among the issues.
    pub fn passed(&self) -> bool {
        !self.issues.iter().any(Issue::is_error) && !self.files.is_empty()
    }

    pub fn errors(&self) -> impl Iterator<Item = &Issue> {
        self.issues.iter().filter(|i| i.is_error())
    }
}

/// Numbering decided by the journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Numbering {
    /// `C_DOC_TYPE` of the documents of this package.
    pub c_doc_type: u32,
}

/// Validates generated XML text against the schema of `code`; violations become issues.
pub fn xsd_issues(code: &str, text: &str, specs: &[FieldSpec]) -> Vec<Issue> {
    xsd_issues_except(code, text, specs, &[])
}

/// As [`xsd_issues`], without the violations about the tags `explained`: a missing or invalid
/// field already reported in terms of its source (`organization.directorRnokpp` instead of «У
/// DECLARBODY бракує обов'язкового елемента HKBOS»).
fn xsd_issues_except(
    code: &str,
    text: &str,
    specs: &[FieldSpec],
    explained: &[&str],
) -> Vec<Issue> {
    let schema = match schemas::schema(code) {
        Ok(s) => s,
        Err(e) => return vec![Issue::error(IssueSource::Xsd, code, e.to_string())],
    };
    let doc = match xml::parse(text) {
        Ok(d) => d,
        Err(e) => return vec![Issue::error(IssueSource::Xsd, code, e.message)],
    };
    xsd::validate(&schema, &doc.root)
        .into_iter()
        .filter(|v| {
            let about = |t: &str| explained.contains(&t);
            !(about(&v.field) && v.kind == xsd::ViolationKind::Value
                || v.kind == xsd::ViolationKind::Missing && v.expected.iter().any(|e| about(e)))
        })
        .map(|v| {
            let spec = specs.iter().find(|s| s.tag == v.field);
            let mut i = Issue::error(IssueSource::Xsd, code, v.message.clone())
                .at(&v.field)
                .row(v.row.clone());
            if let Some(s) = spec {
                i.line = Some(s.issue_line());
                if let Some(rest) = v.message.strip_prefix(&format!("Поле {}", v.field)) {
                    i.message = format!("{}{rest}", field_title(&v.field, None, Some(s)));
                }
            }
            i
        })
        .collect()
}

/// A document of the package: its data and the package that describes it.
struct Doc<'a> {
    data: FormData,
    role: Role,
    package: &'a FormPackage,
    /// Index of the main document this one belongs to (for annexes of linked forms).
    parent: usize,
}

/// A document that has a schema: its standard fields are filled and its file can be named.
struct Typed<'a> {
    doc: Doc<'a>,
    schema: Arc<Schema>,
    /// The title of the form of the schema.
    title: &'static str,
    /// The tags the problems of the card already explain ([`xsd_issues_except`]).
    explained: Vec<&'static str>,
}

/// A document with its head and its file name.
struct Headed<'a> {
    typed: Typed<'a>,
    head: Head,
    file_name: String,
}

/// The problems of a package while it is assembled.
#[derive(Default)]
struct Problems {
    /// Reported in the order they are found; an error among them stops the building of the files.
    issues: Vec<Issue>,
    /// The errors of the data: they block the export, but the files are still built for preview
    /// («Стать невідома» of an individual in Д1).
    data_errors: Vec<Issue>,
}

impl Problems {
    /// A remark about the data: an error is a data error, anything else a warning.
    fn about_data(&mut self, issue: Issue) {
        if issue.is_error() {
            self.data_errors.push(issue);
        } else {
            self.issues.push(issue);
        }
    }

    fn stop(&self) -> bool {
        self.issues.iter().any(Issue::is_error)
    }

    /// The result when the files cannot be built.
    fn without_files(self) -> Assembled {
        Assembled {
            files: Vec::new(),
            issues: self.issues,
        }
    }
}

/// Assembles the package `pkg` from the filled data. `linked` is the filled data of the linked
/// registered forms (same request).
pub fn assemble(
    pkg: &FormPackage,
    req: &FillRequest,
    numbering: Numbering,
    software: Option<String>,
    filled: Filled,
    linked: Vec<(&FormPackage, Filled)>,
) -> Assembled {
    let mut problems = Problems::default();
    remarks_of_the_fill(pkg, &filled, &mut problems);
    for p in pkg.problems() {
        problems.issues.push(Issue::error(
            IssueSource::Data,
            &pkg.code,
            format!("Опис форми {} у модулі некоректний: {p}", pkg.code),
        ));
    }

    let docs = documents(pkg, filled, linked, &mut problems);
    unforeseen_forms(&docs, &mut problems.issues);
    if problems.stop() {
        return problems.without_files();
    }

    let mut card_issues = Vec::new();
    let mut typed = Vec::with_capacity(docs.len());
    for d in docs {
        let code = d.data.code.clone();
        match with_standard_fields(d, req, &mut problems.issues, &mut card_issues) {
            Ok(t) => typed.push(t),
            Err(e) => {
                problems
                    .issues
                    .push(Issue::error(IssueSource::Data, &code, e));
                return problems.without_files();
            }
        }
    }

    let heading = Heading {
        req,
        numbering,
        software,
    };
    let mut headed = heading.of_package(typed, &mut problems.issues);
    if problems.stop() {
        return problems.without_files();
    }
    link_documents(&mut headed);

    let files = headed
        .iter()
        .filter_map(|d| built_file(d, &mut problems.issues))
        .collect();
    let mut issues = problems.issues;
    issues.extend(card_issues);
    issues.extend(problems.data_errors);
    issues.extend(control_issues(&headed));

    // Stable order: errors first, by form as in the package.
    issues.sort_by_key(|i| i.severity == Severity::Warning);
    Assembled { files, issues }
}

/// The notices, the findings of the rules of integrity (with the rule code) and the errors that the
/// fill function of the main form returned.
fn remarks_of_the_fill(pkg: &FormPackage, filled: &Filled, problems: &mut Problems) {
    for n in &filled.notices {
        problems.about_data(Issue::notice(&pkg.code, n.clone()));
    }

    for f in &filled.findings {
        let (severity, source) = if f.blocks {
            (Severity::Error, IssueSource::Data)
        } else {
            (Severity::Warning, IssueSource::Check)
        };
        problems.about_data(Issue {
            code: Some(f.code.to_string()),
            ..Issue::of(severity, source, &pkg.code, f.message.clone())
        });
    }

    for (field, message) in &filled.errors {
        let issue = Issue::error(IssueSource::Data, &pkg.code, message.clone());
        problems.data_errors.push(if field.is_empty() {
            issue
        } else {
            issue.at(field)
        });
    }
}

/// The documents in file order: main, its annexes, then each linked form and its annexes.
fn documents<'a>(
    pkg: &'a FormPackage,
    filled: Filled,
    linked: Vec<(&'a FormPackage, Filled)>,
    problems: &mut Problems,
) -> Vec<Doc<'a>> {
    let mut docs = Vec::new();
    push_group(&mut docs, pkg, filled, Role::Main);
    for (package, form) in linked {
        for n in &form.notices {
            problems.about_data(Issue::notice(&package.code, n.clone()));
        }
        push_group(&mut docs, package, form, Role::Linked);
    }
    docs
}

fn push_group<'a>(docs: &mut Vec<Doc<'a>>, package: &'a FormPackage, f: Filled, role: Role) {
    let parent = docs.len();
    let mut main = f.main;
    if main.code.is_empty() {
        main.code = package.code.clone();
    }

    let doc = |data, role| Doc {
        data,
        role,
        package,
        parent,
    };
    docs.push(doc(main, role));
    for a in f.annexes {
        docs.push(doc(a, Role::Annex));
    }
}

/// The documents whose form the package does not describe: neither its main form nor an annex.
fn unforeseen_forms(docs: &[Doc<'_>], issues: &mut Vec<Issue>) {
    for d in docs {
        let foreseen = match d.role {
            Role::Main | Role::Linked => d.data.code == d.package.code,
            Role::Annex => d.package.annexes.iter().any(|a| a == &d.data.code),
        };
        if !foreseen {
            issues.push(Issue::error(
                IssueSource::Data,
                &d.data.code,
                format!(
                    "Модуль повернув документ форми {}, яку пакет {} не передбачає",
                    d.data.code, d.package.code
                ),
            ));
        }
    }
}

/// The document with its schema, the state mark checked and the standard fields filled from the
/// card. The problems of the signature details of the card go to `card_issues`: they are reported
/// with the XSD results, and the files are still built for preview.
/// An error is a form without a schema.
fn with_standard_fields<'a>(
    mut doc: Doc<'a>,
    req: &FillRequest,
    issues: &mut Vec<Issue>,
    card_issues: &mut Vec<Issue>,
) -> std::result::Result<Typed<'a>, String> {
    let schema = schemas::schema(&doc.data.code).map_err(|e| e.to_string())?;
    let title = schemas::embedded(&doc.data.code)
        .map(|e| e.title)
        .ok_or_else(|| format!("немає вбудованої XSD-схеми форми {}", doc.data.code))?;

    // An annex or a linked form without state marks follows the main document (J0312208 of the
    // clarifying J0302108, the financial statements J0901107 filed with a new or clarifying return:
    // the state is in the main form only).
    let marks = DocState::MARKS
        .iter()
        .any(|t| document::has_body_tag(&schema, t.name()));
    if (doc.role == Role::Main || marks)
        && let Some(p) = autofill::state_problem(&schema, req.state)
    {
        issues.push(Issue::error(IssueSource::Data, &doc.data.code, p));
    }

    let mut explained = Vec::new();
    if doc.package.auto_fill {
        let preset = autofill::preset_requisites(&doc.data);
        let per_document = doc.package.per_document.is_some();
        autofill::apply(&schema, &mut doc.data, req, per_document);
        let (found, tags) = autofill::card_issues(&schema, &preset, &req.taxpayer);
        // One problem of the card per package, not per form.
        for i in found {
            let seen = card_issues
                .iter()
                .any(|c| c.field == i.field && c.severity == i.severity);
            if !seen {
                card_issues.push(i);
            }
        }
        explained = tags;
    }

    Ok(Typed {
        doc,
        schema,
        title,
        explained,
    })
}

/// `C_DOC_CNT` of every document: as given, or its ordinal among the documents of the same form.
fn document_counts(docs: &[Typed<'_>]) -> Vec<u32> {
    docs.iter()
        .enumerate()
        .map(|(i, d)| match d.doc.data.doc_count {
            Some(n) => n,
            // Counted as `u32` (a package has few documents, so it never saturates).
            None => docs
                .iter()
                .take(i)
                .filter(|o| o.doc.data.code == d.doc.data.code)
                .fold(1u32, |n, _| n.saturating_add(1)),
        })
        .collect()
}

/// What the heads of all the documents of a package share.
struct Heading<'a> {
    req: &'a FillRequest,
    numbering: Numbering,
    software: Option<String>,
}

impl Heading<'_> {
    /// The documents with their heads and file names. A document whose head cannot be made is left
    /// out with an error, which stops the package.
    fn of_package<'d>(&self, docs: Vec<Typed<'d>>, issues: &mut Vec<Issue>) -> Vec<Headed<'d>> {
        let counts = document_counts(&docs);
        let stat_territory = crate::derzhstat::territory(&self.req.taxpayer.katottg);

        let mut headed = Vec::with_capacity(docs.len());
        for (typed, c_doc_cnt) in docs.into_iter().zip(counts) {
            let code = &typed.doc.data.code;
            // A DPS document takes `C_REG` and `C_RAJ` from the tax office, a Derzhstat report from
            // the organization's territory by КАТОТТГ.
            let region = match crate::schemas::format_of(code) {
                crate::XmlFormat::Dps => {
                    let office = &self.req.taxpayer.tax_office;
                    (office.c_reg, office.c_raj)
                }
                crate::XmlFormat::Derzhstat => match &stat_territory {
                    Ok(ter) => (ter.c_reg, ter.c_raj),
                    Err(m) => {
                        issues.push(
                            Issue::error(IssueSource::Data, code, m.clone())
                                .at("organization.katottg"),
                        );
                        continue;
                    }
                },
            };

            let head = self.head(typed.doc.package, c_doc_cnt, region);
            match head.file_name_text(&typed.schema) {
                Ok(file_name) => headed.push(Headed {
                    typed,
                    head,
                    file_name,
                }),
                Err(e) => issues.push(Issue::error(IssueSource::Data, code, e)),
            }
        }
        headed
    }

    fn head(&self, package: &FormPackage, c_doc_cnt: u32, (c_reg, c_raj): (u32, u32)) -> Head {
        let t = &self.req.taxpayer;
        Head {
            tin: t.tin.clone(),
            c_doc_type: self.numbering.c_doc_type,
            c_doc_cnt,
            c_reg,
            c_raj,
            period: self.req.period,
            c_sti_orig: t.tax_office.c_sti,
            // saturate: a package without its own head state takes the state the request asks for
            state: package.head_state.unwrap_or(self.req.state),
            linked: Vec::new(),
            d_fill: self.req.today,
            software: self.software.clone(),
        }
    }
}

/// Fills `LINKED_DOCS`: a main document names each of its annexes and (the package main) each
/// linked main (TYPE 1); an annex or a linked main names its main (TYPE 2).
fn link_documents(docs: &mut [Headed<'_>]) {
    const CHILD: u32 = 1;
    const PARENT: u32 = 2;
    let links: Vec<Vec<LinkedDoc>> = docs
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let targets: Vec<(&Headed<'_>, u32)> = match d.typed.doc.role {
                Role::Annex => docs
                    .get(d.typed.doc.parent)
                    .map(|main| (main, PARENT))
                    .into_iter()
                    .collect(),
                // A linked form refers to the package main first.
                Role::Linked => docs
                    .first()
                    .map(|main| (main, PARENT))
                    .into_iter()
                    .chain(children(docs, i).map(|c| (c, CHILD)))
                    .collect(),
                Role::Main => children(docs, i).map(|c| (c, CHILD)).collect(),
            };
            (1..)
                .zip(targets)
                .map(|(num, (target, link_type))| link_to(target, link_type, num))
                .collect()
        })
        .collect();

    for (d, linked) in docs.iter_mut().zip(links) {
        d.head.linked = linked;
    }
}

/// The documents that the main document at `main` names: its annexes, and for the main of the
/// package the linked forms too.
fn children<'d, 'a>(
    docs: &'d [Headed<'a>],
    main: usize,
) -> impl Iterator<Item = &'d Headed<'a>> + use<'d, 'a> {
    let of_package = docs
        .get(main)
        .is_some_and(|d| d.typed.doc.role == Role::Main);
    docs.iter()
        .enumerate()
        .filter(move |(j, d)| {
            let child = match d.typed.doc.role {
                Role::Annex => d.typed.doc.parent == main,
                Role::Linked => of_package,
                Role::Main => false,
            };
            *j != main && child
        })
        .map(|(_, d)| d)
}

fn link_to(target: &Headed<'_>, link_type: u32, num: u32) -> LinkedDoc {
    LinkedDoc {
        num,
        link_type,
        code: target.typed.doc.data.code.clone(),
        c_doc_type: target.head.c_doc_type,
        c_doc_cnt: target.head.c_doc_cnt,
        c_doc_stan: target.head.state.code(),
        file_name: target.file_name.clone(),
    }
}

/// The file of a document, checked by the requirements of the official form and by the schema
/// (`None` when the values cannot be written).
fn built_file(d: &Headed<'_>, issues: &mut Vec<Issue>) -> Option<BuiltFile> {
    let Typed {
        doc,
        schema,
        title,
        explained,
    } = &d.typed;
    let code = &doc.data.code;
    let specs = doc.package.specs(code);

    // Requirements of the official form that the XSD lacks.
    issues.extend(crate::blank::required_issues(doc.package, &doc.data));
    issues.extend(crate::blank::filled_though_left_empty(
        doc.package,
        &doc.data,
    ));
    let text = match document::render(schema, &d.head, &doc.data, specs) {
        Ok(text) => text,
        Err(e) => {
            issues.extend(e);
            return None;
        }
    };
    issues.extend(xsd_issues_except(code, &text, specs, explained));

    Some(BuiltFile {
        form: code.clone(),
        title: match doc.role {
            Role::Annex => (*title).to_string(),
            Role::Main | Role::Linked => doc.package.title.clone(),
        },
        role: doc.role,
        file_name: d.file_name.clone(),
        c_doc_type: d.head.c_doc_type,
        c_doc_cnt: d.head.c_doc_cnt,
        state: d.head.state,
        bytes: cp1251::encode(&text),
        xml: text,
        field_types: document::field_types(schema, &doc.data, specs),
        requisites: doc
            .data
            .values
            .keys()
            .filter(|t| crate::blank::is_header_requisite(t))
            .map(|t| crate::blank::Requisite::of(t))
            .collect(),
        data: doc.data.clone(),
    })
}

/// The failed controls of every package in the build, each over its own documents; the controls of
/// the main package also see the linked forms.
fn control_issues(docs: &[Headed<'_>]) -> Vec<Issue> {
    let docs: Vec<&Doc<'_>> = docs.iter().map(|d| &d.typed.doc).collect();
    let mut out = Vec::new();
    for (g, main) in docs.iter().enumerate() {
        if main.role == Role::Annex {
            continue;
        }

        let annexes = docs
            .iter()
            .filter(|d| d.role == Role::Annex && d.parent == g);
        let linked = docs
            .iter()
            .filter(|d| main.role == Role::Main && d.role == Role::Linked);
        let scope = annexes
            .chain(linked)
            .fold(Scope::new(&main.data), |scope, d| scope.with(&d.data));

        for c in &main.package.checks {
            match c.run(&scope) {
                Ok(None) => {}
                Ok(Some(failed)) => out.push(control_issue(main.package, failed)),
                Err(e) => out.push(Issue::error(IssueSource::Check, &main.package.code, e)),
            }
        }
    }
    out
}

/// A failed control as an issue at the line of its field.
fn control_issue(package: &FormPackage, failed: crate::checks::CheckFailure) -> Issue {
    let form = failed.form.unwrap_or_else(|| package.code.clone());
    let spec = failed
        .field
        .as_deref()
        .and_then(|t| package.specs(&form).iter().find(|s| s.tag == t));

    let mut issue = Issue::error(IssueSource::Check, &form, failed.message);
    issue.severity = failed.severity;
    issue.line = spec.map(FieldSpec::issue_line);
    issue.field = failed.field;
    issue
}
