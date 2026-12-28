//! `retail.transit_check` (order 62): card payments and collected cash on 333 not refunded by the
//! bank within `transitDays` calendar days.
//!
//! A refund settles the money it names: the document in transit of the same sum or a run of
//! consecutive ones that adds up to it (a refund after a weekend). The rest settles the oldest money
//! first. A document that puts money in transit and takes some out (a Z-report with card returns)
//! counts by its net sum, as the acquirer refunds it; when it takes out more than it puts in, the
//! returned money is that of earlier days.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;

use super::doc_link;
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;
use crate::rules::notices::RetailNotice;
use module_sdk_ledger::notice::Notice;

module_sdk_ledger::closing_step_kind!(
    /// `retail.transit_check`: checks the money in transit on 333.
    pub RetailTransitStep = "retail.transit_check"
);

/// Code of the 333 control step.
pub const TRANSIT_STEP: &str = <RetailTransitStep as module_sdk_ledger::closing::StepKind>::CODE;

/// `retail.transit_check` (order 62): card payments (and collected cash) on 333 not refunded by
/// the bank within `transitDays` calendar days.
pub struct RetailTransitCheck;

impl ClosingStep for RetailTransitCheck {
    fn version(&self) -> u32 {
        // The step books nothing: a better warning is no reason to close the closed months again.
        1
    }
    fn code(&self) -> &str {
        TRANSIT_STEP
    }

    fn label(&self) -> &str {
        "Контроль коштів у дорозі (еквайринг та інкасація)"
    }

    fn order(&self) -> u32 {
        62
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        if Store::of_org(&read, org)?.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        let policy = RetailPolicy::for_org(&read, org, period.last_day())?;
        let end = period.last_day();
        let cutoff = end - chrono::Duration::days(policy.transit_days.get());
        let transit_account = acc::CASH_IN_TRANSIT_UAH.code();
        let entries = read.gl_entries(&EntryQuery {
            org: Some(*org),
            to: Some(end),
            account: Some(transit_account.into()),
            ..Default::default()
        })?;
        let mut transit = Transit::default();
        for e in &entries {
            transit.add(e, transit_account);
        }
        // «понад N днів»: an amount of exactly N days ago (the cutoff date) is still in time
        let open: Vec<InTransit> = transit
            .unsettled()
            .into_iter()
            .filter(|source| source.moment.date < cutoff)
            .collect();
        let mut out = StepOutcome::default();
        if let Some(first) = open.first() {
            let total: Amount = open.iter().map(|source| source.amount).sum();
            let mut list = Vec::new();
            for source in &open {
                let name = read.document_title(&source.recorder)?.unwrap_or_else(|| {
                    module_sdk_ledger::kernel::format_date_ua(source.moment.date)
                });
                list.push(format!(
                    "{name} — {}",
                    module_sdk_ledger::kernel::format_amount_ua(source.amount)
                ));
            }
            out.diagnostics.push(Diagnostic::from(
                Notice::new(
                    RetailNotice::TransitOverdue,
                    format!(
                        "Кошти в дорозі не відшкодовані банком понад {} дн.: {} ({})",
                        policy.transit_days.get(),
                        module_sdk_ledger::kernel::format_amount_ua(total),
                        list.join("; ")
                    ),
                )
                .cause("Банк-еквайр або інкасатор не зарахував кошти на рахунок, або відшкодування не відображено документом «Надходження на банківський рахунок»")
                .link(doc_link(first.recorder)),
            ));
        }
        out.skipped = out.diagnostics.is_empty();
        Ok(out)
    }
}

/// The money one document put in transit.
#[derive(Debug, Clone, Copy, PartialEq)]
struct InTransit {
    moment: Moment,
    recorder: Id,
    amount: Amount,
}

/// The turnovers of 333 by document.
#[derive(Debug, Default)]
struct Transit {
    by_document: BTreeMap<Id, Turnover>,
}

/// What one document put in transit and took out of it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Turnover {
    moment: Moment,
    put: Amount,
    taken: Amount,
}

impl Turnover {
    /// The money of the document in transit and the money it settles.
    fn sums(self) -> (Amount, Amount) {
        if self.put > self.taken {
            (self.put - self.taken, Amount::ZERO)
        } else {
            (self.put, self.taken)
        }
    }
}

