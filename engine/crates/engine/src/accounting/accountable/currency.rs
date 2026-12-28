//! Money in a foreign currency issued to an accountable person: what is left of every issue and at
//! what rate, and the part the person must return ([`CurrencyAdvances`]).
//!
//! Law: НП(С)БО 21 п. 6: currency issued for future expenses is an advance, a non-monetary item kept
//! at the rate of its day; several issues are spent in their order. An expense within the advance is
//! therefore valued at the rate of the issue, and only what is above it at the rate of the day the
//! report is approved. Once a report is approved, the rest to return is a monetary item (п. 7 «а»):
//! the exchange difference on the balance sheet date and on the return (п. 8) is on this part only.
//!
//! The issues are read from the entries on 372 by the person, not from the documents, so an opening
//! balance and a manual operation are advances too. A credit against money returns the currency; a
//! credit against any other account is a report. An entry with hryvnias only corrects the value: an
//! exchange difference is of the currency left, and what the ledger holds is always what the issues
//! left add up to ([`CurrencyAdvances::read`]).
//!
//! Before the rule [`ACCOUNTABLE_ADVANCE`] the closing revalued the advances too. Those months stay
//! as they are, and the entries of the step `fx_revaluation` tell how much of each issue is such a
//! difference. The report that spends the issue takes it at the rate of its day and reverses the
//! difference of the spent part in its own open month ([`FormerDifference`]; Положення № 88 п. 4.9,
//! 4.11). The part left to return is monetary, so its difference stays.

use std::collections::VecDeque;

use kernel::{Amount, CurAmount, Currency, Date, Id, MomentBound};

use crate::accounting::chart::acc;
use crate::accounting::fx::revaluation::{ACCOUNTABLE_ADVANCE, REVALUATION};
use crate::accounting::rule_start;
use crate::error::Result;
use crate::gl::{GlEntry, StoredGlEntry, SubcontoKey};
use crate::posting::BoundedReads;
use crate::typed::AnyDocRef;

/// An issue of currency, or what is left of it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Issue {
    cur: CurAmount,
    /// The hryvnias in the books, with the differences of the former rule.
    uah: Amount,
    /// The differences of the former rule in `uah`: the index in
    /// [`CurrencyAdvances::recognised`] and the hryvnias (negative for a loss).
    former: Vec<(usize, Amount)>,
}

impl Issue {
    /// Takes `cur` out of the issue with its hryvnias in proportion: those at the rate of the issue,
    /// and the differences of the former rule.
    fn split(&mut self, cur: CurAmount) -> Result<(Amount, Vec<(usize, Amount)>)> {
        let rest = self.cur.checked_sub(cur)?;
        let (part, whole) = (cur.amount().decimal(), self.cur.amount().decimal());
        let share = |uah: Amount| Amount::new(uah.decimal() * part / whole);
        let total = share(self.uah);
        let former: Vec<(usize, Amount)> = self
            .former
            .iter()
            .map(|(i, uah)| (*i, share(*uah)))
            .collect();
        let own = total - former.iter().map(|(_, uah)| *uah).sum::<Amount>();

        self.cur = rest;
        self.uah -= total;
        for ((_, left), (_, taken)) in self.former.iter_mut().zip(&former) {
            *left -= *taken;
        }
        Ok((own, former))
    }
}

/// An exchange difference of an advance that the closing recognised before the rule
/// [`ACCOUNTABLE_ADVANCE`], in the part that a report spends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormerDifference {
    /// The day of the closing entry.
    pub date: Date,
    /// The difference of the spent part: positive for a gain, negative for a loss.
    pub uah: Amount,
    entry: GlEntry,
}

impl FormerDifference {
    /// The reversal: the closing entry for the spent part with a minus.
    pub fn storno(&self, content: String) -> GlEntry {
        let mut e = self.entry.clone();
        e.amount = -self.uah.abs();
        e.content(content)
    }
}

/// Currency spent by a report: the part within the advances in hryvnias at the rates of the issues,
/// and the part above them, still without a rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spent {
    pub covered: CurAmount,
    pub covered_uah: Amount,
    pub above: CurAmount,
}

