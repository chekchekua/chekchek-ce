//! Validation of an instance document against a [`Schema`].
//!
//! The semantics follow XML Schema 1.0 for the supported subset, so the result agrees with
//! `xmllint --schema` on the DPS schemas (checked by `tests/it/xsd_samples.rs` against every
//! sample of `engine/crates/regforms/xsd`). Every violation is reported, not only the first: a structural error
//! of a parent (missing or misplaced element) is reported once per parent, and every child that
//! the schema declares is still checked by value.

use std::collections::HashMap;

use serde::Serialize;

use super::model::*;
use super::value::{self, Failure};
use crate::xml::{Attr, Node, XSI_NS};

/// Kind of a violation (machine code for clients and tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schemars(rename = "RegformViolationKind")]
pub enum ViolationKind {
    /// The root element is not the one the schema declares.
    Root,
    /// A required element is missing.
    Missing,
    /// An element is not declared at this place.
    Unexpected,
    /// The element is declared but is in the wrong order.
    Order,
    /// Two alternatives of `xs:choice` are filled.
    Choice,
    /// More occurrences than `maxOccurs`.
    TooMany,
    /// The value does not match the type.
    Value,
    /// The value differs from `fixed`.
    Fixed,
    /// `xsi:nil` on an element that is not nillable, or nil with content.
    Nil,
    /// Unknown, missing or invalid attribute.
    Attribute,
    /// Duplicate key of `xs:unique` (`ROWNUM` of a table column).
    Unique,
    /// Text where only elements are allowed, or child elements in a simple field.
    Content,
}

/// One violation with a message for the accountant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformViolation")]
pub struct Violation {
    pub kind: ViolationKind,
    /// Path of the element: `DECLARBODY/R11GB`.
    pub path: String,
    /// Tag of the field the message is about (`R11GB`).
    pub field: String,
    /// `ROWNUM` of a table cell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    pub message: String,
    /// For [`ViolationKind::Missing`]: the element names the schema expected at that place
    /// (lets the caller replace the message with a hint about where the value comes from).
    #[serde(skip)]
    pub expected: Vec<String>,
}

struct Ctx<'a> {
    schema: &'a Schema,
    out: Vec<Violation>,
}

/// Validates the document tree `root` against `schema`.
pub fn validate(schema: &Schema, root: &Node) -> Vec<Violation> {
    let mut ctx = Ctx {
        schema,
        out: Vec::new(),
    };
    match schema.elements.get(&root.name) {
        Some(decl) if root.ns.is_empty() => ctx.element(decl, root, &root.name),
        _ => {
            // saturate: a schema without a root declaration expects DECLAR (наказ № 729)
            let expected = schema.root().map(|d| d.name.as_str()).unwrap_or("DECLAR");
            ctx.push(
                ViolationKind::Root,
                &root.name,
                root,
                format!(
                    "Кореневий елемент має бути {expected}, а у файлі — {}",
                    if root.prefix.is_empty() {
                        root.name.clone()
                    } else {
                        format!("{}:{}", root.prefix, root.name)
                    }
                ),
            );
        }
    }
    ctx.out
}

fn field_label(node: &Node) -> String {
    match node.attr("ROWNUM") {
        Some(r) => format!("Поле {}, рядок {r}", node.name),
        None => format!("Поле {}", node.name),
    }
}

impl<'a> Ctx<'a> {
    fn push(&mut self, kind: ViolationKind, path: &str, node: &Node, message: String) {
        self.out.push(Violation {
            kind,
            path: path.to_string(),
            field: node.name.clone(),
            row: node.attr("ROWNUM").map(str::to_string),
            message,
            expected: Vec::new(),
        });
    }

