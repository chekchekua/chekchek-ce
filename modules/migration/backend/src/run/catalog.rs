//! The catalog objects of a run: the in-memory index of the database, matching keys, links from
//! earlier migrations, and creation and update by the update policies.

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::kinds::{BankAccount, CashDesk, Contract, Division, Employee};
use module_sdk_ledger::meta::ADDRESS_ACCOUNT;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldId, FieldValue, Kind, Ref, TypedRow};
use serde_json::Map;

use super::Run;
use crate::dict::normalize_name;
use crate::links;
use crate::report::{FieldChange, FieldConflict, Issue, ItemRecord, Place};
use crate::request::Policy;

/// The wanted state of a catalog item from a row of a file. The fields are set by the
/// identifiers of the card (`CounterpartyData::F.edrpou`): the value is written as the card
/// stores it; the state stays a row of the card because the update policies compare it
/// with the stored card field by field, whatever the card is.
#[derive(Debug, Clone, Default)]
pub struct Desired {
    pub name: String,
    pub code: Option<String>,
    /// The fields that the file gives (compared with the database).
    pub data: Map<String, Value>,
    /// Fields derived by the program (only for a new item).
    pub defaults: Map<String, Value>,
}

impl Desired {
    /// The state of an item named `name`.
    pub fn named(name: impl Into<String>) -> Self {
        Desired {
            name: name.into(),
            ..Default::default()
        }
    }

    /// A field given by the file.
    pub fn set<T: FieldValue>(&mut self, field: FieldId<T, impl Sized>, value: T) {
        self.data.write(field, value);
    }

    /// Sets a field if the file gives it.
    pub fn set_opt<T: FieldValue>(&mut self, field: FieldId<T, impl Sized>, value: Option<T>) {
        if let Some(v) = value {
            self.set(field, v);
        }
    }

    /// A field derived by the program (a new item only).
    pub fn by_default<T: FieldValue>(&mut self, field: FieldId<T, impl Sized>, value: T) {
        self.defaults.write(field, value);
    }

    /// A field that the file gives, in the JSON form that the migration has always written for it
    /// (the price to the kopeck, as the file gives it, not with the four decimals of the card's
    /// price).
    pub fn set_json<T>(&mut self, field: FieldId<T, impl Sized>, value: Value) {
        self.data.insert(field.name().to_string(), value);
    }
}

/// The organization that owns an item of an org-scoped type. Every such card has this field under
/// the same key, so it is named here through the contract card.
const ORG: FieldId<Ref<Organization>, ContractData> = ContractData::F.org;

/// Types whose items belong to an organization.
fn org_scoped(ty: &str) -> bool {
    [
        Contract::CODE,
        Division::CODE,
        Employee::CODE,
        FixedAsset::CODE,
        BankAccount::CODE,
        CashDesk::CODE,
    ]
    .contains(&ty)
}

pub fn is_empty(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        Some(Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => false,
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Null => String::new(),
        other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            other.to_string()
        }
    }
}

/// Whether the stored object has every part that the object of the file gives: the parts the program
/// has filled in itself (the expense item of a cost address) are not a difference.
fn covers(stored: &Map<String, Value>, given: &Map<String, Value>) -> bool {
    given
        .iter()
        .all(|(part, value)| same(stored.get(part), Some(value)))
}

/// Values equal for the accountant: texts trimmed, numbers as decimals (`"30000.00"` = `30000`),
/// objects by the parts that the file (`b`) gives.
pub fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    if is_empty(a) && is_empty(b) {
        return true;
    }
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    if let (Value::Bool(x), Value::Bool(y)) = (a, b) {
        return x == y;
    }
    if let (Value::Object(stored), Value::Object(given)) = (a, b) {
        return covers(stored, given);
    }
    let (x, y) = (text_of(a), text_of(b));
    if x == y {
        return true;
    }
    match (
        x.parse::<rust_decimal::Decimal>(),
        y.parse::<rust_decimal::Decimal>(),
    ) {
        (Ok(p), Ok(q)) => p == q,
        _ => false,
    }
}

