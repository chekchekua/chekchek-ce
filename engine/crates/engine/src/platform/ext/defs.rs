//! What an external service declares: fields of a document or a card, and buttons of a document
//! (`ext.define`). The declaration has the shape of the module contract (`module_sdk::FieldDecl`,
//! `FieldKind`: `{code, label, kind: {type, …}}`), so a service in any language and a module of the
//! build describe a field with the same JSON.
//!
//! The types here are the stored format too, and they belong to this file alone: neither the types
//! of `module-sdk` nor the metadata of the engine are written to a database, so those may change
//! freely. A row names the format of its text ([`FORMAT`], [`read_body`]).

use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::service::ServiceCode;
use crate::app::App;
use crate::audit::{AuditEntity, AuditEntry};
use crate::codes::CodeEnum;
use crate::ctx::{ReadCtx, WriteCtx, now_ts};
use crate::error::{Error, FieldError, Result};
use crate::meta::{EnumValue, FieldKind, FieldMeta, TableMeta};
use crate::platform::write_guard::platform_write;

/// The format of the stored declarations that this build writes. A change of the types below that
/// does not read the text of an earlier format is a new number and one more arm of [`read_body`].
pub(crate) const FORMAT: i64 = 1;

/// At most this many fields in one declaration.
pub const MAX_FIELDS: usize = 50;
/// At most this many buttons in one declaration.
pub const MAX_ACTIONS: usize = 10;
/// At most this many values in a list.
const MAX_VALUES: usize = 200;
/// The longest label.
const MAX_LABEL: usize = 100;

/// What a declaration extends (`sys_core_ext_defs.target_kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, crate::CodeEnum)]
pub enum TargetKind {
    /// A document type: its header, the rows of its table parts, its buttons.
    #[value(code = "DOCUMENT", label = "Документ")]
    Document,
    /// The card of a catalog.
    #[value(code = "CATALOG", label = "Довідник")]
    Catalog,
}

crate::labelled_codes!(TargetKind, "ExtTargetKind");

/// A value of a list: its code (`UPPER_SNAKE_CASE`) and its label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ExtValue")]
pub struct ExtValue {
    pub code: String,
    pub label: String,
}

/// What a field holds: the kinds of the module contract (`module_sdk::FieldKind`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", tag = "type")]
#[schemars(rename = "ExtKind")]
pub enum ExtKind {
    /// A line of text.
    String,
    /// Several lines of text.
    Text,
    Date,
    /// Money in hryvnias.
    Amount,
    /// A quantity.
    Qty,
    Int,
    Bool,
    /// A reference to an item of the catalog.
    Ref {
        catalog: String,
    },
    /// One of the listed values.
    Enum {
        values: Vec<ExtValue>,
    },
}

/// A field a service adds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ExtField")]
pub struct ExtField {
    /// `camelCase`; the value is stored under `ext.<service>.<code>`.
    pub code: String,
    pub label: String,
    pub kind: ExtKind,
    /// The table part whose rows hold the field; the header of the document without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    /// Always `false`: the books do not wait for a service, so it cannot make a field required.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

/// A button on the form of a document: it calls the service (`webhook.action.run`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "ExtAction")]
pub struct ExtAction {
    pub code: String,
    pub label: String,
}

/// The declaration of a service for one target.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[schemars(rename = "ExtDeclaration")]
pub struct Declaration {
    pub fields: Vec<ExtField>,
    pub actions: Vec<ExtAction>,
}

impl crate::usecase::ParsedObject for Declaration {}

/// A stored declaration, as `ext.list` shows it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ExtDefinition")]
pub struct Definition {
    /// The code of the service.
    pub service: String,
    /// The name of the service.
    pub service_name: String,
    /// The service is on; its buttons are offered only then.
    pub active: bool,
    pub target_kind: TargetKind,
    /// The code of the document type or of the catalog.
    pub target: String,
    /// Grows with every change of the declaration.
    pub version: i64,
    #[serde(flatten)]
    pub declaration: Declaration,
}

/// Reads the stored text of a declaration of the format `format`.
fn read_body(format: i64, body: &str) -> Result<Declaration> {
    match format {
        FORMAT => Ok(serde_json::from_str(body)?),
        other => Err(Error::internal(format!(
            "оголошення сервісу збережено у форматі {other}, якого ця версія програми не знає"
        ))),
    }
}

/// The key a value of `field` is stored under.
pub fn value_key(service: &str, field: &str) -> String {
    format!("{}{service}.{field}", super::values::PREFIX)
}

impl ExtField {
    /// The field as the metadata describes any other field, so the values are checked, normalized
    /// and shown by the same code.
    fn meta(&self, service: &str) -> FieldMeta {
        let name = value_key(service, &self.code);
        let of = |kind| FieldMeta::new(&name, &self.label, kind);
        match &self.kind {
            ExtKind::String => of(FieldKind::String),
            ExtKind::Text => of(FieldKind::Text),
            ExtKind::Date => of(FieldKind::Date),
            ExtKind::Amount => of(FieldKind::Amount),
            ExtKind::Qty => of(FieldKind::Qty),
            ExtKind::Int => of(FieldKind::Int),
            ExtKind::Bool => of(FieldKind::Bool),
            ExtKind::Ref { catalog } => {
                let mut f = of(FieldKind::Ref);
                f.ref_type = Some(catalog.clone());
                f
            }
            ExtKind::Enum { values } => {
                let mut f = of(FieldKind::Enum);
                f.enum_values = Some(
                    values
                        .iter()
                        .map(|v| EnumValue::new(&v.code, &v.label))
                        .collect(),
                );
                f
            }
        }
    }
}

impl Definition {
    /// The fields of the header (`table: None`) or of the rows of `table`, as metadata.
    pub(crate) fn metas<'a>(
        &'a self,
        table: Option<&'a str>,
    ) -> impl Iterator<Item = FieldMeta> + 'a {
        self.declaration
            .fields
            .iter()
            .filter(move |f| f.table.as_deref() == table)
            .map(|f| f.meta(&self.service))
    }
}

