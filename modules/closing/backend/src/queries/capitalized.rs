//! What the step `closing.capitalization` reads of an object that has costs from before its criteria:
//! the entries of 23 since, and which costs each removal is about.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::core_docs::ManualOperation;
use module_sdk_ledger::gl::SideRead;
use module_sdk_ledger::ports::{CostObjectKey, cost_object_key};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Kind};

use crate::domain::capitalization::{About, Change};

/// A capitalized object on 23 and the date its criteria were met.
pub struct Since<'a> {
    pub org: &'a Id,
    pub key: &'a CostObjectKey,
    pub criteria: NaiveDate,
}

impl Since<'_> {
    /// The changes of the object up to `to` by month, without the entries of the step `beside`. An
    /// entry between two items of the object changes nothing. A credit of 23 and a red storno of a
    /// cost by a manual operation take costs off; a negative cost of another document (a
    /// recalculation of the pay) corrects the costs of the month it is posted in.
    pub fn changes(
        &self,
        ctx: &dyn PostingReads,
        to: NaiveDate,
        beside: &str,
    ) -> Result<BTreeMap<Period, Vec<Change>>> {
        let mut out: BTreeMap<Period, Vec<Change>> = BTreeMap::new();
        for e in ctx.gl_entries(&EntryQuery {
            org: Some(*self.org),
            from: Some(self.criteria),
            to: Some(to),
            account: Some(acc::PRODUCTION.code().to_string()),
            exclude_sources: vec![beside.to_string()],
            ..Default::default()
        })? {
            let entry = &e.entry;
            let debit = self.is_of(&entry.dr, &entry.dr_sub, entry.dr_carrier.as_ref());
            let credit = self.is_of(&entry.cr, &entry.cr_sub, entry.cr_carrier.as_ref());
            if debit == credit {
                continue;
            }
            let change = if credit {
                Change::Taken(self.about(ctx, &e)?, entry.amount)
            } else if entry.amount.is_negative() && by_hand(ctx, &e)? {
                Change::Taken(self.about(ctx, &e)?, -entry.amount)
            } else {
                Change::Cost(entry.amount)
            };
            out.entry(Period::of(e.moment.date))
                .or_default()
                .push(change);
        }
        Ok(out)
    }

    fn is_of(&self, account: &Account, sub: &[Option<String>; 3], carrier: Option<&Id>) -> bool {
        acc::PRODUCTION.covers(account) && cost_object_key(&SideRead { sub, carrier }) == *self.key
    }

    /// Which costs a removal is about: the document names them by the document it is based on, the
    /// account 941 by its meaning.
    fn about(&self, ctx: &dyn PostingReads, e: &StoredGlEntry) -> Result<About> {
        let base = match ctx.document_opt(&e.recorder_id)?.and_then(|d| d.based_on) {
            Some(base) => ctx.document_opt(&base)?,
            None => None,
        };
        Ok(match base {
            Some(base) if base.date < self.criteria => About::Early,
            Some(_) => About::Late,
            None if acc::RESEARCH_AND_DEVELOPMENT.covers(&e.entry.dr) => About::Expensed,
            None => About::Unnamed,
        })
    }
}

/// Whether the entry is the accountant's own, by a manual operation.
fn by_hand(ctx: &dyn PostingReads, e: &StoredGlEntry) -> Result<bool> {
    Ok(e.source.is_primary()
        && ctx
            .document_opt(&e.recorder_id)?
            .is_some_and(|d| d.doc_type == ManualOperation::CODE))
}
