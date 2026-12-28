//! `fop.opening_rate`: the advances of the single tax of groups 1–2 before the start of the books
//! are not at the rate of the tax status ([`RateGap`]; the document and the declaration say the
//! same in the notice `fop.opening_rate_differs`). The annual declaration takes the opening data,
//! so a rate corrected in the status alone leaves the tax of those months as it was. A rate that
//! was indeed another one is marked as normal; the mark holds until one of the sums changes.

use module_sdk_ledger::access::Perm;
use module_sdk_ledger::closing::accounting_start;
use module_sdk_ledger::invariants::Basis;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::review::{
    Identity, MarkRule, Remark, RemarkObject, Review, ReviewCtx, ReviewMeta, ReviewScope, Source,
};
use serde::Serialize;

use crate::queries::opening::RateGap;

/// The code of the review.
pub const CODE: &str = "fop.opening_rate";

/// Who sees it: a reader of the payer's tax calendar, which shows the advances.
const SUBJECTS: &[Perm] = &[Perm::report("fop.tax_calendar")];

pub struct OpeningRate;

/// What a remark is about: one document of the opening data.
#[derive(Serialize)]
struct Key {
    document: Id,
}

/// The sums of a remark; a mark «це нормально» holds until one of them changes.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Sums {
    first: Period,
    last: Period,
    months: usize,
    rate: Amount,
    entered: Amount,
    by_status: Amount,
}

fn remark_of(gap: &RateGap) -> Result<Remark> {
    let RateGap {
        doc,
        number,
        start,
        first,
        last,
        months,
        rate,
        entered,
    } = gap;
    let sums = serde_json::to_value(Sums {
        first: *first,
        last: *last,
        months: *months,
        rate: *rate,
        entered: *entered,
        by_status: gap.by_status(),
    })?;
    Ok(Remark::warning(CODE, gap.what())
        .why("Річна декларація бере авансові внески місяців до початку обліку зі вступних даних")
        .fix(RateGap::FIX)
        .key(serde_json::to_value(Key { document: *doc })?)
        .at(*start)
        .object(RemarkObject::document(
            *doc,
            format!("Вступні дані єдиного податку {number}"),
        ))
        .link(Link::Document { id: *doc })
        .norm("ПКУ п. 293.2 (ставки груп 1–2), п. 295.1 (авансові внески)")
        .essence(sums.clone())
        .details(sums))
}

impl Review for OpeningRate {
    fn meta(&self) -> ReviewMeta {
        ReviewMeta::new(
            CODE,
            "Ставка єдиного податку до початку обліку",
            "Чи авансові внески груп 1–2 у «Вступних даних єдиного податку» відповідають ставці «Податкового статусу»",
            Identity::AcrossPeriods,
            MarkRule::Same,
            Source::any_of(SUBJECTS),
        )
        .area("ФОП")
        .norm(Basis::verified("ПКУ", "п. 293.2", 2026, 12, 27))
        .also(Basis::new("ПКУ", "п. 295.1"))
        .since("0.24.4")
        .default_on(true)
        .on_panel(true)
    }

    fn run(&self, ctx: &ReviewCtx<'_>, scope: &ReviewScope, out: &mut Vec<Remark>) -> Result<()> {
        let read = ctx.read();
        let Some(start) = accounting_start(&read, &scope.org)? else {
            return Ok(());
        };
        // The months are of one declaration, that of the year of the start.
        if Year::of(start) == Year::of(scope.to)
            && let Some(gap) = RateGap::at_start(&read, &scope.org)?
        {
            out.push(remark_of(&gap)?);
        }
        Ok(())
    }
}