impl Run<'_> {
    /// Items of a type (not deleted and not groups; for org-scoped types, only the organization's),
    /// loaded once per run and kept in sync with what the run saves.
    pub fn items(&mut self, ctx: &ReadCtx<'_>, ty: &str) -> Result<&Vec<CatalogItem>> {
        if !self.cache.contains_key(ty) {
            let org = org_scoped(ty).then_some(self.org_id);
            let list = ctx.catalog_items(ty, org.as_ref())?;
            self.cache.insert(ty.to_string(), list);
        }
        Ok(&self.cache[ty])
    }

    /// Ids of the items of a type that satisfy `pred`.
    pub fn find(
        &mut self,
        ctx: &ReadCtx<'_>,
        ty: &str,
        pred: impl Fn(&CatalogItem) -> bool,
    ) -> Result<Vec<Id>> {
        Ok(self
            .items(ctx, ty)?
            .iter()
            .filter(|i| pred(i))
            .map(|i| i.id)
            .collect())
    }

    /// [`Self::find`] with a predicate that reads the fields of the cards: a damaged field is
    /// an error, not a card that does not match.
    pub fn find_by(
        &mut self,
        ctx: &ReadCtx<'_>,
        ty: &str,
        pred: impl Fn(&CatalogItem) -> Result<bool>,
    ) -> Result<Vec<Id>> {
        let mut out = Vec::new();
        for i in self.items(ctx, ty)? {
            if pred(i)? {
                out.push(i.id);
            }
        }
        Ok(out)
    }

    /// Items by normalized name.
    pub fn by_name(&mut self, ctx: &ReadCtx<'_>, ty: &str, name: &str) -> Result<Vec<Id>> {
        let n = normalize_name(name);
        self.find(ctx, ty, |i| crate::dict::norm(&i.name) == n)
    }

    /// An item of the index.
    pub fn get(&self, ty: &str, id: &Id) -> Option<&CatalogItem> {
        self.cache.get(ty)?.iter().find(|i| &i.id == id)
    }

    /// Returns the object that an earlier migration linked to `key`, if it still exists.
    pub fn linked(&mut self, ctx: &ReadCtx<'_>, ty: &str, key: &str) -> Result<Option<Id>> {
        let Some(id) = self.links.get(&(ty.to_string(), key.to_string())).copied() else {
            return Ok(None);
        };
        self.items(ctx, ty)?;
        Ok(self.get(ty, &id).map(|i| i.id))
    }

    /// Records the link of a row key to an object.
    pub fn set_link(&mut self, ctx: &mut WriteCtx<'_>, ty: &str, key: &str, id: Id) -> Result<()> {
        let k = (ty.to_string(), key.to_string());
        if self.links.get(&k) == Some(&id) {
            return Ok(());
        }
        links::save(
            ctx,
            Ref::new(self.org_id),
            ty,
            key,
            &id,
            links::BatchId(self.batch),
        )?;
        self.links.insert(k, id);
        Ok(())
    }

    /// The id to show in the report: objects created by a preview do not exist.
    pub fn shown(&self, id: Option<Id>) -> Option<Id> {
        id.filter(|i| !(self.req.preview && self.created.contains(i)))
    }

    fn remember(&mut self, ty: &str, item: CatalogItem) {
        let list = self.cache.entry(ty.to_string()).or_default();
        match list.iter_mut().find(|i| i.id == item.id) {
            Some(slot) => *slot = item,
            None => list.push(item),
        }
    }

    /// Saves an item in a savepoint; an engine error becomes an issue of the row.
    pub fn save(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        ty: &str,
        input: CatalogItemInput,
        place: &Place,
    ) -> std::result::Result<CatalogItem, Issue> {
        let new = input.id.is_none();
        if new && self.report.created() >= crate::read::limits::MAX_CREATED {
            return Err(place.at(
                "too_many_objects",
                "за один раз можна створити не більше 50 000 елементів довідників — розділіть файли",
            ));
        }
        let saved = ctx.savepoint(|c| c.save_catalog_item(ty, input));
        match saved {
            Ok(item) => {
                if new {
                    self.created.insert(item.id);
                }
                self.remember(ty, item.clone());
                Ok(item)
            }
            Err(Error::Validation { messages }) => {
                let text = messages
                    .iter()
                    .map(|m| m.message.clone())
                    .collect::<Vec<_>>()
                    .join("; ");
                Err(place.at("catalog_error", text))
            }
            Err(e) => Err(place.at("catalog_error", e.to_string())),
        }
    }

    /// The data of a new card: the fields of the file over the ones the program derives.
    pub(super) fn card_data(&self, ty: &str, d: &Desired) -> Map<String, Value> {
        let mut data = d.defaults.clone();
        data.extend(d.data.clone());
        if org_scoped(ty) {
            data.write(ORG, Ref::new(self.org_id));
        }
        data
    }

    /// Creates an object referenced by a balance row (an item of the report, `row` = the row of
    /// the balances, `source` = the value of the subconto).
    pub fn create_ref(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        ty: &str,
        place: &Place,
        source: &str,
        d: Desired,
    ) -> std::result::Result<Id, Issue> {
        let data = self.card_data(ty, &d);
        let changes = self.changes_of_new(ctx, ty, &d.name, &data);
        let item = self.save(
            ctx,
            ty,
            CatalogItemInput {
                code: d.code,
                name: Some(d.name.clone()),
                data: Some(data),
                ..Default::default()
            },
            place,
        )?;
        let id = item.id;
        self.report.item(ItemRecord {
            id: self.shown(Some(id)),
            changes,
            ..ItemRecord::of(place, ty, "create", source, &item.name)
        });
        Ok(id)
    }

    fn label(ctx: &ReadCtx<'_>, ty: &str, field: &str) -> String {
        if field == "name" {
            return "Найменування".into();
        }
        if field == "code" {
            return "Код".into();
        }
        ctx.app()
            .catalog_meta(ty)
            .and_then(|m| m.fields.iter().find(|f| f.name == field))
            .map(|f| f.label.clone())
            .unwrap_or_else(|| field.to_string())
    }

    /// A value as the accountant reads it: references by name, enumerations by label,
    /// booleans as «Так» / «Ні».
    fn display(ctx: &ReadCtx<'_>, ty: &str, field: &str, v: &Value) -> Value {
        let meta = ctx.app().catalog_meta(ty);
        let f = meta.and_then(|m| m.fields.iter().find(|f| f.name == field));
        if let Some(address) = f.filter(|f| f.kind == FieldKind::CostAddress && v.is_object()) {
            return json!(Self::address_text(ctx, address, v));
        }
        match v {
            Value::String(s) if f.is_some_and(|f| f.kind == FieldKind::Ref) && !s.is_empty() => {
                json!(ctx.repr(s).unwrap_or_else(|_| s.clone()))
            }
            Value::String(s) if f.is_some_and(|f| f.kind == FieldKind::Enum) => {
                // saturate: a value of a field without a label shows as itself
                json!(f.map(|f| f.enum_label(s).to_string()).unwrap_or_default())
            }
            Value::Bool(b) => json!(if *b { "Так" } else { "Ні" }),
            other @ (Value::Null
            | Value::String(_)
            | Value::Number(_)
            | Value::Array(_)
            | Value::Object(_)) => other.clone(),
        }
    }

    /// A cost address in words: «93, стаття витрат «Амортизація»».
    fn address_text(ctx: &ReadCtx<'_>, field: &FieldMeta, address: &Value) -> String {
        let part_text = |part: &FieldMeta| {
            let path = format!("/{}", part.name.replace('.', "/"));
            let value = address.pointer(&path)?.as_str()?;
            if part.name == ADDRESS_ACCOUNT {
                return Some(value.to_string());
            }
            let name = ctx.repr(value).ok()?;
            Some(format!("{} «{name}»", part.label.to_lowercase()))
        };
        let parts: Vec<String> = field.parts.iter().filter_map(part_text).collect();
        parts.join(", ")
    }

    /// A value for `to` / `from` / `file` / `base`: references and cost addresses are given in words,
    /// other values as they are stored («6», `true`).
    fn value_of(ctx: &ReadCtx<'_>, ty: &str, field: &str, v: &Value) -> Value {
        let shown = Self::display(ctx, ty, field, v);
        let in_words = ctx
            .app()
            .catalog_meta(ty)
            .and_then(|m| m.fields.iter().find(|f| f.name == field))
            .is_some_and(|f| [FieldKind::Ref, FieldKind::CostAddress].contains(&f.kind));
        if let Value::String(_) = shown
            && in_words
        {
            shown
        } else {
            v.clone()
        }
    }

    /// Returns a value as the text the wizard shows.
    fn text_of(ctx: &ReadCtx<'_>, ty: &str, field: &str, v: Option<&Value>) -> String {
        match v.map(|v| Self::display(ctx, ty, field, v)) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => s,
            Some(other) => other.to_string(),
        }
    }

    pub(super) fn changes_of_new(
        &self,
        ctx: &ReadCtx<'_>,
        ty: &str,
        name: &str,
        data: &Map<String, Value>,
    ) -> Vec<FieldChange> {
        let mut out = vec![FieldChange {
            field: "name".into(),
            label: "Найменування".into(),
            from: Value::Null,
            to: json!(name),
            text: name.to_string(),
        }];
        for (k, v) in data {
            if k == ORG.name() || is_empty(Some(v)) {
                continue;
            }
            out.push(FieldChange {
                field: k.clone(),
                label: Self::label(ctx, ty, k),
                from: Value::Null,
                to: Self::value_of(ctx, ty, k, v),
                text: Self::text_of(ctx, ty, k, Some(v)),
            });
        }
        out
    }

    /// Creates the item of a sheet row or updates the matched one by the policy; returns the
    /// record of the report (not yet added) and the id.
    pub fn upsert(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        at: UpsertAt<'_>,
        d: Desired,
        found: Option<Found>,
        link_key: Option<&str>,
    ) -> (Option<Id>, ItemRecord) {
        let UpsertAt { ty, place, text } = at;
        let mut rec = ItemRecord::of(place, ty, "create", text, &d.name);
        let saved = match found {
            None => self.create(ctx, at, d, &mut rec),
            Some(found) => {
                rec.matched_by = Some(found.by.to_string());
                self.update(ctx, at, &d, &found.id, &mut rec)
            }
        };
        match saved {
            Ok(item) => {
                rec.name = item.name.clone();
                rec.id = self.shown(Some(item.id));
                if let Some(k) = link_key
                    && let Err(e) = self.set_link(ctx, ty, k, item.id)
                {
                    rec.message = Some(e.to_string());
                }
                (Some(item.id), rec)
            }
            Err(issue) => {
                rec.action = "error".into();
                rec.message = Some(issue.message.clone());
                self.report.error(issue);
                (None, rec)
            }
        }
    }

    fn create(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        at: UpsertAt<'_>,
        d: Desired,
        rec: &mut ItemRecord,
    ) -> std::result::Result<CatalogItem, Issue> {
        let data = self.card_data(at.ty, &d);
        rec.changes = self.changes_of_new(&ctx.read(), at.ty, &d.name, &data);
        self.save(
            ctx,
            at.ty,
            CatalogItemInput {
                code: d.code,
                name: Some(d.name),
                data: Some(data),
                ..Default::default()
            },
            at.place,
        )
    }

    /// Puts the row over the stored card. A card that nothing changes is not saved.
    fn update(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        at: UpsertAt<'_>,
        d: &Desired,
        id: &Id,
        rec: &mut ItemRecord,
    ) -> std::result::Result<CatalogItem, Issue> {
        let base = match self.get(at.ty, id) {
            Some(item) => item.clone(),
            None => ctx
                .read()
                .catalog_item(id)
                .map_err(|e| at.place.at("catalog_error", e.to_string()))?,
        };
        rec.name = base.name.clone();

        let merged = Merged::of(&ctx.read(), at.ty, &base, d, self.req.options.update);
        rec.changes = merged.changes;
        rec.conflicts = merged.conflicts;
        if rec.changes.is_empty() {
            rec.action = "match".into();
            return Ok(base);
        }
        rec.action = "update".into();
        self.save(
            ctx,
            at.ty,
            CatalogItemInput {
                id: Some(*id),
                code: Some(merged.code),
                name: Some(merged.name),
                data: Some(merged.data),
                ..Default::default()
            },
            at.place,
        )
    }
}

