//! The costs of 24 under the scheme «класи 8 і 9»: a document writes them to 80–84 with the account
//! they belong to ([`GlEntry::origin`]), and the closing brings them to 24 by an entry of its own.
//! The balance of 24 is read from that entry, the document behind the costs from its own.

use module_sdk_ledger::acc;
use module_sdk_ledger::costs::TRANSIT_ACCOUNT;
use module_sdk_ledger::gl::StoredGlEntry;
use module_sdk_ledger::prelude::*;

use super::month_data::PRIMARY_SOURCE;
use crate::domain::calc::Sub;

/// The accounts of the elements of expenses.
const ELEMENTS: [&str; 5] = [
    acc::MATERIAL_COSTS.code(),
    acc::LABOR_COSTS.code(),
    acc::SOCIAL_CONTRIBUTIONS.code(),
    acc::AMORTIZATION.code(),
    acc::OTHER_OPERATING_COSTS.code(),
];

/// The costs of 24 that a document wrote to an account of the elements.
pub struct DefectCost {
    pub recorder: Id,
    pub date: Date,
    /// The subconto of 24: [division, product].
    pub sub: [Sub; 3],
    pub amount: Amount,
}

/// Whether the entry brings costs from the accounts of the elements to the account they belong to.
pub fn is_write_off(e: &StoredGlEntry) -> bool {
    let from = |account: &str| e.entry.cr.starts_with(account);
    e.source != PRIMARY_SOURCE && (ELEMENTS.into_iter().any(from) || from(TRANSIT_ACCOUNT))
}

/// The costs of 24 that the documents of a month wrote to the accounts of the elements.
pub fn defect_costs(ctx: &ReadCtx<'_>, org: Id, month: Period) -> Result<Vec<DefectCost>> {
    let mut costs = Vec::new();
    for account in ELEMENTS {
        let entries = ctx.gl_entries(&EntryQuery {
            org: Some(org),
            from: Some(month.first_day()),
            to: Some(month.last_day()),
            dr: Some(account.to_string()),
            ..Default::default()
        })?;
        for e in entries {
            let Some(origin) = e.entry.origin else {
                continue;
            };
            if origin
                .account
                .code()
                .starts_with(acc::PRODUCTION_DEFECTS.code())
            {
                costs.push(DefectCost {
                    recorder: e.recorder_id,
                    date: e.moment.date,
                    sub: origin.sub,
                    amount: e.entry.amount,
                });
            }
        }
    }
    Ok(costs)
}
