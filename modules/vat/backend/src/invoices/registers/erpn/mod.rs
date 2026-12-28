//! ERPN state of issued tax invoices and adjustments (`pri_vat_erpn_statuses`) and its history
//! (`pri_vat_erpn_log_entries`, the «receipts» of the simulator).

pub mod data_table;
pub mod deadline_lines;
pub mod demo_model;
pub mod penalty;
pub mod requisites;
pub mod simulator;
pub mod status_lines;

use chrono::NaiveDate;
use module_sdk_ledger::meta::derived::{BASIS, DERIVED, MANUAL};
use module_sdk_ledger::own;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::retired_unit_codes;
use schemars::JsonSchema;
use serde::Serialize;

use crate::model::rates::ua_date;
use crate::model::schema::{ERPN_LOG_ENTRIES, ERPN_STATUSES};

/// State of a document in the (simulated) Unified Register of Tax Invoices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schemars(rename = "VatErpnStatus")]
pub enum ErpnStatus {
    /// Not submitted yet: the state the posting of the document writes.
    NotSubmitted,
    Registered,
    /// Registration suspended (Порядок 1165); needs an explanation.
    Suspended,
    /// Not accepted (receipt 1): fix the document and submit again.
    Rejected,
    /// An adjustment decreasing liabilities waits for the buyer's registration.
    AwaitingBuyer,
}

/// The document states stored in the register (`pri_vat_erpn_statuses.status`): an open list (a new
/// state may be added to the register) and the only place where their codes are written. Every
/// state is stored: posting a document writes «не подано», and a submission replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum ErpnStored {
    #[value(code = "NOT_SUBMITTED")]
    NotSubmitted,
    #[value(code = "REGISTERED")]
    Registered,
    #[value(code = "SUSPENDED")]
    Suspended,
    #[value(code = "REJECTED")]
    Rejected,
    #[value(code = "AWAITING_BUYER")]
    AwaitingBuyer,
}

impl ErpnStatus {
    /// Every state, in the order of the form.
    pub const ALL: [ErpnStatus; 5] = [
        ErpnStatus::NotSubmitted,
        ErpnStatus::Registered,
        ErpnStatus::Suspended,
        ErpnStatus::Rejected,
        ErpnStatus::AwaitingBuyer,
    ];

    /// The states of a document that is not registered: what the deadlines of the registration
    /// and «Реєстрацію зупинено» read ([`unregistered`], by the index `(org_id, status)`).
    pub const UNREGISTERED: [ErpnStatus; 4] = [
        ErpnStatus::NotSubmitted,
        ErpnStatus::Suspended,
        ErpnStatus::Rejected,
        ErpnStatus::AwaitingBuyer,
    ];

    /// The stored state ([`ErpnStored`]).
    pub fn stored(self) -> ErpnStored {
        match self {
            ErpnStatus::NotSubmitted => ErpnStored::NotSubmitted,
            ErpnStatus::Registered => ErpnStored::Registered,
            ErpnStatus::Suspended => ErpnStored::Suspended,
            ErpnStatus::Rejected => ErpnStored::Rejected,
            ErpnStatus::AwaitingBuyer => ErpnStored::AwaitingBuyer,
        }
    }

    pub fn code(self) -> &'static str {
        self.stored().code()
    }

    pub fn label(self) -> &'static str {
        match self {
            ErpnStatus::NotSubmitted => "Не подано на реєстрацію",
            ErpnStatus::Registered => "Зареєстровано",
            ErpnStatus::Suspended => "Реєстрацію зупинено",
            ErpnStatus::Rejected => "Не прийнято",
            ErpnStatus::AwaitingBuyer => "Очікує реєстрації покупцем",
        }
    }

    /// The state of a submitted document, or `None` if it was not submitted.
    pub fn submitted(self) -> Option<Submitted> {
        match self {
            ErpnStatus::NotSubmitted => None,
            ErpnStatus::Registered => Some(Submitted::Registered),
            ErpnStatus::Suspended => Some(Submitted::Suspended),
            ErpnStatus::Rejected => Some(Submitted::Rejected),
            ErpnStatus::AwaitingBuyer => Some(Submitted::AwaitingBuyer),
        }
    }

    /// Whether the document content is frozen (it is in the register or under review).
    pub fn freezes_document(self) -> bool {
        self.submitted().is_some_and(Submitted::freezes_document)
    }
}