/// A stored card with the values of a row put over it by the update policy.
struct Merged {
    policy: Policy,
    name: String,
    code: String,
    data: Map<String, Value>,
    changes: Vec<FieldChange>,
    conflicts: Vec<FieldConflict>,
}

impl Merged {
    fn of(ctx: &ReadCtx<'_>, ty: &str, base: &CatalogItem, d: &Desired, policy: Policy) -> Self {
        let mut merged = Merged {
            policy,
            name: base.name.clone(),
            code: base.code.clone(),
            data: base.data.clone(),
            changes: Vec::new(),
            conflicts: Vec::new(),
        };
        merged.put_name(base, d);
        merged.put_code(base, d);
        for (field, value) in &d.data {
            merged.put_field(ctx, ty, field, value);
        }
        merged
    }

    /// Records the value of the file as a change of the card or as a conflict with it. `true` if the
    /// policy takes the value: always, or only into a blank field.
    fn takes(&mut self, blank: bool, change: FieldChange) -> bool {
        let takes = match self.policy {
            Policy::Overwrite => true,
            Policy::FillEmpty => blank,
            Policy::Never => return false,
        };
        if takes {
            self.changes.push(change);
        } else {
            self.conflicts.push(FieldConflict {
                field: change.field,
                label: change.label,
                file: change.to,
                base: change.from,
            });
        }
        takes
    }

