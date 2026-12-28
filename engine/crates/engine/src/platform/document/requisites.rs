//! The requisites of the parties that a document prints with: those of the cards at the moment the
//! document was drawn up, not of the cards now.
//!
//! A drawn-up document does not change because a card has changed (Закон № 996-XIV ст. 9 ч. 7:
//! protection from «несанкціонованому та непомітному виправленню записів у первинних документах»;
//! Положення № 88 п. 4.1, 4.10). The technical mark of the moment is the first posting: the
//! operation of the journal that made the first `POST` version ([`CardsAt`]). A repost does not move
//! it. Only an action of the accountant does ([`WriteCtx::refresh_requisites`],
//! `doc.requisites.refresh`): it adds a row to [`TABLE`], so the state before it stays in the
//! history, and changes neither the document nor its entries, so it works in a closed month.
//!
//! * [`PartyRequisites::fixed`]: names, codes, the branch, the signatories. They print as they were
//!   then, blank ones too.
//! * [`PartyRequisites::dated`]: what the card keeps by date (the VAT status of a counterparty). It
//!   prints as it was too, but a later change of it is no news about the document.
//! * [`PartyRequisites::fillable`]: the address, the phone, the bank details, which the law does not
//!   require. A group of them that was blank then is filled in from the card now; a filled one stays.
//!
//! A card made after the document takes its first version. A document never posted, and one whose
//! first posting has no operation in the journal, prints with the cards now; so does a document
//! whose type keeps its requisites itself ([`crate::document::DocumentType::keeps_own_requisites`]:
//! a tax invoice has those of its registration).

use crate::audit::AuditEntity;
use crate::audit::diff;
use crate::platform::write_guard;
use chrono::NaiveDate;
use kernel::Id;
use rusqlite::{OptionalExtension, params};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use store::table;
use store::table::Table;

use crate::catalog::CatalogItem;
use crate::ctx::{ReadCtx, WriteCtx, now_ts};
use crate::document::{DocVersionAction, Document};
use crate::error::{Error, Result};
use crate::fields::Fields as _;
use crate::meta::{FieldKind, RefKind};

/// The moments at which the accountant refreshed the requisites of a document from the cards: the
/// operation of the journal, who and when. Append-only, so every earlier state can be printed and
/// shown. Newer than the freeze of epoch 9 (migration `engine_e9_004`).
pub const TABLE: Table = table! {
    tier: Primary, owner: core, entity: document_requisites,
    columns: {
        doc_id: Text [references(pri_core_documents(id))],
        op_id: Integer,
        user_id: Text,
        changed_at: Text,
    },
    primary_key: [doc_id, op_id],
    mutability: [AppendOnly],
    refusal: "Історію реквізитів документа не можна змінювати або видаляти",
    writer: Documents,
};

/// The action of the journal record of a refresh.
pub const REFRESH_ACTION: &str = "REFRESH_REQUISITES";

/// The fields of a card that a document prints as the requisites of a party. The module of the
/// catalog declares them ([`crate::app::AppBuilder::party_requisites`]); the name of the card is
/// always one of the fixed.
#[derive(Debug, Clone)]
pub struct PartyRequisites {
    pub catalog: &'static str,
    /// Never changed or filled in without an action of the accountant.
    pub fixed: Vec<&'static str>,
    /// As [`PartyRequisites::fixed`], without a notice about a later change.
    pub dated: Vec<&'static str>,
    /// Groups of details filled in together from the card now when the whole group was blank.
    pub fillable: Vec<Vec<&'static str>>,
}

/// The declared requisites of the catalogs.
#[derive(Default)]
pub(crate) struct PartyCards(Vec<PartyRequisites>);

impl crate::app::AppBuilder {
    /// Declares which fields of the cards of a catalog are the requisites of a party.
    pub(crate) fn party_requisites(&mut self, requisites: PartyRequisites) -> &mut Self {
        self.slot_mut::<PartyCards>().0.push(requisites);
        self
    }
}

/// The moment whose cards a document prints with: an operation of the journal of changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
pub struct CardsAt(i64);

/// A requisite that the card now has different from the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequisiteChange {
    /// The card: the organization or a party of the document.
    pub card: Id,
    pub catalog: String,
    /// The name of the card now.
    pub card_name: String,
    pub field: String,
    pub label: String,
    /// The value the document prints, as text.
    pub printed: String,
    /// The value of the card now, as text.
    pub current: String,
}

