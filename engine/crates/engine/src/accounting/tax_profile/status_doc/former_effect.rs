//! What a repost of the documents written under another tax status ([`super::former`]) changes: the
//! documents are saved again in a dry run, all together in the order of their moments (the VAT of a
//! shipment depends on the advance before it), and the rows of each are compared with its recorded
//! ones. A document whose rows stay the same is not listed.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use kernel::{Amount, Id, Period};
use serde::{Deserialize, Serialize};

use super::former::{Former, former};
use crate::accounting::vat::{liability, role};
use crate::ctx::{ReadCtx, WriteCtx};
use crate::document::StaleScope;
use crate::error::{Error, Result};
use crate::platform::integrity::PeriodKey;

/// A posted document whose rows change when it is written under the status of its date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct FormerEffect {
    pub(crate) id: Id,
    pub(crate) date: NaiveDate,
    pub(crate) title: String,
    /// The change of the VAT of the document: more when it was written without VAT, less when it was
    /// written with the VAT of a registration that is cancelled.
    pub(crate) vat: Amount,
    /// Why the document cannot be reposted as it is.
    pub(crate) failure: Option<String>,
    /// The month of the document is closed: the document is only named.
    pub(crate) closed: bool,
}

/// The posted documents of `org` written under another tax status that a repost changes. The
/// documents of the closed months are measured apart from the others: they are not reposted, so the
/// others must not count on it.
pub(crate) fn former_effects(ctx: &ReadCtx<'_>, org: &Id) -> Result<Vec<FormerEffect>> {
    let scope = StaleScope::Posted {
        from: None,
        to: None,
    };
    let docs = former(ctx, org, scope)?;
    if docs.is_empty() {
        return Ok(Vec::new());
    }
    let last_closed = ctx
        .last_closed_period(org)?
        .map(|p| p.parse::<Period>())
        .transpose()
        .map_err(|e| Error::internal(format!("закритий місяць організації {org}: {e}")))?
        .map(Period::last_day);
    let lock = ctx.lock_date(org)?.max(last_closed);
    let (closed, open): (Vec<Former>, Vec<Former>) = docs
        .into_iter()
        .partition(|d| lock.is_some_and(|l| d.date <= l));
    let mut out = measure(ctx, org, &closed, true)?;
    out.extend(measure(ctx, org, &open, false)?);
    Ok(out)
}

/// The recorded rows of a document: the digest of each source and the VAT of its entries.
struct Recorded {
    digests: BTreeMap<String, String>,
    vat: Amount,
}

fn recorded(ctx: &ReadCtx<'_>, id: &Id, vat_tax: Option<&str>) -> Result<Recorded> {
    let vat = ctx
        .recorder_entries(id)?
        .iter()
        .filter(|e| role::of_shape(&e.entry, vat_tax).is_some())
        .map(|e| e.entry.amount)
        .sum();
    Ok(Recorded {
        digests: ctx.recorder_digests(id)?,
        vat,
    })
}

fn measure(
    ctx: &ReadCtx<'_>,
    org: &Id,
    docs: &[Former],
    closed: bool,
) -> Result<Vec<FormerEffect>> {
    let Some(first) = docs.first() else {
        return Ok(Vec::new());
    };
    let vat_tax = liability::vat_tax_id(ctx)?;
    let vat_tax = vat_tax.as_deref();
    let before = docs
        .iter()
        .map(|d| recorded(ctx, &d.id, vat_tax))
        .collect::<Result<Vec<_>>>()?;

    let after = ctx.trial_write(|tx| {
        tx.with_period_key(PeriodKey::verification(*org, first.date), |tx| {
            let failures = docs
                .iter()
                .map(|d| write_again(tx, &d.id))
                .collect::<Result<Vec<_>>>()?;
            docs.iter()
                .zip(failures)
                .map(|(d, failure)| Ok((recorded(&tx.read(), &d.id, vat_tax)?, failure)))
                .collect::<Result<Vec<_>>>()
        })
    })?;

    let mut out = Vec::new();
    for ((d, was), (now, failure)) in docs.iter().zip(before).zip(after) {
        if failure.is_none() && was.digests == now.digests {
            continue;
        }
        out.push(FormerEffect {
            id: d.id,
            date: d.date,
            title: match ctx.document_title(&d.id)? {
                Some(t) => t,
                None => d.id.to_string(),
            },
            vat: now.vat - was.vat,
            failure,
            closed,
        });
    }
    Ok(out)
}

/// Saves the stored document again; `Some` is why it could not be.
fn write_again(tx: &mut WriteCtx<'_>, id: &Id) -> Result<Option<String>> {
    match tx.try_savepoint(|tx| tx.rewrite_document(id))? {
        Ok(_) => Ok(None),
        // A busy lock says nothing about the document.
        Err(e @ Error::Busy { .. }) => Err(e),
        Err(e) => Ok(Some(e.to_string())),
    }
}