    fn put_name(&mut self, base: &CatalogItem, d: &Desired) {
        if d.name.is_empty() || normalize_name(&d.name) == normalize_name(&base.name) {
            return;
        }
        let change = FieldChange {
            field: "name".into(),
            label: "Найменування".into(),
            from: json!(base.name),
            to: json!(d.name),
            text: d.name.clone(),
        };
        if self.takes(false, change) {
            self.name.clone_from(&d.name);
        }
    }

    fn put_code(&mut self, base: &CatalogItem, d: &Desired) {
        let Some(code) = d
            .code
            .as_ref()
            .filter(|c| !c.is_empty() && **c != base.code)
        else {
            return;
        };
        let filled = base.code.is_empty() && matches!(self.policy, Policy::FillEmpty);
        let change = FieldChange {
            field: "code".into(),
            label: "Код".into(),
            from: if filled {
                Value::Null
            } else {
                json!(base.code)
            },
            to: json!(code),
            text: code.clone(),
        };
        if self.takes(base.code.is_empty(), change) {
            self.code.clone_from(code);
        }
    }

    /// A field of the card. A blank value of the file says nothing, and a blank flag of the card is
    /// «Ні», not a field to fill.
    fn put_field(&mut self, ctx: &ReadCtx<'_>, ty: &str, field: &str, value: &Value) {
        if is_empty(Some(value)) {
            return;
        }
        let stored = self.data.get(field).cloned();
        let blank = is_empty(stored.as_ref());
        let unchanged = if value.is_boolean() && blank {
            same(Some(&json!(false)), Some(value))
        } else {
            same(stored.as_ref(), Some(value))
        };
        if unchanged {
            return;
        }

        let change = FieldChange {
            field: field.to_string(),
            label: Run::label(ctx, ty, field),
            from: stored
                .as_ref()
                .map(|b| Run::value_of(ctx, ty, field, b))
                // saturate: a value missing from the card compares as null
                .unwrap_or(Value::Null),
            to: Run::value_of(ctx, ty, field, value),
            text: format!(
                "{} → {}",
                Run::text_of(ctx, ty, field, stored.as_ref()),
                Run::text_of(ctx, ty, field, Some(value))
            ),
        };
        if self.takes(blank && !value.is_boolean(), change) {
            self.data.insert(field.to_string(), value.clone());
        }
    }
}

/// An item of the database matched with a row of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub id: Id,
    /// What they matched by, as the report shows it: `link`, `code`, `iban`, `name`…
    pub by: &'static str,
}

impl Found {
    pub fn by(id: Id, by: &'static str) -> Self {
        Found { id, by }
    }
}

/// The target of [`Run::upsert`] for an item of a sheet row: its catalog type, the location of the
/// row in the files and the text the item came from.
#[derive(Debug, Clone, Copy)]
pub struct UpsertAt<'a> {
    pub ty: &'a str,
    pub place: &'a Place,
    /// The text of the row the item comes from.
    pub text: &'a str,
}
