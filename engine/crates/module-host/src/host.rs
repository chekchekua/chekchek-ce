//! The host for the handlers of an over-ledger module ([`module_sdk::host`]), built on the context
//! of a core call. A call that reads the books or core data becomes a nested call of the
//! corresponding public method with the same input (`serde_json::to_value` of the call params) and
//! the rights of the user of the outer call ([`engine::platform::extension_module`]). A call to a
//! register is served from the register's declaration, and only for the module's own registers.

use std::sync::Arc;

use chrono::NaiveDate;
use engine::error::Error;
use engine::platform::extension_module::{HostRead, HostWrite};
use module_sdk::SdkError;
use module_sdk::decl::{FieldDecl, FieldKind, RegisterDecl};
use module_sdk::error::{FieldError, SdkErrorKind};
use module_sdk::host::{CommandCall, Host, ReadCall, ReadHost, RegisterRead, RegisterWrite};
use serde_json::{Map, Value, json};

use crate::errors::Origins;
use crate::translate::Input;

/// What the host knows about the module: its code, name, registers and catalogs.
pub struct Owned {
    pub module: String,
    pub label: String,
    pub registers: Vec<Arc<OwnRegister>>,
    pub catalogs: Vec<String>,
}

/// A register of the module: its declaration and the checks of the values of a record.
pub struct OwnRegister {
    decl: RegisterDecl,
    /// The dimensions of a record: every one of them is required.
    dimensions: Input,
    resources: Input,
}

impl OwnRegister {
    pub fn of(decl: RegisterDecl) -> Arc<Self> {
        Arc::new(OwnRegister {
            dimensions: Input::of(&required(&decl.dimensions)),
            resources: Input::of(&decl.resources),
            decl,
        })
    }
}

/// The fields, every one of them required.
fn required<'f>(fields: impl IntoIterator<Item = &'f FieldDecl>) -> Vec<FieldDecl> {
    fields
        .into_iter()
        .cloned()
        .map(|f| FieldDecl {
            required: true,
            ..f
        })
        .collect()
}

/// The group of values of a record that an error names in its path.
#[derive(Clone, Copy)]
enum Group {
    Dimensions,
    Resources,
}

impl Group {
    const fn path(self) -> &'static str {
        match self {
            Group::Dimensions => "dimensions",
            Group::Resources => "resources",
        }
    }

    /// The word of a message about a key the register does not have.
    const fn absent(self) -> &'static str {
        match self {
            Group::Dimensions => "виміру",
            Group::Resources => "ресурсу",
        }
    }
}

/// The date of every record in a register without periods (`periodic: false`): one record per set
/// of dimensions.
fn timeless() -> NaiveDate {
    NaiveDate::from_ymd_opt(1, 1, 1).unwrap_or_default()
}

/// The context of the call being served.
enum Ctx<'x, 'c, 'a> {
    /// A report: readings only.
    Read(&'x HostRead<'c, 'a>),
    /// A method; a reading method gets it only as a [`ReadHost`].
    Write(&'x mut HostWrite<'c, 'a>),
}

/// The host for one handler call.
pub struct Bridge<'x, 'c, 'a> {
    ctx: Ctx<'x, 'c, 'a>,
    owned: Arc<Owned>,
    pub origins: Origins,
    /// A write to the books that a host call discovered after the fact. The method then fails
    /// regardless of what its handler returns, so its transaction is rolled back.
    pub breach: Option<SdkError>,
}

impl<'x, 'c, 'a> Bridge<'x, 'c, 'a> {
    /// The host for a report.
    pub fn of_report(ctx: &'x HostRead<'c, 'a>, owned: Arc<Owned>) -> Self {
        Bridge {
            ctx: Ctx::Read(ctx),
            owned,
            origins: Origins::default(),
            breach: None,
        }
    }

    /// The host for a method.
    pub fn of_method(ctx: &'x mut HostWrite<'c, 'a>, owned: Arc<Owned>) -> Self {
        Bridge {
            ctx: Ctx::Write(ctx),
            owned,
            origins: Origins::default(),
            breach: None,
        }
    }