    fn element(&mut self, decl: &'a ElementDecl, node: &Node, path: &str) {
        let resolved = self.schema.resolve(&decl.ty);
        let any = matches!(resolved, Some(Resolved::Builtin(Builtin::AnyType)));
        let (attrs, content): (&[AttrDecl], Option<&Content>) = match resolved {
            Some(Resolved::Complex(c)) => (&c.attributes, Some(&c.content)),
            _ => (&[], None),
        };

        if self.attributes(attrs, any, node, path) {
            self.nil(decl, node, path);
            return;
        }

        match (resolved, content) {
            (Some(Resolved::Builtin(Builtin::AnyType)), _) => {}
            (Some(Resolved::Complex(_)), Some(Content::Elements(particle))) => {
                if !node.text.trim().is_empty() {
                    self.push(
                        ViolationKind::Content,
                        path,
                        node,
                        format!("Елемент {} містить текст поза полями", node.name),
                    );
                }
                self.children(decl, particle.as_ref(), node, path);
            }
            (Some(_), _) => {
                // Simple type or simple content.
                let ty = match content {
                    Some(Content::Simple(t)) => t,
                    _ => &decl.ty,
                };
                if !node.children.is_empty() {
                    self.push(
                        ViolationKind::Content,
                        path,
                        node,
                        format!(
                            "{}: поле не може містити вкладених елементів",
                            field_label(node)
                        ),
                    );
                    return;
                }
                self.simple_value(decl, ty, node, path);
            }
            (None, _) => self.push(
                ViolationKind::Value,
                path,
                node,
                format!("{}: тип поля не визначено у схемі", field_label(node)),
            ),
        }
    }

    /// Checks the attributes of `node` against `declared` (an element of `xs:anyType` takes any);
    /// `true` when the element is marked empty by `xsi:nil`.
    fn attributes(&mut self, declared: &[AttrDecl], any: bool, node: &Node, path: &str) -> bool {
        let mut nil = false;
        for a in &node.attrs {
            if a.prefix == "xmlns" || (a.prefix.is_empty() && a.name == "xmlns") {
                continue;
            }
            if a.ns == XSI_NS {
                match a.name.as_str() {
                    "nil" => nil = matches!(a.value.trim(), "true" | "1"),
                    "noNamespaceSchemaLocation" | "schemaLocation" => {}
                    other => self.attribute(
                        node,
                        path,
                        format!(
                            "{}: атрибут xsi:{other} не підтримується",
                            field_label(node)
                        ),
                    ),
                }
                continue;
            }
            if any {
                continue;
            }
            let of_schema = declared
                .iter()
                .find(|d| a.prefix.is_empty() && d.name == a.name);
            if let Some(m) = self.attribute_problem(of_schema, a, node) {
                self.attribute(node, path, m);
            }
        }

        for d in declared.iter().filter(|d| d.required) {
            if node.attr(&d.name).is_none() {
                self.attribute(
                    node,
                    path,
                    format!(
                        "Поле {}: бракує обов'язкового атрибута {}",
                        node.name, d.name
                    ),
                );
            }
        }
        nil
    }

    fn attribute(&mut self, node: &Node, path: &str, message: String) {
        self.push(ViolationKind::Attribute, path, node, message);
    }

    /// What is wrong with the attribute `a`, declared in the schema as `d`.
    fn attribute_problem(&self, d: Option<&AttrDecl>, a: &Attr, node: &Node) -> Option<String> {
        let label = field_label(node);
        let Some(d) = d else {
            let name = if a.prefix.is_empty() {
                a.name.clone()
            } else {
                format!("{}:{}", a.prefix, a.name)
            };
            return Some(format!("{label}: атрибут {name} не передбачений схемою"));
        };

        if value::check(self.schema, &d.ty, &a.value).is_err() {
            return Some(format!(
                "{label}: атрибут {}=«{}» — має бути {}",
                d.name,
                a.value,
                value::describe(self.schema, &d.ty)
            ));
        }
        d.fixed
            .as_ref()
            .filter(|f| *f != &a.value)
            .map(|f| format!("{label}: атрибут {} має дорівнювати «{f}»", d.name))
    }

    /// An element marked empty by `xsi:nil`: the schema must allow it, and it holds nothing.
    fn nil(&mut self, decl: &ElementDecl, node: &Node, path: &str) {
        let label = field_label(node);
        if !decl.nillable {
            self.push(
                ViolationKind::Nil,
                path,
                node,
                format!("{label}: поле обов'язкове, позначка «порожньо» (xsi:nil) не допускається"),
            );
        } else if !node.children.is_empty() || !node.text.is_empty() {
            self.push(
                ViolationKind::Nil,
                path,
                node,
                format!("{label}: поле з позначкою «порожньо» (xsi:nil) має бути без значення"),
            );
        }
    }