/// The advances of one person in one currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrencyAdvances {
    currency: Currency,
    issues: VecDeque<Issue>,
    /// The closing entries that revalued the advances before the rule [`ACCOUNTABLE_ADVANCE`].
    recognised: Vec<(Date, GlEntry)>,
    /// What was spent of their differences, by the same index.
    undone: Vec<Amount>,
    /// What is left of the advances a report has been approved for.
    to_return: CurAmount,
}

impl CurrencyAdvances {
    fn new(currency: Currency) -> Self {
        CurrencyAdvances {
            currency,
            issues: VecDeque::new(),
            recognised: Vec::new(),
            undone: Vec::new(),
            to_return: CurAmount::zero(currency),
        }
    }

    /// The advances of `person` in `currency` before `bound`, without the entries of `exclude` (the
    /// document being computed).
    pub fn read(
        ctx: &dyn BoundedReads,
        org: &Id,
        person: &str,
        currency: Currency,
        bound: MomentBound,
        exclude: Option<AnyDocRef>,
    ) -> Result<Self> {
        let chart = ctx.chart()?;
        let account = acc::ACCOUNTABLE_PERSONS.code();
        let exclude = exclude.map(|doc| doc.0);

        let mut entries = ctx.key_entries(org, &SubcontoKey::new(account, person), None, None)?;
        entries.retain(|e| bound.includes(e.moment) && Some(e.recorder_id) != exclude);
        entries.sort_by_key(|e| (e.moment, e.id));
        let mut out = CurrencyAdvances::new(currency);
        for e in &entries {
            let of_advance = e.source == REVALUATION
                && !rule_start::acts_on(ctx, org, &ACCOUNTABLE_ADVANCE, e.moment.date)?;
            out.apply(&chart, account, e, of_advance)?;
        }
        out.undone.fill(Amount::ZERO);
        Ok(out)
    }

    /// `of_advance`: the entry is a difference of the former rule, on all the currency left.
    fn apply(
        &mut self,
        chart: &crate::Chart,
        account: &str,
        e: &StoredGlEntry,
        of_advance: bool,
    ) -> Result<()> {
        let g = &e.entry;
        let debit = chart.is_under(&g.dr, account);
        if debit == chart.is_under(&g.cr, account) {
            return Ok(());
        }
        let (side, other) = if debit {
            (g.dr_cur, &g.cr)
        } else {
            (g.cr_cur, &g.dr)
        };
        let Some(cur) = side.filter(|c| c.currency() == self.currency) else {
            return Ok(());
        };
        let money = [
            acc::CASH.code(),
            acc::BANK_ACCOUNTS.code(),
            acc::OTHER_FUNDS.code(),
        ]
        .iter()
        .any(|m| chart.is_under(other, m));

        match (cur.is_zero(), debit) {
            (true, _) => {
                let uah = if debit { g.amount } else { -g.amount };
                if of_advance {
                    self.revalue(uah, e.moment.date, g)?;
                } else {
                    self.correct(uah);
                }
            }
            (false, true) => self.issue(cur, g.amount),
            (false, false) if money => self.give_back(cur, g.amount)?,
            (false, false) => self.report(cur, g.amount)?,
        }
        Ok(())
    }

    fn issue(&mut self, cur: CurAmount, uah: Amount) {
        self.issues.push_back(Issue {
            cur,
            uah,
            former: Vec::new(),
        });
    }

    /// An exchange difference: it is of the oldest currency left, the part to return.
    fn correct(&mut self, uah: Amount) {
        if let Some(first) = self.issues.front_mut() {
            first.uah += uah;
        }
    }

    /// A difference of the former rule: it brought every issue left to one rate. The part to return
    /// is monetary, so its difference is not to reverse.
    fn revalue(&mut self, uah: Amount, date: Date, entry: &GlEntry) -> Result<()> {
        let left = self.left()?;
        if !left.is_positive() {
            return Ok(());
        }

        let index = self.recognised.len();
        self.recognised.push((date, entry.clone()));
        self.undone.push(Amount::ZERO);
        let whole = self.issues.iter().map(|i| i.uah).sum::<Amount>() + uah;
        let mut rest = uah;
        let mut monetary = self.to_return;
        let count = self.issues.len();
        for (n, issue) in self.issues.iter_mut().enumerate() {
            let difference = if n + 1 == count {
                rest
            } else {
                let part = issue.cur.amount().decimal();
                Amount::new(whole.decimal() * part / left.amount().decimal()) - issue.uah
            };
            rest -= difference;
            issue.uah += difference;

            let to_return = monetary.min_of(issue.cur)?;
            monetary = monetary.checked_sub(to_return)?;
            let advance = issue.cur.checked_sub(to_return)?.amount();
            issue.former.push((
                index,
                Amount::new(
                    difference.decimal() * advance.decimal() / issue.cur.amount().decimal(),
                ),
            ));
        }
        Ok(())
    }

