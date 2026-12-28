//! The documents written under another tax status than the one in force on their date: a
//! registration as a VAT payer (or its cancellation, a change of the system) entered later than its
//! date leaves the earlier documents as they were computed, «Без ПДВ» in their «Ціни» included. A
//! person is a VAT payer from the date of the registration (п. 183.9 ПКУ), so the supplies from
//! that date have liabilities (п. 187.1).
//!
//! What a document was written under comes from the history of versions: the versions of «Податковий
//! статус» known at the moment its body was written, against the status in force on its date now. A
//! repost that keeps the body does not count as writing it. Such a document is saved again, with its
//! derived fields and amounts, when it is reposted ([`crate::document::StaleDocuments`]).

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use chrono::NaiveDate;
use kernel::{Id, Timeline};

use super::{StatusVersion, TAX_STATUS_CODE, TaxStatusHeader, TaxStatusRecord, kind_of};
use crate::accounting::tax_profile::history::DatedTaxStatus;
use crate::audit::diff::load_doc_version;
use crate::ctx::ReadCtx;
use crate::document::StaleScope;
use crate::error::{Error, Result};
use crate::kinds::Organization;
use crate::platform::sql::Sql;
use crate::typed::{AnyDocRef, FieldSet, Kind};

/// A document written under another status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Former {
    pub(crate) id: Id,
    pub(crate) date: NaiveDate,
}

/// A stored document and the moment its body was written.
struct Written {
    id: Id,
    doc_type: String,
    date: NaiveDate,
    at: String,
}

/// Whether a document of `org` was created no later than the last write of a status of `org`. It
/// holds whenever [`written_before_a_status`] has something to list: a body is not written before
/// its document is created, and the row of a status is stamped right before its version, with no
/// other document written in between. The usual organization has its status first, so the answer is
/// no and the versions of its documents are not read.
fn a_status_follows_a_document(ctx: &ReadCtx<'_>, org: &Id) -> Result<bool> {
    let mut stmt = ctx.conn().prepare_cached(
        "SELECT 1 FROM pri_core_documents
          WHERE org_id = ?1 AND type <> ?2
            AND created_at <= (SELECT MAX(updated_at) FROM pri_core_documents
                                WHERE org_id = ?1 AND type = ?2)",
    )?;
    Ok(stmt.exists(rusqlite::params![org, TAX_STATUS_CODE])?)
}