// ---- the checks of a declaration ----

/// `camelCase` of latin letters and digits, at most 64 characters.
fn is_camel(code: &str) -> bool {
    code.len() <= 64
        && code.starts_with(|c: char| c.is_ascii_lowercase())
        && code.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// `UPPER_SNAKE_CASE`, at most 64 characters.
fn is_upper_snake(code: &str) -> bool {
    code.len() <= 64
        && code.starts_with(|c: char| c.is_ascii_uppercase())
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn label_error(path: String, label: &str) -> Option<FieldError> {
    let n = label.trim().chars().count();
    (n == 0 || n > MAX_LABEL).then(|| {
        FieldError::new(
            path,
            format!("Назва поля чи дії — від 1 до {MAX_LABEL} символів"),
        )
    })
}

/// The errors of the value list or the catalog of field `path`.
fn kind_errors(app: &App, path: &str, kind: &ExtKind, out: &mut Vec<FieldError>) {
    match kind {
        ExtKind::Ref { catalog } => {
            if app.catalog_meta(catalog).is_none() {
                out.push(FieldError::new(
                    format!("{path}.kind.catalog"),
                    format!("Довідника «{catalog}» у програмі немає"),
                ));
            }
        }
        ExtKind::Enum { values } => {
            if values.is_empty() || values.len() > MAX_VALUES {
                out.push(FieldError::new(
                    format!("{path}.kind.values"),
                    format!("Перелік має від 1 до {MAX_VALUES} значень"),
                ));
            }
            let mut seen = HashSet::new();
            for (i, v) in values.iter().enumerate() {
                let at = format!("{path}.kind.values[{i}]");
                if !is_upper_snake(&v.code) {
                    out.push(FieldError::new(
                        format!("{at}.code"),
                        "Код значення — великі латинські літери, цифри й «_»",
                    ));
                } else if !seen.insert(v.code.as_str()) {
                    out.push(FieldError::new(
                        format!("{at}.code"),
                        format!("Значення «{}» оголошено двічі", v.code),
                    ));
                }
                out.extend(label_error(format!("{at}.label"), &v.label));
            }
        }
        ExtKind::String
        | ExtKind::Text
        | ExtKind::Date
        | ExtKind::Amount
        | ExtKind::Qty
        | ExtKind::Int
        | ExtKind::Bool => {}
    }
}

fn field_errors(app: &App, tables: &[TableMeta], fields: &[ExtField], out: &mut Vec<FieldError>) {
    if fields.len() > MAX_FIELDS {
        out.push(FieldError::new(
            "definition.fields",
            format!("Не більше {MAX_FIELDS} полів на один документ чи довідник"),
        ));
    }
    let mut seen = HashSet::new();
    for (i, f) in fields.iter().enumerate() {
        let path = format!("definition.fields[{i}]");
        if !is_camel(&f.code) {
            out.push(FieldError::new(
                format!("{path}.code"),
                "Код поля — латинські літери й цифри, перша літера мала",
            ));
        } else if !seen.insert(f.code.as_str()) {
            out.push(FieldError::new(
                format!("{path}.code"),
                format!("Поле «{}» оголошено двічі", f.code),
            ));
        }
        out.extend(label_error(format!("{path}.label"), &f.label));
        if f.required {
            out.push(FieldError::new(
                format!("{path}.required"),
                "Поле сервісу не може бути обов'язковим: облік не залежить від сервісу",
            ));
        }
        if let Some(t) = &f.table
            && !tables.iter().any(|m| m.name == *t)
        {
            out.push(FieldError::new(
                format!("{path}.table"),
                format!("Табличної частини «{t}» немає"),
            ));
        }
        kind_errors(app, &path, &f.kind, out);
    }
}

fn action_errors(kind: TargetKind, actions: &[ExtAction], out: &mut Vec<FieldError>) {
    if kind == TargetKind::Catalog && !actions.is_empty() {
        out.push(FieldError::new(
            "definition.actions",
            "Дії-кнопки мають лише документи",
        ));
    }
    if actions.len() > MAX_ACTIONS {
        out.push(FieldError::new(
            "definition.actions",
            format!("Не більше {MAX_ACTIONS} дій"),
        ));
    }
    let mut seen = HashSet::new();
    for (i, a) in actions.iter().enumerate() {
        let path = format!("definition.actions[{i}]");
        if !is_camel(&a.code) {
            out.push(FieldError::new(
                format!("{path}.code"),
                "Код дії — латинські літери й цифри, перша літера мала",
            ));
        } else if !seen.insert(a.code.as_str()) {
            out.push(FieldError::new(
                format!("{path}.code"),
                format!("Дію «{}» оголошено двічі", a.code),
            ));
        }
        out.extend(label_error(format!("{path}.label"), &a.label));
    }
}

/// Every error of `declaration` for the target at once; an unknown target is an error of `target`.
fn declaration_errors(
    app: &App,
    kind: TargetKind,
    target: &str,
    declaration: &Declaration,
) -> Vec<FieldError> {
    let tables = match kind {
        TargetKind::Document => app.document_meta(target).map(|m| m.tables.as_slice()),
        TargetKind::Catalog => app.catalog_meta(target).map(|m| m.tables.as_slice()),
    };
    let Some(tables) = tables else {
        let what = match kind {
            TargetKind::Document => "Виду документа",
            TargetKind::Catalog => "Довідника",
        };
        return vec![FieldError::new(
            "target",
            format!("{what} «{target}» у програмі немає"),
        )];
    };
    let mut out = Vec::new();
    field_errors(app, tables, &declaration.fields, &mut out);
    action_errors(kind, &declaration.actions, &mut out);
    out
}

// ---- the store ----

const COLS: &str =
    "d.service, u.name, u.disabled, d.target_kind, d.target, d.version, d.format, d.body";
const FROM: &str = "FROM sys_core_ext_defs d
     JOIN sys_core_services s ON s.code = d.service
     JOIN pri_core_users u ON u.id = s.user_id";

type Stored = (String, String, bool, TargetKind, String, i64, i64, String);

fn stored(r: &rusqlite::Row<'_>) -> rusqlite::Result<Stored> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        crate::codes::read(r, 3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
    ))
}

