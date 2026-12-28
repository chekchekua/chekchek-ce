//! The report of a run, the same for `migration.preview` and `migration.import`, and
//! its `hash`.

use indexmap::IndexMap;
use module_sdk_ledger::kernel::words;
use module_sdk_ledger::kernel::{Amount, Id, Qty};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use module_sdk_ledger::notice::NoticeCatalog;

pub use crate::notices::MigrationNotice;

/// An error or a warning of a run.
#[derive(Debug, Clone, Default, Serialize, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MigrationIssue")]
pub struct Issue {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    pub message: String,
}

/// A warning of a run: an [`Issue`] with a code from the [`MigrationNotice`] catalogue, the only
/// shape that [`Report::notice`] takes. Its place (the file, the row, the account) is set as for
/// any issue.
#[derive(Debug, Clone, PartialEq)]
pub struct Noticed(Issue);

impl Noticed {
    /// The warning `code` with the place and the message of `issue`.
    pub fn of(code: MigrationNotice, issue: Issue) -> Self {
        Noticed(Issue {
            code: code.code().to_string(),
            ..issue
        })
    }

    /// The warning `code` of the whole run (no file, no row).
    pub fn new(code: MigrationNotice, message: impl Into<String>) -> Self {
        Noticed::of(
            code,
            Issue {
                message: message.into(),
                ..Default::default()
            },
        )
    }
}

impl std::ops::Deref for Noticed {
    type Target = Issue;
    fn deref(&self) -> &Issue {
        &self.0
    }
}

impl std::ops::DerefMut for Noticed {
    fn deref_mut(&mut self) -> &mut Issue {
        &mut self.0
    }
}

/// Where a row of the files is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    pub file: String,
    pub sheet: usize,
    pub row: usize,
}

impl Place {
    /// «<файл>, рядок <N>: »
    pub fn prefix(&self) -> String {
        format!("{}, рядок {}: ", self.file, self.row)
    }

    pub fn issue(&self, code: &str, message: impl Into<String>) -> Issue {
        Issue {
            code: code.to_string(),
            file: Some(self.file.clone()),
            sheet: Some(self.sheet),
            row: Some(self.row),
            message: message.into(),
            ..Default::default()
        }
    }

    /// An issue whose text starts with «<файл>, рядок <N>: ».
    pub fn at(&self, code: &str, text: impl AsRef<str>) -> Issue {
        self.issue(code, format!("{}{}", self.prefix(), text.as_ref()))
    }

    /// The warning `code` of the row: the place of [`Place::issue`].
    pub fn notice(&self, code: MigrationNotice, message: impl Into<String>) -> Noticed {
        Noticed::of(code, self.issue("", message))
    }