    fn reader(&self) -> &engine::ReadCtx<'a> {
        match &self.ctx {
            Ctx::Read(h) => h.ctx(),
            Ctx::Write(h) => h.reader(),
        }
    }

    fn core(&mut self, r: engine::error::Result<Value>) -> Result<Value, SdkError> {
        r.map_err(|e| self.origins.refused(e))
    }

    /// The declaration of a register of this module; any other register is rejected.
    fn register(&self, code: &str) -> Result<Arc<OwnRegister>, SdkError> {
        self.owned
            .registers
            .iter()
            .find(|r| r.decl.code.as_str() == code)
            .cloned()
            .ok_or_else(|| {
                SdkError::new(
                    SdkErrorKind::Forbidden,
                    format!(
                        "регістр «{code}» не належить модулю «{}»: модуль читає й записує лише власні регістри",
                        self.owned.module
                    ),
                )
            })
    }

    /// The values of a record or of a reading, cleaned by the rules of their fields. The errors
    /// (a key that is no field, a value that does not fit its kind) go to `errors`.
    fn values(
        &mut self,
        register: &OwnRegister,
        group: Group,
        (fields, input): (&[FieldDecl], &Input),
        given: Map<String, Value>,
        errors: &mut Vec<FieldError>,
    ) -> Result<Map<String, Value>, SdkError> {
        for key in given.keys() {
            if !fields.iter().any(|f| f.code.as_str() == key) {
                errors.push(FieldError {
                    path: format!("{}.{key}", group.path()),
                    message: format!(
                        "регістр «{}» не має {} «{key}»",
                        register.decl.label,
                        group.absent()
                    ),
                });
            }
        }

        match input.check(self.reader(), Value::Object(given)) {
            Ok(Value::Object(clean)) => Ok(clean),
            Ok(_) => Ok(Map::new()),
            Err(Error::Validation { messages }) => {
                errors.extend(messages.into_iter().map(|m| FieldError {
                    path: format!("{}.{}", group.path(), m.field),
                    message: m.message,
                }));
                Ok(Map::new())
            }
            Err(e) => Err(self.origins.refused(e)),
        }
    }

    fn register_read(&mut self, q: RegisterRead) -> Result<Value, SdkError> {
        let register = self.register(q.register.as_str())?;
        let decl = &register.decl;

        // A dimension the reading names needs a value, like one of a record.
        let named = decl
            .dimensions
            .iter()
            .filter(|d| q.dimensions.contains_key(d.code.as_str()));
        let named = Input::of(&required(named));

        let mut errors: Vec<FieldError> = Vec::new();
        let asked = self.values(
            &register,
            Group::Dimensions,
            (&decl.dimensions, &named),
            q.dimensions,
            &mut errors,
        )?;
        if !errors.is_empty() {
            return Err(SdkError::invalid(errors));
        }

        // Only the records with the dimensions asked for; an empty place names no value.
        let asked: Vec<String> = decl
            .dimensions
            .iter()
            .map(|d| {
                let value = asked.get(d.code.as_str()).and_then(stored);
                // saturate: a dimension the reading does not name matches every record
                value.unwrap_or_default()
            })
            .collect();
        let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
        let records = self
            .reader()
            .info_history(decl.code.as_str(), None, &asked)
            .map_err(|e| self.origins.refused(e))?;

        let mut out: Vec<(Vec<Option<String>>, NaiveDate, Value)> = Vec::new();
        for r in records {
            let dims: Vec<Option<String>> = r.dims.to_vec();
            if let Some(on) = q.on
                && decl.periodic
            {
                if r.period > on {
                    continue;
                }
                // The value on a date is the last record with the same dimensions not later than
                // that date.
                out.retain(|(d, _, _)| *d != dims);
            }
            out.push((dims, r.period, r.value));
        }
        let rows: Vec<Value> = out
            .into_iter()
            .map(|(dims, period, value)| {
                let mut dimensions = Map::new();
                for (i, d) in decl.dimensions.iter().enumerate() {
                    let text = dims.get(i).cloned().flatten();
                    dimensions.insert(d.code.to_string(), shown(&d.kind, text));
                }
                let mut row = json!({"dimensions": dimensions, "resources": value});
                if decl.periodic {
                    row["date"] = json!(period);
                }
                row
            })
            .collect();
        Ok(Value::Array(rows))
    }

    fn register_write(&mut self, w: RegisterWrite) -> Result<Value, SdkError> {
        let register = self.register(w.register.as_str())?;
        let decl = &register.decl;

        let mut errors: Vec<FieldError> = Vec::new();
        let period = match (decl.periodic, w.date) {
            (true, Some(d)) => d,
            (true, None) => {
                errors.push(FieldError {
                    path: "date".to_string(),
                    message: format!("регістр «{}» періодичний: потрібна дата запису", decl.label),
                });
                timeless()
            }
            (false, None) => timeless(),
            (false, Some(_)) => {
                errors.push(FieldError {
                    path: "date".to_string(),
                    message: format!("регістр «{}» не періодичний: запис не має дати", decl.label),
                });
                timeless()
            }
        };
        let dimensions = self.values(
            &register,
            Group::Dimensions,
            (&decl.dimensions, &register.dimensions),
            w.dimensions,
            &mut errors,
        )?;
        let resources = self.values(
            &register,
            Group::Resources,
            (&decl.resources, &register.resources),
            w.resources,
            &mut errors,
        )?;
        if !errors.is_empty() {
            return Err(SdkError::invalid(errors));
        }

        let dims: Vec<String> = decl
            .dimensions
            .iter()
            .filter_map(|d| dimensions.get(d.code.as_str()).and_then(stored))
            .collect();
        let Ctx::Write(h) = &mut self.ctx else {
            return Err(SdkError::internal("запис регістру поза методом-командою"));
        };
        let dims: Vec<&str> = dims.iter().map(String::as_str).collect();
        let written = h.ctx().set_info(
            decl.code.as_str(),
            None,
            period,
            &dims,
            Value::Object(resources),
            None,
        );
        self.core(written.map(|()| json!({"written": true})))
    }

    fn draft(&mut self, doc: Map<String, Value>) -> Result<Value, SdkError> {
        if !matches!(self.ctx, Ctx::Write(_)) {
            return Err(SdkError::internal(
                "чернетка документа поза методом-командою",
            ));
        }
        // `doc.save` on a posted document would repost it, so a module may save only a new document
        // or a stored draft, never a stored posted one. The call is rejected before anything runs,
        // so a module that swallows the error still writes nothing to the books
        let stored = doc
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| kernel::Id::parse(id).ok());
        if let Some(id) = stored {
            let existing = self.reader().document_opt(&id);
            let existing = existing.map_err(|e| self.origins.refused(e))?;
            if existing.as_ref().is_some_and(engine::Document::is_posted) {
                return Err(SdkError::new(
                    SdkErrorKind::Forbidden,
                    "документ проведено: модуль над обліком готує лише чернетку й не змінює проведеного документа",
                ));
            }
        }
        let Ctx::Write(h) = &mut self.ctx else {
            return Err(SdkError::internal(
                "чернетка документа поза методом-командою",
            ));
        };
        // The input of `doc.save` without `post`: saved, never posted.
        let answer = h.command("doc.save", json!({"doc": doc}));
        let answer = self.core(answer)?;
        // The answer of `doc.save` is the document: its `status` (`DRAFT`, `POSTED`); a posted one
        // here is a breach the call cannot take back, so the whole call fails ([`Bridge::breach`]).
        if answer.get("status").and_then(Value::as_str) == Some("POSTED")
            || answer.get("posted").and_then(Value::as_bool) == Some(true)
        {
            let e = SdkError::internal(
                "doc.save повернув проведений документ: модуль над обліком лише готує чернетку",
            );
            self.breach = Some(e.clone());
            return Err(e);
        }
        Ok(answer)
    }
}