fn definition(row: Stored) -> Result<Definition> {
    let (service, service_name, disabled, target_kind, target, version, format, body) = row;
    Ok(Definition {
        declaration: read_body(format, &body)?,
        service,
        service_name,
        active: !disabled,
        target_kind,
        target,
        version,
    })
}

impl ReadCtx<'_> {
    /// The declarations of the services for one target, by the code of the service.
    pub fn ext_definitions_of(&self, kind: TargetKind, target: &str) -> Result<Vec<Definition>> {
        let mut stmt = self.conn().prepare_cached(&format!(
            "SELECT {COLS} {FROM} WHERE d.target_kind = ?1 AND d.target = ?2 ORDER BY d.service"
        ))?;
        let rows = stmt
            .query_map(params![kind.sql(), target], stored)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().map(definition).collect()
    }

    /// The declarations of every service, or of one.
    pub fn ext_definitions(&self, service: Option<&str>) -> Result<Vec<Definition>> {
        let mut stmt = self.conn().prepare_cached(&format!(
            "SELECT {COLS} {FROM} WHERE ?1 IS NULL OR d.service = ?1
             ORDER BY d.service, d.target_kind, d.target"
        ))?;
        let rows = stmt
            .query_map([service], stored)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().map(definition).collect()
    }

    /// One declaration of a service.
    pub fn ext_definition(
        &self,
        service: &str,
        kind: TargetKind,
        target: &str,
    ) -> Result<Option<Definition>> {
        self.conn()
            .prepare_cached(&format!(
                "SELECT {COLS} {FROM}
                 WHERE d.service = ?1 AND d.target_kind = ?2 AND d.target = ?3"
            ))?
            .query_row(params![service, kind.sql(), target], stored)
            .optional()?
            .map(definition)
            .transpose()
    }
}

