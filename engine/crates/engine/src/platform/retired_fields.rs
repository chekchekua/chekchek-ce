//! The fields a release took out of the structures, in the databases whose stored bodies still hold
//! them. A save drops such a key from the body it writes (`meta::unknown_keys`), so what the
//! accountant typed there is moved once, by a seeder of the release
//! ([`crate::platform::app::Seed::changing_rows`]), to a field that stays.
//!
//! The rewritten object gets a new version, and the earlier ones keep the body they had. The books
//! are not touched: a rewrite changes no figure, so it reposts nothing and works in a closed
//! period.

use serde_json::json;

use crate::Result;
use crate::ctx::WriteCtx;
use crate::platform::app::App;
use crate::platform::catalog::CatalogItem;
use crate::platform::document::posting::pipeline::Seal;
use crate::platform::document::{DocVersionAction, Document};
use crate::platform::events::DocState;
use crate::platform::explain::store::SetWrite;
use kernel::Id;

/// Moves what the retired fields of a document held to the fields that stay; a document without
/// them stays as it is.
pub(crate) type RetiredFields = fn(&App, &mut Document);

impl WriteCtx<'_> {
    /// Rewrites every stored document whose body holds a key starting with `key`: `change` moves
    /// what the retired fields held to the fields that stay. `reason` goes to the journal of
    /// changes.
    pub(crate) fn rewrite_documents_with(
        &mut self,
        key: &str,
        reason: &str,
        change: impl Fn(&App, &mut Document),
    ) -> Result<()> {
        for id in self.ids_with(
            "SELECT id FROM pri_core_documents WHERE instr(body, ?1) > 0 ORDER BY id",
            key,
        )? {
            let old = self.stored_document(&id)?;
            let mut doc = old.clone();
            change(self.app(), &mut doc);
            if doc == old {
                continue;
            }
            self.seal(
                &mut doc,
                Seal {
                    version_action: match old.is_posted() {
                        true => DocVersionAction::Post,
                        false => DocVersionAction::Save,
                    },
                    restored_from: None,
                    entry: "SAVE",
                    old: Some(&old),
                    was: DocState::from(&old),
                    details: json!({"reason": reason}),
                    notify: "SAVED",
                    explain: SetWrite::Carry,
                },
            )?;
        }
        Ok(())
    }

    /// Rewrites every stored card whose data hold a key starting with `key`, as
    /// [`WriteCtx::rewrite_documents_with`] does a document.
    pub(crate) fn rewrite_cards_with(
        &mut self,
        key: &str,
        change: impl Fn(&mut CatalogItem),
    ) -> Result<()> {
        for id in self.ids_with(
            "SELECT id FROM pri_core_catalog_items WHERE instr(data, ?1) > 0 ORDER BY id",
            key,
        )? {
            let old = self.catalog_item(&id)?;
            let mut item = old.clone();
            change(&mut item);
            if item.data != old.data {
                self.write_card(Some(&old), item, None)?;
            }
        }
        Ok(())
    }

    /// The ids `sql` gives for the bodies with a key starting with `key`.
    fn ids_with(&self, sql: &str, key: &str) -> Result<Vec<Id>> {
        let mut st = self.conn().prepare(sql)?;
        let ids = st
            .query_map([format!("\"{key}")], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }
}
