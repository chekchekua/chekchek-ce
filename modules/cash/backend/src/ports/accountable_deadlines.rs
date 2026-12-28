//! `module_sdk_ledger::ports::AccountableDeadlines`: the deadlines of accountable persons' advance
//! reports for other modules (the closing module's reserve for doubtful debts on 372). They are the
//! deadlines of the rule `cash.accountable_overdue_is_income`
//! ([`crate::rules::accountable_overdue`]): ПКУ пп. 170.9.3, 170.9.4 (before 01.04.2023, пп.
//! 170.9.2). The action ends at the end of the trip in the report that covers the advance, or on
//! the 2nd working day of an advance for the economic needs (Положення НБУ № 148 розд. II п. 19).

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::{CurAmount, Currency};
use module_sdk_ledger::ports::TripAbroad;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Currencies, Kind, TypedRow, doc_in};

use crate::documents::advance_report::model::{AdvanceReportHeader, AdvanceReportKind, TripKind};
use crate::documents::advance_report::times;

/// The provider of the port.
pub struct DeadlinesPort;

impl module_sdk_ledger::ports::AccountableDeadlines for DeadlinesPort {
    fn deadlines(
        &self,
        ctx: &ReadCtx<'_>,
        org: &Id,
        to: Date,
    ) -> Result<Vec<module_sdk_ledger::ports::AdvanceDeadline>> {
        crate::queries::advance_deadlines::deadlines(ctx, org, to)
    }

    fn trips_abroad(
        &self,
        ctx: &ReadCtx<'_>,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<TripAbroad>> {
        let mut out = Vec::new();
        for doc in ctx.documents_of_period(org, AdvanceReportKind::CODE, from, to)? {
            let abroad =
                doc.header.read(AdvanceReportHeader::F.trip_kind)? == Some(TripKind::Abroad);
            if abroad && doc.is_posted() {
                out.push(trip(ctx, doc)?);
            }
        }
        Ok(out)
    }
}

/// The sums of the report on a trip: the per diem and the expenses, those entered in a foreign
/// currency by currency too.
fn trip(ctx: &ReadCtx<'_>, doc: Document) -> Result<TripAbroad> {
    let report = AnyDocRef(doc.id);
    let doc = doc_in::<AdvanceReportKind>(doc, &Currencies::of(ctx))?;
    let header = &doc.header;
    let mut sums: BTreeMap<Currency, Amount> = BTreeMap::new();
    let mut add = |c: CurAmount| {
        if c.currency() != Currency::UAH && !c.amount().is_zero() {
            *sums.entry(c.currency()).or_default() += c.amount();
        }
    };
    if let (Some(rate), Some(days)) = (header.per_diem_rate_cur, header.per_diem_days) {
        add(CurAmount::new(times(rate.amount(), days), rate.currency()));
    }
    for cur in doc.tables.expenses.iter().filter_map(|row| row.amount_cur) {
        add(cur);
    }

    Ok(TripAbroad {
        report,
        amount: doc.totals.total,
        in_currency: sums
            .into_iter()
            .map(|(currency, amount)| CurAmount::new(amount, currency))
            .collect(),
    })
}