impl WriteCtx<'_> {
    /// Replaces the declaration of `service` for one target (`ext.define`). The same declaration
    /// again writes nothing, so a service may declare its fields on every start.
    pub(crate) fn define_ext(
        &mut self,
        service: &ServiceCode,
        kind: TargetKind,
        target: &str,
        declaration: &Declaration,
    ) -> Result<i64> {
        self.check_declares(service)?;
        Error::check(declaration_errors(self.app(), kind, target, declaration))?;

        let before = self.read().ext_definition(service.as_str(), kind, target)?;
        if let Some(b) = before.as_ref().filter(|b| b.declaration == *declaration) {
            return Ok(b.version);
        }
        let version = match &before {
            Some(b) => b.version + 1,
            None => 1,
        };
        platform_write(|| {
            self.conn().execute(
                "INSERT INTO sys_core_ext_defs(service, target_kind, target, version, format, body,
                                               updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(service, target_kind, target) DO UPDATE
                 SET version = excluded.version, format = excluded.format, body = excluded.body,
                     updated_at = excluded.updated_at",
                params![
                    service.as_str(),
                    kind.sql(),
                    target,
                    version,
                    FORMAT,
                    serde_json::to_string(declaration)?,
                    now_ts()
                ],
            )
            .map_err(Error::from)
        })?;
        self.definition_entry(
            "EXT_DEFINE",
            service,
            kind,
            target,
            before.map(|b| b.declaration).as_ref(),
            Some(declaration),
        )?;
        Ok(version)
    }

    /// Removes the declaration of `service` for one target (`ext.remove`). The stored values stay
    /// in the documents and the cards: they are only no longer shown or accepted as new.
    pub(crate) fn remove_ext(
        &mut self,
        service: &ServiceCode,
        kind: TargetKind,
        target: &str,
    ) -> Result<()> {
        self.check_declares(service)?;
        let before = self
            .read()
            .ext_definition(service.as_str(), kind, target)?
            .ok_or_else(|| {
                Error::not_found(
                    "extDefinition",
                    target,
                    format!("Сервіс «{service}» не оголошував полів для «{target}»"),
                )
            })?;
        platform_write(|| {
            self.conn().execute(
                "DELETE FROM sys_core_ext_defs WHERE service = ?1 AND target_kind = ?2 AND target = ?3",
                params![service.as_str(), kind.sql(), target],
            )
        })?;
        self.definition_entry(
            "EXT_REMOVE",
            service,
            kind,
            target,
            Some(&before.declaration),
            None,
        )
    }

    fn definition_entry(
        &mut self,
        action: &str,
        service: &ServiceCode,
        kind: TargetKind,
        target: &str,
        before: Option<&Declaration>,
        after: Option<&Declaration>,
    ) -> Result<()> {
        let user = self.read().ext_service(service.as_str())?.user;
        let of = match kind {
            TargetKind::Document => self.app().document_meta(target).map(|m| m.label.clone()),
            TargetKind::Catalog => self
                .app()
                .catalog_meta(target)
                .map(|m| m.label_plural.clone()),
        };
        // A target that the build no longer has is named by its code.
        let of = of.unwrap_or_else(|| target.to_string());
        self.audit_entry(AuditEntry {
            action,
            entity: AuditEntity::Service.into(),
            entity_id: user.id.to_string(),
            object_type: "service".into(),
            label: format!("{}: {of}", user.name),
            org: None,
            version: None,
            details: json!({"before": before, "after": after}),
        })?;
        self.notify(AuditEntity::Service, user.id, "SAVED");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of format 1 as the databases hold it. It is never edited: a build that no longer
    /// reads or writes it needs a new format.
    const FORMAT_1: &str = r#"{"fields":[{"code":"dealId","label":"Номер угоди","kind":{"type":"STRING"}},{"code":"stage","label":"Етап","kind":{"type":"ENUM","values":[{"code":"WON","label":"Виграно"}]},"table":"goods"},{"code":"manager","label":"Менеджер","kind":{"type":"REF","catalog":"person"}}],"actions":[{"code":"refresh","label":"Оновити з CRM"}]}"#;

    #[test]
    fn the_stored_format_1_is_read_and_written_unchanged() {
        let read = read_body(1, FORMAT_1).unwrap();
        assert_eq!(read.fields.len(), 3);
        assert_eq!(read.fields[1].table.as_deref(), Some("goods"));
        assert_eq!(serde_json::to_string(&read).unwrap(), FORMAT_1);
    }

    #[test]
    fn an_unknown_format_is_refused_not_guessed() {
        assert!(read_body(2, FORMAT_1).is_err());
        assert!(read_body(0, "{}").is_err());
    }
}