    fn simple_value(&mut self, decl: &ElementDecl, ty: &'a TypeRef, node: &Node, path: &str) {
        let schema = self.schema;
        let raw = node.text.as_str();
        match value::check(schema, ty, raw) {
            Ok(()) => {
                if let Some(f) = &decl.fixed {
                    let builtin = schema
                        .simple_chain(ty)
                        .map(|(b, _)| b)
                        // saturate: a type without a simple chain checks as a string
                        .unwrap_or(Builtin::String);
                    if value::normalize(builtin, raw) != value::normalize(builtin, f) {
                        self.push(
                            ViolationKind::Fixed,
                            path,
                            node,
                            format!(
                                "{}: значення має бути «{f}», а не «{raw}» (код форми за XSD)",
                                field_label(node)
                            ),
                        );
                    }
                }
            }
            Err(Failure::Schema(e)) => self.push(
                ViolationKind::Value,
                path,
                node,
                format!("{}: схему не вдалося застосувати ({e})", field_label(node)),
            ),
            Err(failure) => {
                let what = value::describe(schema, ty);
                let shown = if raw.is_empty() {
                    "порожнє значення".to_string()
                } else {
                    let s: String = raw.chars().take(60).collect();
                    let ell = if raw.chars().count() > 60 { "…" } else { "" };
                    format!("значення «{s}{ell}»")
                };
                let extra = match failure {
                    Failure::Length => ", неприпустима довжина",
                    Failure::Range => ", поза допустимими межами",
                    Failure::TotalDigits => ", забагато цифр",
                    Failure::FractionDigits => ", забагато знаків після крапки",
                    // The expected type named in the message is enough (a schema failure is
                    // reported above).
                    Failure::Builtin
                    | Failure::Pattern
                    | Failure::Enumeration
                    | Failure::Schema(_) => "",
                };
                let type_name = schema
                    .simple_type_name(ty)
                    .map(|n| format!(" [тип {n}]"))
                    // saturate: an anonymous type has no name to show
                    .unwrap_or_default();
                self.push(
                    ViolationKind::Value,
                    path,
                    node,
                    format!(
                        "{}: {what}; у файлі {shown}{extra}{type_name}",
                        field_label(node)
                    ),
                );
            }
        }
    }

    fn children(
        &mut self,
        decl: &'a ElementDecl,
        particle: Option<&'a Particle>,
        node: &Node,
        path: &str,
    ) {
        let schema = self.schema;
        let mut decls: HashMap<&str, &'a ElementDecl> = HashMap::new();
        if let Some(p) = particle {
            let mut all = Vec::new();
            p.elements(&mut all);
            for d in all {
                decls.insert(d.name.as_str(), d);
            }
        }
        // structure
        let structure = Structure {
            node,
            decls: &decls,
            path,
            code: &schema.code,
        };
        if let Some(v) = structure.violation(particle) {
            self.out.push(v);
        }
        // children by value
        for child in &node.children {
            if !child.ns.is_empty() || !child.prefix.is_empty() {
                continue;
            }
            if let Some(d) = decls.get(child.name.as_str()) {
                let child_path = format!("{path}/{}", child.name);
                self.element(d, child, &child_path);
            }
        }
        // identity constraints
        for u in &decl.uniques {
            let mut seen: HashMap<String, usize> = HashMap::new();
            for child in node.children_named(&u.selector) {
                if let Some(v) = child.attr(&u.attribute) {
                    let key = v.trim().to_string();
                    let n = seen.entry(key.clone()).or_insert(0);
                    *n += 1;
                    if *n == 2 {
                        self.push(
                            ViolationKind::Unique,
                            &format!("{path}/{}", child.name),
                            child,
                            format!(
                                "Поле {}: {}=«{key}» повторюється — номер рядка в колонці має бути унікальним",
                                child.name, u.attribute
                            ),
                        );
                    }
                }
            }
        }
    }
}

/// Greedy matcher over a deterministic content model (the DPS schemas satisfy the Unique
/// Particle Attribution rule of XSD, so the next child always decides which particle it
/// belongs to).
struct Matcher<'n> {
    names: Vec<&'n str>,
    pos: usize,
    /// Position and expected element names of the first failure.
    fail: Option<(usize, Vec<String>)>,
}