    fn report(&mut self, cur: CurAmount, uah: Amount) -> Result<()> {
        self.leave(cur, uah)?;
        self.to_return = self.left()?;
        // What is left is monetary now: its value in the books is its own.
        for issue in &mut self.issues {
            issue.former.clear();
        }
        Ok(())
    }

    fn give_back(&mut self, cur: CurAmount, uah: Amount) -> Result<()> {
        self.leave(cur, uah)?;
        let rest = self.to_return.checked_sub(cur)?;
        self.to_return = rest.max_of(CurAmount::zero(self.currency))?;
        Ok(())
    }

    /// Takes `cur` off the oldest issues. The hryvnias that left with it in the ledger may differ
    /// from the value of the issues (money is returned at the rate of its day, and the exchange
    /// difference is a separate entry), so the difference stays in the oldest issue left until that
    /// entry corrects it.
    fn leave(&mut self, cur: CurAmount, uah: Amount) -> Result<()> {
        let before: Amount = self.undone.iter().copied().sum();
        let spent = self.take(cur)?;
        let former = self.undone.iter().copied().sum::<Amount>() - before;
        if spent.above.is_zero() {
            self.correct(spent.covered_uah + former - uah);
        }
        Ok(())
    }

    /// Spends `cur`: first the advances in their order, at the rates of their issues, then above
    /// them. The differences of the former rule in what is spent are in [`Self::undone`].
    pub fn take(&mut self, cur: CurAmount) -> Result<Spent> {
        let mut left = cur;
        let mut uah = Amount::ZERO;
        while left.is_positive() {
            let Some(first) = self.issues.front_mut() else {
                break;
            };
            let part = left.min_of(first.cur)?;
            let (own, former) = first.split(part)?;
            uah += own;
            left = left.checked_sub(part)?;
            if first.cur.is_zero() {
                self.issues.pop_front();
            }
            for (index, former) in former {
                self.undone[index] += former;
            }
        }
        Ok(Spent {
            covered: cur.checked_sub(left)?,
            covered_uah: uah,
            above: left,
        })
    }

    /// The differences of the former rule in what [`Self::take`] spent.
    pub fn undone(&self) -> Vec<FormerDifference> {
        self.recognised
            .iter()
            .zip(&self.undone)
            .filter(|(_, uah)| !uah.is_zero())
            .map(|((date, entry), uah)| FormerDifference {
                date: *date,
                uah: *uah,
                entry: entry.clone(),
            })
            .collect()
    }

    /// The currency left.
    pub fn left(&self) -> Result<CurAmount> {
        let mut left = CurAmount::zero(self.currency);
        for issue in &self.issues {
            left = left.checked_add(issue.cur)?;
        }
        Ok(left)
    }

    /// The part to return under an approved report, a monetary item, and its hryvnias in the books.
    pub fn to_return(&self) -> Result<(CurAmount, Amount)> {
        let mut rest = self.clone();
        rest.undone.fill(Amount::ZERO);
        let spent = rest.take(self.to_return)?;
        let former: Amount = rest.undone.iter().copied().sum();
        Ok((spent.covered, spent.covered_uah + former))
    }
}

