//! What the cards of a catalog were at an earlier moment, for a reader that keeps a result computed
//! from them (a closing step, [`crate::ClosingStep::changed_cards`]): the cards changed since, each
//! as it was then ([`CardHistory::changed`]).
//!
//! The journal of changes says which cards changed (`pri_core_audit_entries`, by catalog and
//! number), the versions of a card what it was (`pri_core_catalog_versions`; the first change of a
//! card keeps the state before it too). Both are append-only.

use kernel::Id;
use rusqlite::OptionalExtension;

use super::AuditEntity;
use crate::catalog::CatalogItem;
use crate::ctx::ReadCtx;
use crate::error::Result;

/// The cards as they were at one moment: after an entry of the journal of changes, or, if the
/// moment has no entry, after a time.
pub struct CardHistory<'c, 'r> {
    ctx: &'c ReadCtx<'r>,
    /// The last entry of the journal before the moment (`0`: the time decides).
    entry: i64,
    /// The time of the moment (blank: the entry decides).
    at: String,
}

/// A card changed since the moment.
#[derive(Debug, Clone)]
pub struct PastCard {
    /// The card now.
    pub now: CatalogItem,
    pub then: CardThen,
    /// Who changed it last, if the journal names the user, and when (UTC).
    pub by: Option<String>,
    pub at: String,
}

/// What a card was at the moment.
#[derive(Debug, Clone)]
pub enum CardThen {
    /// It did not exist yet.
    Absent,
    Was(Box<CatalogItem>),
    /// The history has no such version.
    Unknown,
}

impl CardThen {
    /// The card as it was; `None` if it did not exist or is not known.
    pub fn item(&self) -> Option<&CatalogItem> {
        match self {
            CardThen::Was(item) => Some(item),
            CardThen::Absent | CardThen::Unknown => None,
        }
    }
}

impl<'c, 'r> CardHistory<'c, 'r> {
    /// The cards as they were after the entry `entry` of the journal.
    pub(crate) fn after_entry(ctx: &'c ReadCtx<'r>, entry: i64) -> Self {
        CardHistory {
            ctx,
            entry,
            at: String::new(),
        }
    }

    /// The cards as they were at `at` (UTC, as the journal writes it).
    pub(crate) fn after_moment(ctx: &'c ReadCtx<'r>, at: &str) -> Self {
        CardHistory {
            ctx,
            entry: 0,
            at: at.to_string(),
        }
    }

    pub fn ctx(&self) -> &'c ReadCtx<'r> {
        self.ctx
    }

    /// The cards of `catalog` changed since the moment, by id: those of `org`, or of every
    /// organization for a catalog they share (`None`). A card marked for deletion is among them.
    pub fn changed(&self, catalog: &str, org: Option<&Id>) -> Result<Vec<PastCard>> {
        // The answer rests on the cards of the catalog: each entry of the journal read here is a
        // change of one of them.
        self.ctx.cards_read(catalog, org);
        // The first change since the moment gives the version before it, the last one its author.
        let mut stmt = self.ctx.conn().prepare_cached(
            "SELECT c.entity_id, c.first, o.user_name, l.at
               FROM (SELECT a.entity_id, min(a.version) AS first, max(a.id) AS last
                       FROM pri_core_audit_entries a
                      WHERE a.entity = ?1 AND a.object_type = ?2 AND a.id > ?3 AND a.at > ?4
                        AND a.version IS NOT NULL
                      GROUP BY a.entity_id) c
               JOIN pri_core_audit_entries l ON l.id = c.last
               LEFT JOIN pri_core_audit_operations o ON o.id = l.op_id
              ORDER BY c.entity_id",
        )?;
        let changes = stmt
            .query_map(
                rusqlite::params![AuditEntity::Catalog.code(), catalog, self.entry, self.at],
                |r| {
                    Ok((
                        r.get::<_, Id>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut out = Vec::new();
        for (id, first, by, at) in changes {
            // A card deleted for good was in no book, so nothing was computed from it.
            let Some(now) = self.ctx.catalog_item_opt(&id)? else {
                continue;
            };
            if org.is_some() && now.org.as_ref() != org {
                continue;
            }
            out.push(PastCard {
                then: self.before(&id, first)?,
                now,
                by,
                at,
            });
        }
        Ok(out)
    }

    /// The card `id` before its version `version`.
    fn before(&self, id: &Id, version: i64) -> Result<CardThen> {
        if version <= 1 {
            return Ok(CardThen::Absent);
        }
        let earlier = version - 1;
        let body: Option<String> = self
            .ctx
            .conn()
            .prepare_cached(
                "SELECT body FROM pri_core_catalog_versions WHERE item_id = ?1 AND version = ?2",
            )?
            .query_row(rusqlite::params![id, earlier], |r| r.get(0))
            .optional()?;
        Ok(match body {
            Some(text) => {
                let mut item: CatalogItem = serde_json::from_str(&text)?;
                item.version = earlier;
                CardThen::Was(Box::new(item))
            }
            None => CardThen::Unknown,
        })
    }
}