    /// The row's warning `code`, with a text that starts with «<файл>, рядок <N>: »
    /// ([`Place::at`]).
    pub fn notice_at(&self, code: MigrationNotice, text: impl AsRef<str>) -> Noticed {
        Noticed::of(code, self.at("", text))
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MigrationFieldChange")]
pub struct FieldChange {
    pub field: String,
    pub label: String,
    pub from: Value,
    pub to: Value,
    /// The change as the accountant reads it (labels of enumerations, «Так» / «Ні»).
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MigrationFieldConflict")]
pub struct FieldConflict {
    pub field: String,
    pub label: String,
    pub file: Value,
    pub base: Value,
}

/// A row of a catalog sheet or an object created from a balance row.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MigrationItem")]
pub struct ItemRecord {
    pub file: String,
    pub sheet: usize,
    pub row: usize,
    #[serde(rename = "type")]
    pub object_type: String,
    /// `create`, `update`, `match`, `duplicate`, `skip`, `error`
    pub action: String,
    /// The text in the file that the item comes from (not a reference: the key stays `source`).
    #[serde(rename = "source")]
    pub source_text: String,
    pub name: String,
    pub matched_by: Option<String>,
    pub id: Option<Id>,
    pub changes: Vec<FieldChange>,
    pub conflicts: Vec<FieldConflict>,
    pub duplicate_of: Option<usize>,
    pub message: Option<String>,
    /// The owner of a contract.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterparty: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterparty_matched_by: Option<String>,
}

impl ItemRecord {
    /// The record of the row at `place`; what the action does not have stays blank.
    pub(crate) fn of(place: &Place, ty: &str, action: &str, source: &str, name: &str) -> Self {
        ItemRecord {
            file: place.file.clone(),
            sheet: place.sheet,
            row: place.row,
            object_type: ty.to_string(),
            action: action.to_string(),
            source_text: source.to_string(),
            name: name.to_string(),
            matched_by: None,
            id: None,
            changes: Vec::new(),
            conflicts: Vec::new(),
            duplicate_of: None,
            message: None,
            counterparty: None,
            counterparty_matched_by: None,
        }
    }
}

/// One line of the account map.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MigrationAccountLine")]
pub struct AccountLine {
    pub from: String,
    /// The analytics the line is for, on an account of the simplified chart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub from_name: Option<String>,
    pub to: Option<String>,
    /// `user`, `skip`, `same`, `parent`, `tax` (the tax's settlement account), `analytics` (an
    /// account of the simplified chart by the analytics of its rows), `choose` (the analytics does
    /// not say: the accountant chooses one of `choices`), `error`
    pub rule: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    pub sub: Option<Value>,
    pub dr: Amount,
    pub cr: Amount,
}

/// The balance of one of our accounts in the documents; currency sums are kept per currency.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MigrationAccountTotal")]
pub struct AccountTotal {
    pub account: String,
    pub dr: Amount,
    pub cr: Amount,
    pub qty: Option<Qty>,
    /// Rows in a foreign currency, by currency.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub currencies: Vec<CurrencyTotal>,
}

/// Rows of an account in one currency.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MigrationCurrencyTotal")]
pub struct CurrencyTotal {
    pub currency: String,
    pub dr: Amount,
    pub cr: Amount,
    /// Dt − Ct in the currency.
    pub cur_amount: module_sdk_ledger::kernel::CurAmount,
}

#[derive(Debug, Clone, Serialize, Default, JsonSchema)]
#[schemars(rename = "MigrationDocAccounts")]
pub struct DocAccounts {
    pub added: Vec<String>,
    pub replaced: Vec<String>,
    pub kept: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[schemars(rename = "MigrationDocument")]
pub struct DocReport {
    #[serde(rename = "type")]
    pub doc_type: String,
    /// `create`, `update`, `unchanged`; `withdraw`: the deletion mark, because the replaced balances
    /// have fewer batches of the stock
    pub action: String,
    pub id: Option<Id>,
    pub number: Option<String>,
    pub accounts: DocAccounts,
}

#[derive(Debug, Clone, Serialize, Default, JsonSchema)]
#[schemars(rename = "MigrationBalances")]
pub struct Balances {
    pub dr: Amount,
    pub cr: Amount,
    pub difference: Amount,
    pub accounts: Vec<AccountTotal>,
    pub documents: Vec<DocReport>,
}

/// Counts of one object type.
#[derive(Debug, Clone, Copy, Default, Serialize, JsonSchema)]
#[schemars(rename = "MigrationCounts")]
pub struct Counts {
    pub create: u32,
    pub update: u32,
    #[serde(rename = "match")]
    pub matched: u32,
    pub duplicate: u32,
    pub skip: u32,
}

/// Object types of the summary, in its order.
pub const TYPES: &[&str] = &[
    "counterparty",
    "contract",
    "item",
    "unit",
    "warehouse",
    "person",
    "employee",
    "division",
    "position",
    "fixed_asset",
    "bank_account",
    "cash_desk",
];

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub date: Option<chrono::NaiveDate>,
    pub counts: IndexMap<String, Counts>,
    pub items: Vec<ItemRecord>,
    pub account_map: Vec<AccountLine>,
    pub balances: Balances,
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
    /// Engine errors that decide the error code of an import (1002 of a locked period).
    pub period_lock: Option<module_sdk_ledger::Error>,
}

impl Report {
    pub fn new() -> Self {
        let mut r = Report::default();
        for t in TYPES {
            r.counts.insert((*t).to_string(), Counts::default());
        }
        r
    }

    /// Records an item and counts its action.
    pub fn item(&mut self, rec: ItemRecord) {
        let c = self.counts.entry(rec.object_type.clone()).or_default();
        match rec.action.as_str() {
            "create" => c.create += 1,
            "update" => c.update += 1,
            "match" => c.matched += 1,
            "duplicate" => c.duplicate += 1,
            "skip" => c.skip += 1,
            _ => {}
        }
        self.items.push(rec);
    }

    pub fn error(&mut self, issue: Issue) {
        if !self.errors.contains(&issue) {
            self.errors.push(issue);
        }
    }

    /// The changes of a created card that a later step of the run has completed (the stock account
    /// by the balances).
    pub fn changes_of_created(&mut self, ty: &str, name: &str, changes: Vec<FieldChange>) {
        let record = self
            .items
            .iter_mut()
            .find(|i| i.action == "create" && i.object_type == ty && i.name == name);
        if let Some(record) = record {
            record.changes = changes;
        }
    }

    /// Adds a catalogue warning once.
    pub fn notice(&mut self, w: Noticed) {
        if !self.warnings.contains(&w.0) {
            self.warnings.push(w.0);
        }
    }

    /// Whether a warning of this code (and account) was given already (for «one per
    /// account» warnings).
    pub fn warned(&self, code: MigrationNotice, account: Option<&str>) -> bool {
        self.warnings.iter().any(|w| {
            w.code == code.code() && (account.is_none() || w.account.as_deref() == account)
        })
    }

    pub fn conflicts(&self) -> usize {
        self.items.iter().map(|i| i.conflicts.len()).sum()
    }

    pub fn created(&self) -> u32 {
        self.counts.values().map(|c| c.create).sum()
    }

    fn summary(&self) -> Summary {
        Summary {
            counts: self.counts.clone(),
            errors: self.errors.len(),
            warnings: self.warnings.len(),
            conflicts: self.conflicts(),
        }
    }

    /// The report with its hash (`migration.preview`, `migration.import`).
    pub fn to_output(&self) -> MigrationReport {
        let mut out = MigrationReport {
            date: self.date,
            summary: self.summary(),
            items: self.items.clone(),
            account_map: self.account_map.clone(),
            balances: self.balances.clone(),
            errors: self.errors.clone(),
            warnings: self.warnings.clone(),
            hash: String::new(),
            batch: None,
        };
        out.hash = hash(&json!(out));
        out
    }
}

/// The counts of a run: by object type (`counterparty`, `contract`, `item`, …) and the numbers
/// of errors, warnings and conflicts.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[schemars(rename = "MigrationSummary")]
pub struct Summary {
    #[serde(flatten)]
    pub counts: IndexMap<String, Counts>,
    pub errors: usize,
    pub warnings: usize,
    pub conflicts: usize,
}

/// The report of a run: what would be (preview) or was (import) created, matched and
/// posted, the account map, the balances, the errors and warnings, and `hash` — the plan the
/// import must find unchanged (`expectedHash`).
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MigrationReport {
    pub date: Option<chrono::NaiveDate>,
    pub summary: Summary,
    pub items: Vec<ItemRecord>,
    pub account_map: Vec<AccountLine>,
    pub balances: Balances,
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
    /// SHA-256 of the report without ids and numbers: the same files give the same one while the
    /// database does not change.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hash: String,
    /// `migration.import`: the batch in the migration journal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch: Option<Id>,
}

/// The length of an id as text.
const ID_LEN: usize = 36;

fn is_uuid(s: &str) -> bool {
    s.len() == ID_LEN && s.as_bytes().get(8) == Some(&b'-') && Id::parse(s).is_ok()
}

/// The text without the ids inside it (a value of the card that has no words of its own).
fn without_ids(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    loop {
        if let Some((id, tail)) = rest.split_at_checked(ID_LEN)
            && is_uuid(id)
        {
            rest = tail;
            continue;
        }
        let mut chars = rest.chars();
        let Some(c) = chars.next() else { break };
        out.push(c);
        rest = chars.as_str();
    }
    out
}

/// Whether the value says nothing of the plan: it is blank or it is only an id. An object of the run
/// has an id in an import and none in a preview, so the two are the same.
fn is_blank_or_id(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => is_uuid(s),
        Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => false,
    }
}

/// Removes what differs between a preview and an import of the same plan: the ids and the numbers of
/// the objects and the documents, wherever the report has them. A run gives its new objects new ids,
/// so no id may tell one plan from another; the names, the actions and the amounts do.
fn canonical(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(k, _)| !matches!(k.as_str(), "id" | "number" | "hash"))
                .filter(|(_, v)| !is_blank_or_id(v))
                .map(|(k, v)| (k.clone(), canonical(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        Value::String(s) => Value::String(without_ids(s)),
        other @ (Value::Null | Value::Bool(_) | Value::Number(_)) => other.clone(),
    }
}

/// SHA-256 of the canonical JSON of the report without ids, numbers and time.
pub fn hash(report: &Value) -> String {
    hex::encode(Sha256::digest(canonical(report).to_string().as_bytes()))
}

/// «1 помилка», «4 помилки», «9 помилок».
pub fn errors_text(n: usize) -> String {
    words::counted(n, ["помилка", "помилки", "помилок"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_forms() {
        assert_eq!(errors_text(1), "1 помилка");
        assert_eq!(errors_text(4), "4 помилки");
        assert_eq!(errors_text(9), "9 помилок");
        assert_eq!(errors_text(11), "11 помилок");
        assert_eq!(errors_text(21), "21 помилка");
        assert_eq!(errors_text(22), "22 помилки");
        assert_eq!(errors_text(12), "12 помилок");
    }

    /// A report of the objects and the documents of a run.
    fn plan(items: Value, documents: Value) -> Value {
        json!({"items": items, "documents": documents})
    }

    #[test]
    fn hash_ignores_ids_and_numbers() {
        let a = plan(
            json!([{"id": Id::new(), "name": "x", "counterparty": Id::new().to_string()}]),
            json!([{"number": "ВЗ-000001", "action": "create"}]),
        );
        let b = plan(
            json!([{"id": null, "name": "x", "counterparty": Id::new().to_string()}]),
            json!([{"number": null, "action": "create"}]),
        );
        assert_eq!(hash(&a), hash(&b));
        let c = plan(
            json!([{"id": null, "name": "y"}]),
            json!([{"action": "create"}]),
        );
        assert_ne!(hash(&a), hash(&c));
    }

    /// A contract of a counterparty that the same run creates: the preview has no id to show for the
    /// owner, the import has one.
    #[test]
    fn hash_does_not_tell_an_id_from_no_id() {
        let preview = plan(
            json!([{"type": "contract", "name": "№ 1", "matchedBy": "link"}]),
            json!([]),
        );
        let import = plan(
            json!([{"type": "contract", "name": "№ 1", "matchedBy": "link",
                    "counterparty": Id::new().to_string()}]),
            json!([]),
        );
        assert_eq!(hash(&preview), hash(&import));
    }

    /// An id inside a text or an analytics block is an id too; the words around it are the plan.
    #[test]
    fn hash_ignores_ids_inside_texts() {
        let of = |account: &str| {
            let id = Id::new().to_string();
            json!({"text": format!("рахунок {account}, підрозділ {id}: «Цех»"),
                   "to": {"account": account, "analytics": {"division": id}}})
        };
        assert_eq!(hash(&of("23")), hash(&of("23")));
        assert_ne!(hash(&of("23")), hash(&of("91")));
        assert_eq!(
            without_ids("Склад № 1 — «Основний»"),
            "Склад № 1 — «Основний»"
        );
    }
}