/// The documents of `scope` written before the last change of a status of `org`, in the order of
/// their moments; none for an organization without «Податковий статус».
fn written_before_a_status(ctx: &ReadCtx<'_>, org: &Id, scope: StaleScope) -> Result<Vec<Written>> {
    // One document is found by its id, for less than the question about all of them.
    if matches!(scope, StaleScope::Posted { .. }) && !a_status_follows_a_document(ctx, org)? {
        return Ok(Vec::new());
    }

    let filter = match scope {
        StaleScope::Document(_) => Sql::lit("d.id = ?3"),
        StaleScope::Posted { .. } => Sql::lit(
            "d.status = 'POSTED' AND ?3 IS NULL AND d.date >= COALESCE(?4, '') \
             AND d.date <= COALESCE(?5, '9999')",
        ),
    };
    let (one, from, to) = match scope {
        StaleScope::Document(id) => (Some(id), None, None),
        StaleScope::Posted { from, to } => (None, from, to),
    };

    // The body of a version that repeats another one was written with that one (`same_as`).
    let mut stmt = ctx.conn().prepare_cached(&format!(
        "SELECT d.id, d.type, d.date, w.changed_at
           FROM pri_core_documents d
           JOIN pri_core_document_versions v ON v.doc_id = d.id AND v.version = d.version
           JOIN pri_core_document_versions w
             ON w.doc_id = d.id AND w.version = COALESCE(v.same_as, v.version)
          WHERE d.org_id = ?1 AND d.type <> ?2 AND ({})
            AND ?4 IS ?4 AND ?5 IS ?5
            AND w.changed_at < (SELECT MAX(c.changed_at)
                                  FROM pri_core_documents s
                                  JOIN pri_core_document_versions c ON c.doc_id = s.id
                                 WHERE s.org_id = ?1 AND s.type = ?2)
          ORDER BY d.date, d.seq",
        filter.sql_text()
    ))?;

    let rows = stmt.query_map(
        rusqlite::params![
            org,
            TAX_STATUS_CODE,
            one,
            from.map(|d| d.to_string()),
            to.map(|d| d.to_string())
        ],
        |r| {
            Ok((
                r.get::<_, Id>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        },
    )?;
    rows.map(|r| {
        let (id, doc_type, date, at) = r?;
        let date = kernel::parse_date(&date)
            .map_err(|e| Error::internal(format!("документ {id}: дата «{date}»: {e}")))?;
        Ok(Written {
            id,
            doc_type,
            date,
            at,
        })
    })
    .collect()
}

/// A version of a document «Податковий статус» and when it was written.
struct Change {
    at: String,
    doc: Id,
    version: i64,
}

/// The versions of the status documents of `org`, in the order they were written.
fn changes(ctx: &ReadCtx<'_>, org: &Id) -> Result<Vec<Change>> {
    let mut stmt = ctx.conn().prepare_cached(
        "SELECT c.changed_at, c.doc_id, c.version
           FROM pri_core_documents s
           JOIN pri_core_document_versions c ON c.doc_id = s.id
          WHERE s.org_id = ?1 AND s.type = ?2
          ORDER BY c.changed_at, c.doc_id, c.version",
    )?;
    let rows = stmt.query_map(rusqlite::params![org, TAX_STATUS_CODE], |r| {
        Ok(Change {
            at: r.get(0)?,
            doc: r.get(1)?,
            version: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The status timeline as the first `known` changes gave it.
fn timeline_after(
    ctx: &ReadCtx<'_>,
    org: &Id,
    changes: &[Change],
    known: usize,
) -> Result<Timeline<StatusVersion>> {
    let mut last: BTreeMap<Id, i64> = BTreeMap::new();
    for c in changes.iter().take(known) {
        last.insert(c.doc, c.version);
    }
    let mut records: Vec<(NaiveDate, TaxStatusRecord)> = Vec::new();
    for (doc, version) in last {
        let body = load_doc_version(ctx, &doc, version)?;
        if !body.is_posted() {
            continue;
        }
        records.push((
            body.date,
            TaxStatusRecord {
                doc: AnyDocRef(doc),
                header: TaxStatusHeader::read(&body.header)?,
            },
        ));
    }
    // The order of the register: the date, then the document.
    records.sort_by_key(|(date, r)| (*date, r.doc.0));
    super::timeline_of(kind_of(ctx, org)?, records)
}

/// The status on `date` by a timeline; the fields of the card on a day it does not cover.
fn status_of(
    timeline: &Timeline<StatusVersion>,
    card: DatedTaxStatus,
    date: NaiveDate,
) -> DatedTaxStatus {
    match timeline.on(date).filter(|v| v.value().covers(date)) {
        Some(version) => DatedTaxStatus::of_tax(version.value().tax),
        None => card,
    }
}

/// The documents of `scope` written under another tax system or VAT status than those in force on
/// their date, in the order of their moments. A document of the program itself (the closing) is
/// rebuilt by its module and is not listed.
pub(crate) fn former(ctx: &ReadCtx<'_>, org: &Id, scope: StaleScope) -> Result<Vec<Former>> {
    let written = written_before_a_status(ctx, org, scope)?;
    if written.is_empty() {
        return Ok(Vec::new());
    }

    let card = DatedTaxStatus::of_card(&ctx.catalog_item_of(Organization::CODE, org)?.data)?;
    let changes = changes(ctx, org)?;
    let now = super::timeline(ctx, org)?;
    let mut then: BTreeMap<usize, Option<Timeline<StatusVersion>>> = BTreeMap::new();

    let mut out = Vec::new();
    for w in written {
        if ctx
            .app()
            .document_meta(&w.doc_type)
            .is_none_or(|m| m.system)
        {
            continue;
        }

        let known = changes.partition_point(|c| c.at <= w.at);
        let then = match then.entry(known) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                // A status of an old version that the rules of today reject tells nothing about
                // what the document was written under: the document is looked at.
                e.insert(match timeline_after(ctx, org, &changes, known) {
                    Ok(t) => Some(t),
                    Err(e) if e.is_fatal() => return Err(e),
                    Err(_unreadable) => None,
                })
            }
        };
        let same = then
            .as_ref()
            .is_some_and(|t| status_of(t, card, w.date) == status_of(&now, card, w.date));
        if !same {
            out.push(Former {
                id: w.id,
                date: w.date,
            });
        }
    }
    Ok(out)
}