impl Transit {
    fn add(&mut self, e: &StoredGlEntry, account: &str) {
        let (dr, cr) = (
            e.entry.dr.starts_with(account),
            e.entry.cr.starts_with(account),
        );
        if dr == cr {
            return;
        }
        let signed = if dr { e.entry.amount } else { -e.entry.amount };
        let turnover = self.by_document.entry(e.recorder_id).or_insert(Turnover {
            moment: e.moment,
            put: Amount::ZERO,
            taken: Amount::ZERO,
        });
        turnover.moment = turnover.moment.min(e.moment);
        if signed.is_negative() {
            turnover.taken -= signed;
        } else {
            turnover.put += signed;
        }
    }

    /// What the refunds left in transit, the oldest first.
    fn unsettled(self) -> Vec<InTransit> {
        let mut documents: Vec<(Id, Turnover)> = self.by_document.into_iter().collect();
        documents.sort_by_key(|(_, turnover)| turnover.moment);

        let mut open: Vec<InTransit> = Vec::new();
        let mut unmatched = Amount::ZERO;
        for (recorder, turnover) in documents {
            let (amount, refund) = turnover.sums();
            if refund.is_positive() {
                match run_of(&open, refund) {
                    Some(run) => {
                        open.drain(run);
                    }
                    None => unmatched += refund,
                }
            }
            if amount.is_positive() {
                open.push(InTransit {
                    moment: turnover.moment,
                    recorder,
                    amount,
                });
            }
        }

        // The oldest money first.
        open.into_iter()
            .filter_map(|mut document| {
                let settled = unmatched.min_of(document.amount);
                unmatched -= settled;
                document.amount -= settled;
                document.amount.is_positive().then_some(document)
            })
            .collect()
    }
}

/// The documents that `refund` settles in full: one of that sum, else the oldest run of consecutive
/// ones that adds up to it.
fn run_of(open: &[InTransit], refund: Amount) -> Option<std::ops::Range<usize>> {
    if let Some(one) = open.iter().position(|document| document.amount == refund) {
        return Some(one..one + 1);
    }
    (0..open.len()).find_map(|start| {
        let mut sum = Amount::ZERO;
        for (n, document) in open[start..].iter().enumerate() {
            sum += document.amount;
            if sum == refund {
                return Some(start..start + n + 1);
            }
            if sum > refund {
                return None;
            }
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The day of a document, what it put in transit and what it took out.
    fn left(documents: &[(u32, i64, i64)]) -> Vec<(u32, String)> {
        let mut transit = Transit::default();
        for (n, (day, put, taken)) in (0i64..).zip(documents) {
            let date = Date::from_ymd_opt(2026, 11, *day).expect("a date");
            transit.by_document.insert(
                Id::new(),
                Turnover {
                    moment: Moment::new(date, n),
                    put: Amount::from_int(*put),
                    taken: Amount::from_int(*taken),
                },
            );
        }
        transit
            .unsettled()
            .into_iter()
            .map(|document| {
                use chrono::Datelike;
                (document.moment.date.day(), document.amount.to_string())
            })
            .collect()
    }

    #[test]
    fn a_refund_settles_the_document_of_its_sum() {
        let documents = [
            (2, 6800, 0),
            (3, 12450, 0),
            (4, 0, 12450),
            (5, 9600, 0),
            (6, 0, 9600),
        ];
        assert_eq!(left(&documents), [(2, "6800.00".to_string())]);
    }

    #[test]
    fn a_refund_of_several_days_settles_the_run() {
        // 100 of day 1 stays; 200 + 300 of days 2 and 3 are refunded together
        assert_eq!(
            left(&[(1, 100, 0), (2, 200, 0), (3, 300, 0), (4, 0, 500)]),
            [(1, "100.00".to_string())]
        );
    }

    #[test]
    fn a_refund_of_no_known_sum_settles_the_oldest() {
        assert_eq!(
            left(&[(1, 100, 0), (2, 200, 0), (3, 0, 150)]),
            [(2, "150.00".to_string())]
        );
    }

    #[test]
    fn the_acquirer_refunds_the_sales_of_a_day_less_its_returns() {
        assert_eq!(
            left(&[(1, 100, 0), (2, 250, 50), (3, 0, 200)]),
            [(1, "100.00".to_string())]
        );
    }

    #[test]
    fn returns_over_the_sales_of_a_day_settle_the_money_of_earlier_days() {
        assert_eq!(
            left(&[(1, 1000, 0), (2, 50, 100), (3, 0, 600)]),
            [(1, "300.00".to_string()), (2, "50.00".to_string())]
        );
    }
}