/// The state of a document submitted to ЄРПН, either sent by the simulator or recorded from
/// M.E.Doc. This is the only definition of «подано»: a stored state of this type ([`submission`]).
/// A posted document that was never sent has the state «не подано», written by its posting, which
/// is not a [`Submitted`], so the compiler does not let a submission carry it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submitted {
    Registered,
    Suspended,
    Rejected,
    AwaitingBuyer,
}

impl Submitted {
    pub fn status(self) -> ErpnStatus {
        match self {
            Submitted::Registered => ErpnStatus::Registered,
            Submitted::Suspended => ErpnStatus::Suspended,
            Submitted::Rejected => ErpnStatus::Rejected,
            Submitted::AwaitingBuyer => ErpnStatus::AwaitingBuyer,
        }
    }

    pub fn code(self) -> &'static str {
        self.status().code()
    }

    pub fn label(self) -> &'static str {
        self.status().label()
    }

    /// Whether the document content is frozen (it is in the register or under review).
    pub fn freezes_document(self) -> bool {
        match self {
            Submitted::Registered | Submitted::Suspended | Submitted::AwaitingBuyer => true,
            Submitted::Rejected => false,
        }
    }
}

impl From<ErpnStored> for ErpnStatus {
    fn from(s: ErpnStored) -> ErpnStatus {
        match s {
            ErpnStored::NotSubmitted => ErpnStatus::NotSubmitted,
            ErpnStored::Registered => ErpnStatus::Registered,
            ErpnStored::Suspended => ErpnStatus::Suspended,
            ErpnStored::Rejected => ErpnStatus::Rejected,
            ErpnStored::AwaitingBuyer => ErpnStatus::AwaitingBuyer,
        }
    }
}

impl From<Submitted> for ErpnStatus {
    fn from(s: Submitted) -> ErpnStatus {
        s.status()
    }
}

/// The stored ЄРПН state of a submitted document.
#[derive(Debug, Clone, PartialEq)]
pub struct Submission {
    pub doc_id: Id,
    pub status: Submitted,
    pub reason: String,
    pub submitted_at: NaiveDate,
    pub registered_at: Option<NaiveDate>,
    pub reg_number: Option<String>,
    pub explanation: Option<String>,
    pub snapshot: String,
}

/// What the register keeps of a submitted document: the content that must not change after the
/// submission, and the requisites it was submitted with ([`requisites`]).
pub fn snapshot(doc: &Document, requisites: &requisites::Requisites) -> Result<String> {
    let mut kept = content(doc);
    kept[requisites::KEY] = serde_json::to_value(requisites)?;
    Ok(kept.to_string())
}

/// Content of a document that must not change after submission.
fn content(doc: &Document) -> Value {
    // The marks of derived fields («змінено вручну», the values the rules gave) are not part of the
    // document's content: a resave that only records them changes nothing that was registered.
    let strip = |map: &Row| -> Row {
        let mut m = map.clone();
        m.remove(MANUAL);
        m.remove(DERIVED);
        m.remove(BASIS);
        m
    };
    let tables: serde_json::Map<String, Value> = doc
        .tables
        .iter()
        .map(|(name, rows)| {
            let rows: Vec<Value> = rows.iter().map(|r| Value::Object(strip(r))).collect();
            (name.clone(), Value::Array(rows))
        })
        .collect();
    json!({"date": doc.date, "number": doc.number, "header": strip(&doc.header), "tables": tables})
}