/// The foreign currencies in which `person` has currency left before `bound`, without the entries
/// of `exclude`.
pub fn open_currencies(
    ctx: &dyn BoundedReads,
    org: &Id,
    person: &str,
    bound: MomentBound,
    exclude: Option<AnyDocRef>,
) -> Result<Vec<Currency>> {
    let key = SubcontoKey::new(acc::ACCOUNTABLE_PERSONS.code(), person);
    let mut currencies: Vec<Currency> = Vec::new();
    for e in ctx.key_entries(org, &key, None, None)? {
        for cur in [e.entry.dr_cur, e.entry.cr_cur].into_iter().flatten() {
            if !cur.currency().is_uah() && !currencies.contains(&cur.currency()) {
                currencies.push(cur.currency());
            }
        }
    }
    let mut out = Vec::new();
    for currency in currencies {
        let advances = CurrencyAdvances::read(ctx, org, person, currency, bound, exclude)?;
        if advances.left()?.is_positive() {
            out.push(currency);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn eur(s: &str) -> CurAmount {
        CurAmount::new(a(s), Currency::EUR)
    }

    #[test]
    fn issues_are_spent_in_their_order_and_the_rest_is_above() {
        let mut adv = CurrencyAdvances::new(Currency::EUR);
        adv.issue(eur("200"), a("9000"));
        adv.issue(eur("300"), a("13800"));
        // 200 × 45,00 + 150 × 46,00 = 15 900,00
        let spent = adv.take(eur("350")).unwrap();
        assert_eq!((spent.covered, spent.covered_uah), (eur("350"), a("15900")));
        // 150 × 46,00 = 6 900,00; 10 EUR are above the advance
        let spent = adv.take(eur("160")).unwrap();
        assert_eq!((spent.covered, spent.covered_uah), (eur("150"), a("6900")));
        assert_eq!(spent.above, eur("10"));
    }

    #[test]
    fn a_report_takes_the_rate_of_the_issue_and_reverses_the_former_difference() {
        let closing = |amount: &str| {
            GlEntry::new(
                acc::ACCOUNTABLE_PERSONS.code(),
                acc::OPERATING_EXCHANGE_GAINS.code(),
                a(amount),
            )
        };
        let date: Date = "2026-03-31".parse().unwrap();
        let mut adv = CurrencyAdvances::new(Currency::EUR);
        adv.issue(eur("400"), a("18000"));
        // 400 × 45,80 − 18 000 = 320,00
        adv.revalue(a("320"), date, &closing("320")).unwrap();
        let spent = adv.take(eur("390")).unwrap();
        // 390 × 45,00 and 390 × 0,80
        assert_eq!(spent.covered_uah, a("17550"));
        let undone = adv.undone();
        assert_eq!((undone.len(), undone[0].uah), (1, a("312")));
        assert_eq!(undone[0].storno("сторно".into()).amount, a("-312"));
        // 10 × 45,80 are left
        assert_eq!(adv.issues[0].uah, a("458"));
    }

    #[test]
    fn the_former_difference_brings_every_issue_to_one_rate() {
        let mut adv = CurrencyAdvances::new(Currency::EUR);
        adv.issue(eur("200"), a("9000"));
        adv.issue(eur("300"), a("13800"));
        // 500 × 46,50 = 23 250,00: 300,00 and 150,00
        let e = GlEntry::new(
            acc::ACCOUNTABLE_PERSONS.code(),
            acc::OPERATING_EXCHANGE_GAINS.code(),
            a("450"),
        );
        adv.revalue(a("450"), "2026-03-31".parse().unwrap(), &e)
            .unwrap();
        assert_eq!(adv.take(eur("200")).unwrap().covered_uah, a("9000"));
        assert_eq!(adv.undone()[0].uah, a("300"));
        assert_eq!(adv.take(eur("300")).unwrap().covered_uah, a("13800"));
        assert_eq!(adv.undone()[0].uah, a("450"));
    }

    #[test]
    fn only_what_a_report_leaves_is_to_return() {
        let mut adv = CurrencyAdvances::new(Currency::EUR);
        adv.issue(eur("400"), a("18000"));
        assert_eq!(adv.to_return().unwrap(), (eur("0"), a("0")));
        adv.report(eur("390"), a("17550")).unwrap();
        assert_eq!(adv.to_return().unwrap(), (eur("10"), a("450")));
        // The next advance is not to return.
        adv.issue(eur("100"), a("4600"));
        assert_eq!(adv.to_return().unwrap(), (eur("10"), a("450")));
        // The return at 45,50 and its difference: 455,00 and 5,00.
        adv.give_back(eur("10"), a("455")).unwrap();
        adv.correct(a("5"));
        assert_eq!(adv.to_return().unwrap(), (eur("0"), a("0")));
        assert_eq!(adv.take(eur("100")).unwrap().covered_uah, a("4600"));
    }
}