/// A requisite of a document that its type keeps itself
/// ([`crate::document::DocumentType::kept_requisites`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptRequisite {
    /// The card it was taken from: the organization or a party of the document.
    pub card: Id,
    /// The field of the card.
    pub field: &'static str,
    /// The value the document prints.
    pub printed: String,
    /// The value it would print by the card now.
    pub current: String,
}

/// One refresh of the requisites of a document in its history.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RequisitesRefresh {
    pub at: String,
    pub user: crate::audit::diff::UserRef,
    /// What the refresh replaced: `printed` is the value before it, `current` after.
    pub changes: Vec<RequisiteChange>,
}

/// The requisites of a document against the cards.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocumentRequisites {
    /// When the document took its requisites from the cards; none if it prints with the cards now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken_at: Option<String>,
    /// Whether the document keeps the requisites it was submitted with, so that no refresh from the
    /// cards changes them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
    /// What the cards have different now.
    pub changes: Vec<RequisiteChange>,
    /// The details that were blank then and print from the card now: an address, a phone, a bank
    /// account.
    pub filled: Vec<RequisiteChange>,
    /// The cards made after the date of the document: whether their requisites were right on that
    /// date is for the accountant to say.
    pub made_later: Vec<LaterCard>,
    /// The refreshes, the oldest first.
    pub history: Vec<RequisitesRefresh>,
}

/// A card of a party made after the date of the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LaterCard {
    pub card: Id,
    pub catalog: String,
    pub card_name: String,
    pub made_on: NaiveDate,
}

/// Whether a stored value of a card is blank.
fn blank(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        Some(Value::Object(o)) => o.values().all(|v| blank(Some(v))),
        Some(Value::Array(a)) => a.is_empty(),
        Some(Value::Bool(_) | Value::Number(_)) => false,
    }
}

/// What the print does with a group of details that was blank when the document was drawn up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Blank {
    /// Takes it from the card now.
    Filled,
    /// Leaves it blank.
    Kept,
}

/// Puts the value of `field` of `old` on the card `item`.
fn put_back(item: &mut CatalogItem, old: &CatalogItem, field: &str) {
    match old.data.get(field) {
        Some(v) => item.data.insert(field.to_string(), v.clone()),
        None => item.data.shift_remove(field),
    };
}

/// The card `now` with the requisites of `old`.
fn as_of(
    now: &CatalogItem,
    old: &CatalogItem,
    fields: &PartyRequisites,
    blanks: Blank,
) -> CatalogItem {
    let mut item = now.clone();
    item.name.clone_from(&old.name);
    for f in fields.fixed.iter().chain(&fields.dated) {
        put_back(&mut item, old, f);
    }
    for group in &fields.fillable {
        if blanks == Blank::Filled && group.iter().all(|f| blank(old.data.get(*f))) {
            continue;
        }
        for f in group {
            put_back(&mut item, old, f);
        }
    }
    item
}

/// A card of a party as it was when the document was drawn up, and as it is now.
struct PartyCard {
    now: CatalogItem,
    /// What the document prints.
    printed: CatalogItem,
    /// The same with the details that were blank then left blank.
    bare: CatalogItem,
}

/// The key of a field from its path in the difference of two cards (`data.fullName`).
fn field_of(path: &str) -> String {
    match path.strip_prefix("data.") {
        Some(key) => key.to_string(),
        None => path.to_string(),
    }
}