impl<'n> Matcher<'n> {
    fn next(&self) -> Option<&'n str> {
        self.names.get(self.pos).copied()
    }

    fn particle(&mut self, p: &Particle) -> bool {
        let mut count = 0u32;
        loop {
            if !p.max().allows(count + 1) {
                return true;
            }
            if count >= p.min() {
                match self.next() {
                    Some(n) if p.starts_with(n) => {}
                    _ => return true,
                }
            }
            let before = self.pos;
            if !self.once(p) {
                return false;
            }
            count += 1;
            if self.pos == before && count >= p.min() {
                return true;
            }
        }
    }

    fn once(&mut self, p: &Particle) -> bool {
        match p {
            Particle::Element(e) => {
                if self.next() == Some(e.name.as_str()) {
                    self.pos += 1;
                    true
                } else {
                    self.fail = Some((self.pos, vec![e.name.clone()]));
                    false
                }
            }
            Particle::Sequence { items, .. } => items.iter().all(|i| self.particle(i)),
            Particle::Choice { items, .. } => {
                if let Some(n) = self.next()
                    && let Some(alt) = items.iter().find(|i| i.starts_with(n))
                {
                    return self.particle(alt);
                }
                if items.iter().any(Particle::nullable) {
                    return true;
                }
                let mut expected = Vec::new();
                p.first(&mut expected);
                self.fail = Some((self.pos, expected));
                false
            }
        }
    }
}

fn list(names: &[String]) -> String {
    match names {
        [one] => one.clone(),
        many => format!("одного з: {}", many.join(", ")),
    }
}

/// Order index of every element name in the model (document order of declarations).
fn order(particle: &Particle) -> HashMap<String, usize> {
    let mut all = Vec::new();
    particle.elements(&mut all);
    all.iter()
        .enumerate()
        .map(|(i, d)| (d.name.clone(), i))
        .collect()
}

/// Whether `a` and `b` are alternatives of the same `xs:choice`.
fn in_conflict(p: &Particle, a: &str, b: &str) -> bool {
    match p {
        Particle::Element(_) => false,
        Particle::Sequence { items, .. } => items.iter().any(|i| in_conflict(i, a, b)),
        Particle::Choice { items, .. } => {
            let has = |i: &Particle, n: &str| {
                let mut all = Vec::new();
                i.elements(&mut all);
                all.iter().any(|d| d.name == n)
            };
            let ia = items.iter().position(|i| has(i, a));
            let ib = items.iter().position(|i| has(i, b));
            matches!((ia, ib), (Some(x), Some(y)) if x != y)
                || items.iter().any(|i| in_conflict(i, a, b))
        }
    }
}

/// The children of one element, checked against the content model of its type.
struct Structure<'n> {
    node: &'n Node,
    decls: &'n HashMap<&'n str, &'n ElementDecl>,
    path: &'n str,
    /// The code of the form, for the messages.
    code: &'n str,
}

/// Where the children stop following the content model.
struct Mismatch<'n> {
    at: usize,
    child: &'n Node,
    /// The model is complete, and this child is left over.
    complete: bool,
    /// The elements the model allows here.
    expected: Vec<String>,
}

impl<'n> Structure<'n> {
    /// The first violation of the content model `particle` (none: the element holds no children).
    fn violation(&self, particle: Option<&Particle>) -> Option<Violation> {
        let node = self.node;
        let Some(particle) = particle else {
            return node.children.first().map(|c| {
                self.at_child(
                    ViolationKind::Unexpected,
                    c,
                    format!("Елемент {} не може містити вкладених елементів", node.name),
                )
            });
        };
        let foreign = node
            .children
            .iter()
            .find(|c| !c.prefix.is_empty() || !c.ns.is_empty());
        if let Some(c) = foreign {
            return Some(self.at_child(
                ViolationKind::Unexpected,
                c,
                format!(
                    "Елемент {}:{} з простором імен не передбачений схемою {}",
                    c.prefix, c.name, self.code
                ),
            ));
        }

        let mut m = Matcher {
            names: node.children.iter().map(|c| c.name.as_str()).collect(),
            pos: 0,
            fail: None,
        };
        let complete = m.particle(particle);
        let (at, expected) = match m.fail.filter(|_| !complete) {
            Some(fail) => fail,
            None => (m.pos, Vec::new()),
        };
        let Some(child) = node.children.get(at) else {
            // The model is complete and so are the children, or a required element is absent.
            return (!complete).then(|| self.missing(expected, None));
        };
        let found = Mismatch {
            at,
            child,
            complete,
            expected,
        };

        self.unknown(&found)
            .or_else(|| self.repeated_or_exclusive(particle, &found))
            .or_else(|| self.misplaced(particle, &found))
            .or_else(|| Some(self.missing(found.expected, Some(found.child))))
    }

    /// An element the schema does not have.
    fn unknown(&self, m: &Mismatch<'_>) -> Option<Violation> {
        let name = m.child.name.as_str();
        (!self.decls.contains_key(name)).then(|| {
            self.at_child(
                ViolationKind::Unexpected,
                m.child,
                format!(
                    "Елемент {name} не передбачений схемою {} у {}",
                    self.code, self.node.name
                ),
            )
        })
    }

