//! The wages on 23 that are not the basic wage
//! ([`module_sdk_ledger::ports::WageStructure::beyond_basic`]).
//!
//! The entry of an accrual names the row it took the amount from (`GlEntry::explains`), and the row
//! names the kind of the accrual with its component of the wage fund
//! ([`WageFund`], Інструкція зі статистики заробітної плати № 5): the basic wage is п. 2.1, and
//! everything else is beyond it. An entry that names no kind (a manual one) is the basic wage. The
//! provision for vacations stands in for the pay of the vacations, which п. 2.2.12 puts into the
//! additional wage.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::prelude::*;

use super::labor_costs::{explained_row, production_debits};
use crate::payroll::closing::payroll_vacation_reserve::RESERVE_ACCOUNT;
use crate::payroll::model::catalogs::accrual_kind::{Kinds, WageFund};

/// The wages of `period` on 23 beyond the basic wage, by the side of the entries.
pub fn wages_beyond_basic(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<BTreeMap<CarriedSide, Amount>> {
    let kinds = Kinds::load(ctx)?;
    let mut documents: HashMap<Id, Option<Document>> = HashMap::new();
    let mut out: BTreeMap<CarriedSide, Amount> = BTreeMap::new();

    for e in production_debits(ctx, org, period)? {
        let beyond = if e.entry.cr.starts_with(RESERVE_ACCOUNT) {
            true
        } else {
            let doc = match documents.entry(e.recorder_id) {
                Entry::Occupied(o) => o.into_mut(),
                Entry::Vacant(v) => v.insert(ctx.document_opt(&e.recorder_id)?),
            };
            is_beyond(&kinds, doc.as_ref(), &e.entry)?
        };
        if beyond {
            let (_, side) = e.entry.function_debit();
            *out.entry(side).or_default() += e.entry.amount;
        }
    }
    Ok(out)
}

/// Whether the accrual behind an entry is of a kind other than the basic wage.
fn is_beyond(kinds: &Kinds, doc: Option<&Document>, entry: &GlEntry) -> Result<bool> {
    let Some(doc) = doc else {
        return Ok(false);
    };
    let Some(row) = explained_row(doc, entry)? else {
        return Ok(false);
    };
    let kind = kinds.of_row(row)?;
    Ok(kind.is_some_and(|kind| kind.wage_fund != WageFund::Basic))
}