/// A dimension value as the register stores it (text); `None` if there is no value.
fn stored(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Array(_) | Value::Object(_) => Some(v.to_string()),
    }
}

/// A dimension value as the module reads it back.
fn shown(kind: &FieldKind, text: Option<String>) -> Value {
    let Some(text) = text else {
        return Value::Null;
    };
    match kind {
        FieldKind::Int => text.parse::<i64>().map_or(Value::String(text), Value::from),
        FieldKind::Bool => Value::Bool(text == "true"),
        FieldKind::String
        | FieldKind::Text
        | FieldKind::Date
        | FieldKind::Amount
        | FieldKind::Qty
        | FieldKind::Price
        | FieldKind::Ref { .. }
        | FieldKind::Enum { .. }
        | FieldKind::Table { .. } => Value::String(text),
    }
}

/// The params of a call of the core: those of the tagged call (`{"call": …, "params": …}`).
fn params_of<T: serde::Serialize>(call: &T) -> Result<Value, SdkError> {
    let mut v = serde_json::to_value(call)?;
    Ok(v.get_mut("params").map(Value::take).unwrap_or(Value::Null))
}

impl ReadHost for Bridge<'_, '_, '_> {
    fn read(&mut self, call: ReadCall) -> Result<Value, SdkError> {
        let Some(method) = call.method() else {
            return match call {
                ReadCall::RegisterRead(q) => self.register_read(q),
                ReadCall::LedgerQuery(_)
                | ReadCall::CatalogList(_)
                | ReadCall::CatalogGet(_)
                | ReadCall::DocumentGet(_)
                | ReadCall::Rate(_)
                | ReadCall::CostObjectHours(_) => Err(SdkError::internal("виклик без методу ядра")),
            };
        };
        let params = params_of(&call)?;
        let answer: Result<Value, Error> = match &mut self.ctx {
            Ctx::Read(h) => h.call(method, params),
            Ctx::Write(h) => h.call(method, params),
        };
        self.core(answer)
    }

    fn today(&self) -> NaiveDate {
        self.reader().today()
    }
}

impl Host for Bridge<'_, '_, '_> {
    fn command(&mut self, call: CommandCall) -> Result<Value, SdkError> {
        match call {
            CommandCall::RegisterWrite(w) => self.register_write(w),
            CommandCall::DraftDocument(d) => self.draft(d.doc),
            CommandCall::SaveItem(item) => {
                if !self
                    .owned
                    .catalogs
                    .iter()
                    .any(|c| c == item.catalog.as_str())
                {
                    return Err(SdkError::new(
                        SdkErrorKind::Forbidden,
                        format!(
                            "довідник «{}» не належить модулю «{}»: модуль записує лише власні довідники",
                            item.catalog, self.owned.module
                        ),
                    ));
                }
                let params = json!({"type": item.catalog, "item": item.item});
                let Ctx::Write(h) = &mut self.ctx else {
                    return Err(SdkError::internal("запис довідника поза методом-командою"));
                };
                let answer = h.command("catalog.save", params);
                self.core(answer)
            }
        }
    }
}