impl ReadCtx<'_> {
    /// The declared requisites of the cards of `catalog`.
    fn requisites_of(&self, catalog: &str) -> Option<&PartyRequisites> {
        self.app()
            .slot::<PartyCards>()?
            .0
            .iter()
            .find(|r| r.catalog == catalog)
    }

    /// The operations at which `doc` took its requisites: the first posting, then each refresh.
    fn requisite_moments(&self, doc: &Id) -> Result<Vec<CardsAt>> {
        let first: Option<Option<i64>> = self
            .conn()
            .prepare_cached(
                "SELECT op_id FROM pri_core_document_versions
                 WHERE doc_id = ?1 AND action = ?2 ORDER BY version LIMIT 1",
            )?
            .query_row(params![doc, DocVersionAction::Post.code()], |r| r.get(0))
            .optional()?;
        let mut out: Vec<CardsAt> = first.flatten().map(CardsAt).into_iter().collect();
        if out.is_empty() {
            return Ok(out);
        }
        let mut stmt = self.conn().prepare_cached(
            "SELECT op_id FROM pri_core_document_requisites WHERE doc_id = ?1 ORDER BY op_id",
        )?;
        for op in stmt.query_map([doc], |r| r.get(0))? {
            out.push(CardsAt(op?));
        }
        Ok(out)
    }

    /// The moment whose cards `doc` prints with; `None` means the cards now.
    pub fn cards_of_document(&self, doc: &Document) -> Result<Option<CardsAt>> {
        if let Ok(ty) = self.app().document_type(&doc.doc_type)
            && ty.keeps_own_requisites()
        {
            return Ok(None);
        }
        Ok(self.requisite_moments(&doc.id)?.pop())
    }

    /// The card `id` with the requisites it had at `ts` (a timestamp of the journal), its first
    /// version if it was made later.
    pub fn card_recorded_by(&self, id: &Id, ts: &str) -> Result<CatalogItem> {
        let op: Option<i64> = self
            .conn()
            .prepare_cached(
                "SELECT id FROM pri_core_audit_operations WHERE at <= ?1 ORDER BY id DESC LIMIT 1",
            )?
            .query_row([ts], |r| r.get(0))
            .optional()?;
        // Before the first operation of the journal the card has its first version.
        let at = match op {
            Some(op) => CardsAt(op),
            None => CardsAt(0),
        };
        self.card_at(id, at)
    }

    /// The cards of the parties of `doc` made after its date.
    fn cards_made_later(&self, doc: &Document) -> Result<Vec<LaterCard>> {
        let mut out = Vec::new();
        for id in self.party_cards(doc)? {
            let item = self.catalog_item(&id)?;
            let made_on: NaiveDate = self
                .conn()
                .prepare_cached(
                    "SELECT date(created_at) FROM pri_core_catalog_items WHERE id = ?1",
                )?
                .query_row([id], |r| r.get(0))?;
            if made_on > doc.date {
                out.push(LaterCard {
                    card: id,
                    catalog: item.catalog_type,
                    card_name: item.name,
                    made_on,
                });
            }
        }
        Ok(out)
    }

    /// The version of the card `id` at `at`, its first version if it was made later; none if the
    /// card has no recorded versions.
    fn card_version_at(&self, id: &Id, at: CardsAt) -> Result<Option<CatalogItem>> {
        // The version `INITIAL` (the state before the first recorded change) has no operation.
        let then: Option<String> = self
            .conn()
            .prepare_cached(
                "SELECT body FROM pri_core_catalog_versions
                 WHERE item_id = ?1 AND (op_id IS NULL OR op_id <= ?2)
                 ORDER BY version DESC LIMIT 1",
            )?
            .query_row(params![id, at.0], |r| r.get(0))
            .optional()?;
        let body = match then {
            Some(body) => Some(body),
            None => self
                .conn()
                .prepare_cached(
                    "SELECT body FROM pri_core_catalog_versions WHERE item_id = ?1
                     ORDER BY version LIMIT 1",
                )?
                .query_row([id], |r| r.get(0))
                .optional()?,
        };
        Ok(match body {
            Some(body) => Some(serde_json::from_str(&body)?),
            None => None,
        })
    }

    /// The card `id` at `at` and now. A card of a catalog without declared requisites, and one
    /// without recorded versions, is the same at any time.
    fn party_card(&self, id: &Id, at: CardsAt) -> Result<PartyCard> {
        let now = self.catalog_item(id)?;
        let old = match self.requisites_of(&now.catalog_type) {
            Some(fields) => self.card_version_at(id, at)?.map(|old| (old, fields)),
            None => None,
        };
        Ok(match old {
            Some((old, fields)) => PartyCard {
                printed: as_of(&now, &old, fields, Blank::Filled),
                bare: as_of(&now, &old, fields, Blank::Kept),
                now,
            },
            None => PartyCard {
                printed: now.clone(),
                bare: now.clone(),
                now,
            },
        })
    }

    /// The card `id` with the requisites it had at `at`, as a document drawn up then prints it.
    pub fn card_at(&self, id: &Id, at: CardsAt) -> Result<CatalogItem> {
        Ok(self.party_card(id, at)?.printed)
    }

    /// The cards whose requisites `doc` prints: its organization and the parties of its header.
    fn party_cards(&self, doc: &Document) -> Result<Vec<Id>> {
        let mut out = vec![doc.org];
        let Some(meta) = self.app().document_meta(&doc.doc_type) else {
            return Ok(out);
        };
        for f in &meta.fields {
            if f.kind != FieldKind::Ref || f.ref_kind == Some(RefKind::Document) {
                continue;
            }
            let party = f
                .ref_type
                .as_deref()
                .is_some_and(|t| self.requisites_of(t).is_some());
            if party
                && let Some(id) = doc.header.get_id(&f.name)?
                && !out.contains(&id)
            {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// How the card `new` differs from `old` in the requisites of a party.
    fn requisite_changes(
        &self,
        old: &CatalogItem,
        new: &CatalogItem,
        name: &str,
    ) -> Result<Vec<RequisiteChange>> {
        let d = diff::diff_catalog_items(self, old, new, Default::default(), Default::default())?;
        Ok(d.fields
            .into_iter()
            .map(|f| RequisiteChange {
                card: new.id,
                catalog: new.catalog_type.clone(),
                card_name: name.to_string(),
                field: field_of(&f.path),
                label: f.label,
                printed: f.before_text,
                current: f.after_text,
            })
            .collect())
    }

    /// What the cards now have different from the requisites `doc` prints; empty for a document that
    /// prints with the cards now.
    pub fn changed_requisites(&self, doc: &Document) -> Result<Vec<RequisiteChange>> {
        if let Some(changes) = self.changes_of_kept(doc)? {
            return Ok(changes);
        }
        match self.cards_of_document(doc)? {
            Some(at) => self.requisites_changed_since(doc, at),
            None => Ok(Vec::new()),
        }
    }

    /// What the cards now have different from the requisites that the type of `doc` keeps itself;
    /// `None` for a document that has none of its own.
    fn changes_of_kept(&self, doc: &Document) -> Result<Option<Vec<RequisiteChange>>> {
        let Ok(ty) = self.app().document_type(&doc.doc_type) else {
            return Ok(None);
        };
        let Some(kept) = ty.kept_requisites(self, doc)? else {
            return Ok(None);
        };
        let mut out = Vec::new();
        for r in kept {
            if r.printed == r.current {
                continue;
            }
            let card = self.catalog_item(&r.card)?;
            let label = self
                .app()
                .catalog_meta(&card.catalog_type)
                .and_then(|m| m.fields.iter().find(|f| f.name == r.field))
                .map_or_else(|| r.field.to_string(), |f| f.label.clone());
            out.push(RequisiteChange {
                card: r.card,
                catalog: card.catalog_type,
                card_name: card.name,
                field: r.field.to_string(),
                label,
                printed: r.printed,
                current: r.current,
            });
        }
        Ok(Some(out))
    }

    /// What the cards of the parties of `doc` have different now from its first posting, whatever
    /// the document prints with; empty for a document never posted.
    pub fn requisites_changed_since_posting(&self, doc: &Document) -> Result<Vec<RequisiteChange>> {
        match self.requisite_moments(&doc.id)?.first() {
            Some(at) => self.without_dated(self.requisites_changed_since(doc, *at)?),
            None => Ok(Vec::new()),
        }
    }

    fn requisites_changed_since(
        &self,
        doc: &Document,
        at: CardsAt,
    ) -> Result<Vec<RequisiteChange>> {
        let mut out = Vec::new();
        for id in self.party_cards(doc)? {
            let card = self.party_card(&id, at)?;
            out.extend(self.requisite_changes(&card.printed, &card.now, &card.now.name)?);
        }
        Ok(out)
    }

    /// [`ReadCtx::changed_requisites`] that the form of the document tells about: without what the
    /// cards keep by date.
    pub(crate) fn requisites_to_tell(&self, doc: &Document) -> Result<Vec<RequisiteChange>> {
        self.without_dated(self.changed_requisites(doc)?)
    }

    fn without_dated(&self, mut out: Vec<RequisiteChange>) -> Result<Vec<RequisiteChange>> {
        out.retain(|c| {
            self.requisites_of(&c.catalog)
                .is_none_or(|r| !r.dated.contains(&c.field.as_str()))
        });
        Ok(out)
    }

    /// The details of `doc` that were blank when it was drawn up and print from the cards now.
    fn filled_requisites(&self, doc: &Document) -> Result<Vec<RequisiteChange>> {
        let Some(at) = self.cards_of_document(doc)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for id in self.party_cards(doc)? {
            let card = self.party_card(&id, at)?;
            out.extend(self.requisite_changes(&card.bare, &card.printed, &card.now.name)?);
        }
        Ok(out)
    }

    /// The requisites of `doc` against the cards, with the history of the refreshes.
    pub fn document_requisites(&self, doc: &Document) -> Result<DocumentRequisites> {
        let moments = match self.cards_of_document(doc)? {
            Some(_) => self.requisite_moments(&doc.id)?,
            None => Vec::new(),
        };
        let taken_at = match moments.last() {
            Some(m) => self
                .conn()
                .query_row(
                    "SELECT at FROM pri_core_audit_operations WHERE id = ?1",
                    [m.0],
                    |r| r.get(0),
                )
                .optional()?,
            None => None,
        };
        Ok(DocumentRequisites {
            taken_at,
            fixed: self.changes_of_kept(doc)?.is_some(),
            changes: self.changed_requisites(doc)?,
            filled: self.filled_requisites(doc)?,
            made_later: self.cards_made_later(doc)?,
            history: self.refreshes(doc, &moments)?,
        })
    }

    /// The refreshes of the requisites of `doc`: what each of `moments` after the first changed.
    fn refreshes(&self, doc: &Document, moments: &[CardsAt]) -> Result<Vec<RequisitesRefresh>> {
        let mut history = Vec::new();
        for pair in moments.windows(2) {
            let [before, after] = pair else { continue };
            let (at, user): (String, Id) = self.conn().query_row(
                "SELECT changed_at, user_id FROM pri_core_document_requisites
                 WHERE doc_id = ?1 AND op_id = ?2",
                params![doc.id, after.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mut changes = Vec::new();
            for id in self.party_cards(doc)? {
                let old = self.card_at(&id, *before)?;
                let new = self.card_at(&id, *after)?;
                changes.extend(self.requisite_changes(&old, &new, &new.name)?);
            }
            history.push(RequisitesRefresh {
                at,
                user: diff::user_ref(self, Some(&user))?,
                changes,
            });
        }
        Ok(history)
    }
}

impl WriteCtx<'_> {
    /// Makes the stored document print with the requisites of the cards now. The document, its
    /// version and its entries stay as they are; the journal records what changed.
    pub fn refresh_requisites(&mut self, id: &Id) -> Result<Document> {
        let doc = self.document(id)?;

        if self.read().changes_of_kept(&doc)?.is_some() {
            return Err(Error::business(
                "Реквізити з карток не оновлюються: документ подано, і він друкується з реквізитами, з якими його подано".to_string(),
            ));
        }
        if self.read().cards_of_document(&doc)?.is_none() {
            return Err(Error::business(
                "Реквізити оновлювати не потрібно: документ не зберігає своїх, а друкується з реквізитами з карток".to_string(),
            ));
        }
        let changes = self.read().changed_requisites(&doc)?;
        if changes.is_empty() {
            return Err(Error::business(
                "Реквізити в картках такі самі, як у документі: оновлювати нічого".to_string(),
            ));
        }

        let op = self.audit_op_id()?;
        let user = self.actor().user_id;
        write_guard::platform_write(|| {
            self.conn().execute(
                "INSERT INTO pri_core_document_requisites(doc_id, op_id, user_id, changed_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![doc.id, op, user, now_ts()],
            )
        })?;

        let label = self.read().document_label(&doc);
        self.audit_entry(crate::audit::AuditEntry {
            action: REFRESH_ACTION,
            entity: AuditEntity::Document.into(),
            entity_id: doc.id.to_string(),
            object_type: doc.doc_type.clone(),
            label,
            org: Some(doc.org),
            version: Some(doc.version),
            // No date of the books: the refresh concerns no month (`causes` of a re-closing).
            details: json!({ "requisites": changes }),
        })?;
        Ok(doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_blank_address_of_parts_is_blank() {
        assert!(blank(None));
        assert!(blank(Some(&json!(" "))));
        assert!(blank(Some(&json!({"city": "", "zip": null}))));
        assert!(!blank(Some(&json!({"city": "Київ"}))));
        assert!(!blank(Some(&json!(false))));
    }

    #[test]
    fn the_migration_has_only_the_new_table() {
        assert_eq!(TABLE.name(), "pri_core_document_requisites");
    }
}