fn now_ts(ctx: &WriteCtx<'_>) -> String {
    ctx.app().now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// A document's submission: its stored state, if it is anything other than «не подано» (the state
/// its posting writes). `None` if it was never submitted, posted or not.
pub fn submission(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc_id: &Id,
) -> Result<Option<Submission>> {
    ctx.own_tables().first(
        "SELECT doc_id, status, reason, submitted_at, registered_at, reg_number, explanation, snapshot
             FROM pri_vat_erpn_statuses WHERE doc_id = ?1 AND status <> ?2",
        own::params![doc_id, ErpnStatus::NotSubmitted.code()],
        submission_row,
    )
}

/// [`submission`] of a document of `org`. The row is read as the organization's (`own_tables_of`; a
/// row moves with its document, [`keep_in_step`]), because a remembered read of the deadlines is
/// scoped to its organization (Memo).
pub fn submission_in(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    doc: module_sdk_ledger::typed::AnyDocRef,
) -> Result<Option<Submission>> {
    let not_submitted = ErpnStatus::NotSubmitted.code();
    ctx.own_tables_of(org).first(
        "SELECT doc_id, status, reason, submitted_at, registered_at, reg_number, explanation, snapshot
             FROM pri_vat_erpn_statuses WHERE org_id = :org AND doc_id = :doc AND status <> :status",
        &[(":doc", &doc.0), (":status", &not_submitted)],
        submission_row,
    )
}

fn submission_row(r: &own::Row<'_>) -> Result<Submission> {
    let status = r.code::<ErpnStored>(1)?;
    let status = ErpnStatus::from(status).submitted().ok_or_else(|| {
        Error::internal(format!("«{}» — не стан поданого документа", status.code()))
    })?;
    Ok(Submission {
        doc_id: r.get(0)?,
        status,
        reason: r.get(2)?,
        submitted_at: r.get(3)?,
        registered_at: r.get(4)?,
        reg_number: r.get(5)?,
        explanation: r.get(6)?,
        snapshot: r.get(7)?,
    })
}

/// The documents of `org` registered in ЄРПН on `from..=to`, found by the registration date index.
/// With it a return for the period takes the decreasing adjustments by their registration without
/// reading every adjustment in the history.
pub fn registered_between(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<Id>> {
    // The rows of the organization (`own_tables_of`): a remembered read is of its organization.
    let registered = ErpnStored::Registered.code();
    ctx.own_tables_of(org).rows(
        "SELECT doc_id FROM pri_vat_erpn_statuses
          WHERE org_id = :org AND registered_at >= :first AND registered_at <= :last
            AND status = :status
          ORDER BY doc_id",
        &[(":first", &from), (":last", &to), (":status", &registered)],
        |r| r.get(0),
    )
}

/// When the state of a document was stored (a timestamp of the journal).
fn stored_at(ctx: &dyn module_sdk_ledger::BoundedReads, doc_id: &Id) -> Result<Option<String>> {
    ctx.own_tables().first(
        "SELECT updated_at FROM pri_vat_erpn_statuses WHERE doc_id = ?1",
        own::params![doc_id],
        |r| r.get(0),
    )
}

/// Status of a document (`NotSubmitted` when it was never submitted).
pub fn status_of(ctx: &dyn module_sdk_ledger::BoundedReads, doc_id: &Id) -> Result<ErpnStatus> {
    Ok(submission(ctx, doc_id)?
        .map(|r| r.status.status())
        // saturate: a document never submitted has no record: «не подано»
        .unwrap_or(ErpnStatus::NotSubmitted))
}

/// The stored state of a document as it is, or `None` if there is no row (a draft, or an unposted
/// document never submitted). Only the rule that checks the rows ([`crate::control::rules::state`])
/// reads the row itself; every other reader asks for the [`submission`].
pub(crate) fn stored_status(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc_id: &Id,
) -> Result<Option<ErpnStatus>> {
    ctx.own_tables().first(
        "SELECT status FROM pri_vat_erpn_statuses WHERE doc_id = ?1",
        own::params![doc_id],
        |r| Ok(r.code::<ErpnStored>(0)?.into()),
    )
}

/// An organization's documents that are not registered in ЄРПН (not submitted, suspended, not
/// accepted or awaiting the buyer: [`ErpnStatus::UNREGISTERED`]), with their states. The cost is
/// O(the result), by the index `pri_vat_erpn_statuses__ix_org (org_id, status)`. A posted document
/// gets its row from the posting ([`keep_in_step`]), so every posted document that is not
/// registered is here. An unposted one can appear only with a submission state (not accepted).
pub(crate) fn unregistered(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
) -> Result<Vec<(Id, ErpnStatus)>> {
    let [a, b, c, d] = ErpnStatus::UNREGISTERED.map(ErpnStatus::code);
    // Reads the organization's rows (`own_tables_of`): the panel's remembered read of the deadlines
    // is scoped to its organization (Memo).
    ctx.own_tables_of(org).rows(
        "SELECT doc_id, status FROM pri_vat_erpn_statuses
          WHERE org_id = :org AND status IN (:a, :b, :c, :d)",
        &[(":a", &a), (":b", &b), (":c", &c), (":d", &d)],
        |r| Ok((r.get(0)?, r.code::<ErpnStored>(1)?.into())),
    )
}

/// Keeps the state «не подано» in step with the books, in the posting's transaction
/// (`engine::document::DocumentType::after` of the tax invoice and the adjustment). A posted
/// document not marked for deletion has a row, «не подано» unless it was submitted; an unposted or
/// marked one has no «не подано» row. This never touches a submission state: only [`store`] (the
/// simulator, M.E.Doc) changes it. Both writes are single statements on the key under the call's
/// write lock (`BEGIN IMMEDIATE`), so a posting and a submission on another connection never lose
/// each other's state: the submission comes either before (the posting keeps it, `DO NOTHING`
/// except for the organization) or after (it replaces «не подано»). The module's rows are written
/// through the writer for the module's own tables as state that no reader across documents sees
/// (`keep_rows_of`: [`submission`] skips «не подано», and the registrations of a period read only
/// `REGISTERED`), from the document date.
///
/// A document moved to another organization takes its row with it (`SET org_id`) or, if saved
/// unposted, removes the row from its previous organization. Either way the row leaves that
/// organization, so it is noted there too (`WriteCtx::note_own_left`), from the very beginning
/// because the date the document had is unknown here (more expensive, never wrong; moving a posted
/// tax invoice between organizations is rare).
pub(crate) fn keep_in_step(ctx: &mut WriteCtx<'_>, doc: &Document) -> Result<()> {
    let not_submitted = ErpnStatus::NotSubmitted.code();
    let from = ChangeFrom::Date(doc.date);
    let table = ERPN_STATUSES;
    let left = if doc.is_posted() && !doc.deletion_mark {
        let now = now_ts(ctx);
        ctx.keep_rows_of(table, doc, from, |rows| {
            let left = row_left(rows, doc, None)?;
            rows.execute(
                "INSERT INTO pri_vat_erpn_statuses(doc_id, org_id, status, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(doc_id) DO UPDATE SET org_id = excluded.org_id
                  WHERE pri_vat_erpn_statuses.org_id <> excluded.org_id",
                own::params![doc.id, doc.org, not_submitted, now],
            )?;
            Ok(left)
        })?
    } else {
        ctx.keep_rows_of(table, doc, from, |rows| {
            let left = row_left(rows, doc, Some(not_submitted))?;
            rows.execute(
                "DELETE FROM pri_vat_erpn_statuses WHERE doc_id = ?1 AND status = ?2",
                own::params![doc.id, not_submitted],
            )?;
            Ok(left)
        })?
    };
    if let Some(left) = left {
        // The row left the organization in `left`; note it so that its readers see the change (no
        // statement: the write is above).
        ctx.note_own_left(table, &left)?;
    }
    Ok(())
}

/// The organization of `doc`'s row (with state `status`, if given) if it is not the document's
/// organization, that is, when the document was moved to another organization ([`keep_in_step`]).
fn row_left(rows: &own::Writer<'_>, doc: &Document, status: Option<&str>) -> Result<Option<Id>> {
    rows.first(
        "SELECT org_id FROM pri_vat_erpn_statuses
          WHERE doc_id = ?1 AND org_id <> ?2 AND (?3 IS NULL OR status = ?3)",
        own::params![doc.id, doc.org, status],
        |r| r.get(0),
    )
}

/// Stores the state of a submission and appends a history record (a receipt).
pub fn store(ctx: &mut WriteCtx<'_>, org: &Id, rec: &Submission, action: &str) -> Result<()> {
    let now = now_ts(ctx);
    // saturate: a record not registered yet is dated by its submission
    let on = rec.registered_at.unwrap_or(rec.submitted_at);
    // The state of a submission changes what a month's supplies read (a decreasing adjustment
    // counts in the month of its date or of its registration), and so the ст. 199 ПКУ share of
    // every purchase of that month and later. So the change is recorded from the first day of the
    // earlier month, for every key of the readers across documents (`write_rows_of`).
    let doc = ctx.document(&rec.doc_id)?;
    let from =
        ChangeFrom::Date(module_sdk_ledger::kernel::Period::of(doc.date.min(on)).first_day());
    ctx.write_rows_of(ERPN_STATUSES, &doc, from, |rows| {
                rows.execute(
                    "INSERT INTO pri_vat_erpn_statuses(doc_id, org_id, status, reason, submitted_at, registered_at, reg_number,
                                                 explanation, snapshot, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                     ON CONFLICT(doc_id) DO UPDATE SET org_id = excluded.org_id, status = excluded.status,
                         reason = excluded.reason, submitted_at = excluded.submitted_at,
                         registered_at = excluded.registered_at, reg_number = excluded.reg_number,
                         explanation = excluded.explanation, snapshot = excluded.snapshot,
                         updated_at = excluded.updated_at",
                    own::params![
                        rec.doc_id,
                        org,
                        rec.status.code(),
                        rec.reason,
                        rec.submitted_at,
                        rec.registered_at,
                        rec.reg_number,
                        rec.explanation,
                        rec.snapshot,
                        now
                    ],
                )
    })?;
    ctx.write_rows(ERPN_LOG_ENTRIES, Some(org), from, |rows| {
                rows.execute(
                    "INSERT INTO pri_vat_erpn_log_entries(doc_id, on_date, action, status, reason, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    own::params![rec.doc_id, on, action, rec.status.code(), rec.reason, now],
                )
    })?;
    ctx.notify(
        module_sdk_ledger::audit::AuditEntity::Document,
        rec.doc_id,
        "CHANGED",
    );
    Ok(())
}

/// Seeder `vat.retired_unit_codes`: the content kept at the submission follows the documents, whose
/// codes of the retired column «VIN / IMEI» moved into the descriptions of the rows or the comment
/// ([`module_sdk_ledger::vat::retired_unit_codes`]); otherwise [`check_unchanged`] would take every
/// such document for a changed one.
pub(crate) fn move_unit_codes(ctx: &mut WriteCtx<'_>) -> Result<()> {
    let kept: Vec<(Id, String)> = ctx.read().own_tables().rows(
        "SELECT doc_id, snapshot FROM pri_vat_erpn_statuses
         WHERE instr(snapshot, '\"unitCodes') > 0 ORDER BY doc_id",
        own::params![],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    for (id, snapshot) in kept {
        let mut content: Value = serde_json::from_str(&snapshot)?;
        if let Some(header) = content["header"].as_object_mut() {
            header.remove("unitCodesShown");
        }
        for row in content["tables"]
            .as_object_mut()
            .into_iter()
            .flat_map(|tables| tables.values_mut())
            .filter_map(Value::as_array_mut)
            .flatten()
            .filter_map(Value::as_object_mut)
        {
            if retired_unit_codes::corrects_a_row(row) {
                retired_unit_codes::drop_codes(row);
            } else {
                retired_unit_codes::to_description(row);
            }
            row.remove(MANUAL);
            row.remove(BASIS);
        }
        let doc = ctx.document(&id)?;
        ctx.keep_rows_of(ERPN_STATUSES, &doc, ChangeFrom::Date(doc.date), |rows| {
            rows.execute(
                "UPDATE pri_vat_erpn_statuses SET snapshot = ?2 WHERE doc_id = ?1",
                own::params![id, content.to_string()],
            )
        })?;
    }
    Ok(())
}

/// History of receipts of a document, oldest first: `(date, action, status, reason)`.
pub fn history(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc_id: &Id,
) -> Result<Vec<(NaiveDate, String, ErpnStatus, String)>> {
    // Reads the module's own log by the document key.
    ctx.own_tables().rows(
        "SELECT on_date, action, status, reason FROM pri_vat_erpn_log_entries WHERE doc_id = ?1 ORDER BY id",
        own::params![doc_id],
        |r| {
            let status = r.code::<ErpnStored>(2)?.into();
            Ok((r.get(0)?, r.get(1)?, status, r.get(3)?))
        },
    )
}

/// A readable description of an ERPN state that freezes the document
/// ([`Submitted::freezes_document`]), or `None` if the state does not freeze it.
fn frozen_state(rec: &Submission) -> Option<String> {
    match rec.status {
        Submitted::Registered => Some(format!(
            "зареєстровано в ЄРПН{}",
            rec.registered_at
                .map(|d| format!(" {}", ua_date(d)))
                // saturate: no date: the text names none
                .unwrap_or_default()
        )),
        Submitted::Suspended => Some("реєстрацію зупинено, документ на розгляді".to_string()),
        Submitted::AwaitingBuyer => Some("надіслано покупцю на реєстрацію".to_string()),
        Submitted::Rejected => None,
    }
}

/// Fails when a document registered in ЄРПН (or under review, or awaiting the buyer) is about
/// to be unposted or marked for deletion: the register already holds it.
pub fn check_can_unpost(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    what: &str,
) -> Result<()> {
    let Some(rec) = submission(ctx, &doc.id)? else {
        return Ok(());
    };
    let Some(state) = frozen_state(&rec) else {
        return Ok(());
    };
    Err(Error::business(format!(
        "{what} {} {state}: скасувати проведення або позначити документ на вилучення не можна. Для виправлення складіть розрахунок коригування.",
        doc.number,
    )))
}

/// Fails when a submitted document was changed after submission (registered, suspended or
/// awaiting the buyer). Reposting an unchanged document is allowed.
pub fn check_unchanged(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    what: &str,
) -> Result<()> {
    let Some(rec) = submission(ctx, &doc.id)? else {
        return Ok(());
    };
    let Some(state) = frozen_state(&rec) else {
        return Ok(());
    };
    let mut stored: Value = serde_json::from_str(&rec.snapshot)?;
    if let Some(kept) = stored.as_object_mut() {
        kept.remove(requisites::KEY);
    }
    if stored == content(doc) {
        return Ok(());
    }
    Err(Error::business(format!(
        "{what} {} {state}: змінювати документ не можна. Для виправлення складіть розрахунок коригування.",
        doc.number
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_codes_round_trip() {
        for s in ErpnStatus::ALL {
            assert_eq!(ErpnStatus::from(s.stored()), s);
            assert_eq!(ErpnStored::parse(s.code()), Some(s.stored()));
            assert!(!s.label().is_empty());
            assert_eq!(serde_json::to_value(s).unwrap(), json!(s.code()));
            // A submitted state maps to the same state, and «не подано» to none.
            assert_eq!(
                s.submitted().map(Submitted::status),
                (s != ErpnStatus::NotSubmitted).then_some(s)
            );
            // The deadlines read every state except «зареєстровано».
            assert_eq!(
                ErpnStatus::UNREGISTERED.contains(&s),
                s != ErpnStatus::Registered,
                "{s:?}"
            );
        }
        assert!(ErpnStatus::Registered.freezes_document());
        assert!(!ErpnStatus::Rejected.freezes_document());
        assert!(!ErpnStatus::NotSubmitted.freezes_document());
    }
}