    /// One element too many, or an alternative of an `xs:choice` already made.
    fn repeated_or_exclusive(&self, particle: &Particle, m: &Mismatch<'_>) -> Option<Violation> {
        let name = m.child.name.as_str();
        let prev =
            m.at.checked_sub(1)
                .and_then(|i| self.node.children.get(i))?;
        if prev.name == name {
            let max = self
                .decls
                .get(name)
                .map(|d| match d.max {
                    Max::Bounded(m) => m.to_string(),
                    Max::Unbounded => "без обмежень".into(),
                })
                // saturate: a particle without a maximum shows no bound
                .unwrap_or_default();
            return Some(self.at_child(
                ViolationKind::TooMany,
                m.child,
                format!("Поле {name} повторюється більше дозволеного (максимум {max})"),
            ));
        }
        if in_conflict(particle, &prev.name, name) {
            return Some(self.at_child(
                ViolationKind::Choice,
                m.child,
                format!(
                    "Поля {} і {name} взаємовиключні: заповніть лише одне з них",
                    prev.name
                ),
            ));
        }
        // A field from an earlier group after a later one (e.g. HZ after HZN filled elsewhere).
        self.before(m.at)
            .any(|c| c.name != name && in_conflict(particle, &c.name, name))
            .then(|| {
                self.at_child(
                    ViolationKind::Choice,
                    m.child,
                    format!("Поле {name} взаємовиключне з уже заповненим полем цієї групи"),
                )
            })
    }

    /// An element out of the order of the schema.
    fn misplaced(&self, particle: &Particle, m: &Mismatch<'_>) -> Option<Violation> {
        let order = order(particle);
        let name = m.child.name.as_str();
        // saturate: an element outside the sequence sorts first (its own error is reported)
        let position = order.get(name).copied().unwrap_or(0);

        // The expected element appears later and the current one belongs after it: the current one
        // was placed too early.
        let too_early = m.expected.iter().find(|e| {
            order.get(*e).is_some_and(|&i| i < position)
                && self
                    .node
                    .children
                    .iter()
                    .skip(m.at + 1)
                    .any(|c| &c.name == *e)
        });
        if let Some(e) = too_early {
            return Some(
                self.out_of_order(m.child, &format!(": за схемою {e} має стояти перед {name}")),
            );
        }

        // An element of a later place already stands before the current one.
        let after = self
            .before(m.at)
            .find(|c| order.get(&c.name).is_some_and(|&i| i > position));
        let expected = m.expected.iter().filter_map(|e| order.get(e)).min();
        if after.is_none() && !m.complete && expected.is_none_or(|e| position >= *e) {
            return None;
        }
        let hint = match after {
            Some(b) => format!(": за схемою {name} має стояти перед {}", b.name),
            None => String::new(),
        };
        Some(self.out_of_order(m.child, &hint))
    }

    fn out_of_order(&self, child: &Node, hint: &str) -> Violation {
        self.at_child(
            ViolationKind::Order,
            child,
            format!(
                "Порушено порядок полів у {}{hint} (порядок задає XSD форми {})",
                self.node.name, self.code
            ),
        )
    }

    /// A required element is absent: before `next`, or at the end.
    fn missing(&self, expected: Vec<String>, next: Option<&Node>) -> Violation {
        let absent = format!(
            "У {} бракує обов'язкового елемента {}",
            self.node.name,
            list(&expected)
        );
        let mut v = match next {
            Some(c) => self.at_child(
                ViolationKind::Missing,
                c,
                format!("{absent} (перед {})", c.name),
            ),
            None => Violation {
                kind: ViolationKind::Missing,
                path: self.path.to_string(),
                field: self.node.name.clone(),
                row: None,
                message: absent,
                expected: Vec::new(),
            },
        };
        v.expected = expected;
        v
    }

    fn before(&self, at: usize) -> impl Iterator<Item = &'n Node> + use<'n> {
        self.node.children.iter().take(at)
    }

    fn at_child(&self, kind: ViolationKind, child: &Node, message: String) -> Violation {
        Violation {
            kind,
            path: format!("{}/{}", self.path, child.name),
            field: child.name.clone(),
            row: child.attr("ROWNUM").map(str::to_string),
            message,
            expected: Vec::new(),
        }
    }
}
