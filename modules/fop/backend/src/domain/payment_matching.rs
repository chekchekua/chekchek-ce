//! What a payment to a supplier pays for: the payments and the receipts of one contract matched in
//! time order. Pure: the events come from `queries::supplier_deals`.
//!
//! ПКУ пп. 177.4.5: the costs of buying fixed and intangible assets are no expenses of an
//! entrepreneur on the general system, so a payment is an expense only as far as what it pays for
//! is known. The order of the matching (the law names none):
//!
//! * what the accountant said the payment is for;
//! * without it, the order of the settlements: the earliest debt first;
//! * of the debts of one day, the fixed assets first (the cautious reading).
//!
//! An advance waits for the receipt that it pays for. A payment for services is an expense on its
//! own date, even in advance (ЗІР 104.05 № 38698, an explanation and not a norm).
//!
//! What is matched at an event depends only on the events before it, so a recalculation from any
//! moment gives the same rows as a full one. The matching itself knows nothing of expenses: what of
//! the goods paid for is one the module `goods_expense` decides.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::prelude::*;

/// What a part of a receipt is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// Fixed or intangible assets, capital investments: the payment is never an expense.
    Asset,
    /// Goods and materials of the stock: the payment alone is no expense, they must be sold or
    /// used too ([`crate::domain::goods_expense`]).
    Goods,
    /// Everything else: services, low-value objects.
    Other,
}

impl Subject {
    /// The order of the debts of one day: the parts whose payment is no expense yet come first.
    fn rank(self) -> u8 {
        match self {
            Subject::Asset => 0,
            Subject::Goods => 1,
            Subject::Other => 2,
        }
    }

    /// How far what is paid for is from what the accountant said: the thing itself, then goods for
    /// services and the other way round, then an asset for them.
    fn distance(self, said: Subject) -> u8 {
        if self == said {
            0
        } else if self != Subject::Asset && said != Subject::Asset {
            1
        } else {
            2
        }
    }
}

/// What the accountant said a payment is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Services,
    Goods,
    Assets,
    /// The upkeep of land, housing or a passenger car: no expense (пп. 177.4.5 ПКУ).
    Upkeep,
}

impl Purpose {
    fn subject(self) -> Subject {
        match self {
            Purpose::Assets => Subject::Asset,
            Purpose::Goods => Subject::Goods,
            Purpose::Services | Purpose::Upkeep => Subject::Other,
        }
    }
}

/// A part of a receipt, in the currency of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub subject: Subject,
    pub amount: Amount,
}

/// What changed the settlements with the supplier, in the currency of the contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Receipt(Vec<Part>),
    Payment {
        amount: Amount,
        purpose: Option<Purpose>,
    },
    /// Settled without money (an offset): no payment, no expense.
    Settled(Amount),
    /// The goods of the receipt (the index of its event; none: not known) went back to the
    /// supplier or became cheaper.
    Lowered {
        amount: Amount,
        receipt: Option<usize>,
    },
    /// Money returned by the supplier.
    MoneyBack(Amount),
}

/// A payment (or a part of it) and the part of the receipt it pays for (indexes of the events).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub payment: usize,
    pub receipt: usize,
    /// The part of the receipt.
    pub part: usize,
    pub subject: Subject,
    pub amount: Amount,
    /// The money of the payment matched before this.
    pub before: Amount,
    pub purpose: Option<Purpose>,
}

impl Match {
    /// Whether the money was paid before the receipt.
    pub fn in_advance(&self) -> bool {
        self.payment < self.receipt
    }
}

/// Money of a payment that no receipt has taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open {
    pub payment: usize,
    pub amount: Amount,
    /// The money of the payment matched before this.
    pub before: Amount,
    pub purpose: Option<Purpose>,
}

/// Money of a payment returned by the supplier at the event `at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Returned {
    pub at: usize,
    pub payment: usize,
    pub amount: Amount,
    /// The money of the payment matched before this.
    pub before: Amount,
    pub purpose: Option<Purpose>,
}

/// Money returned by the supplier for what is received and paid for: the match `of` (the index in
/// [`Matching::matches`]) stands for less.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Undone {
    pub at: usize,
    pub of: usize,
    pub amount: Amount,
}

/// The debt for goods that the event `at` lowered: a part of the receipt is not to be paid for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lowered {
    pub at: usize,
    pub receipt: usize,
    pub part: usize,
    pub amount: Amount,
    /// The amount of the event.
    pub whole: Amount,
}

/// Goods returned to the supplier (or a price cut) that were paid for: the money is for other
/// goods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Credited {
    /// The event of the return.
    pub at: usize,
    pub amount: Amount,
    /// The amount of the return.
    pub whole: Amount,
}

/// A debt for goods that nothing has paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unpaid {
    pub receipt: usize,
    /// The part of the receipt.
    pub part: usize,
    pub amount: Amount,
}

/// The settlements of a contract matched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matching {
    /// In the order the matches arose.
    pub matches: Vec<Match>,
    /// The receipts paid by the money for returned goods; `payment` is the event of the return.
    pub covered: Vec<Match>,
    pub lowered: Vec<Lowered>,
    pub credited: Vec<Credited>,
    /// The advances without a receipt.
    pub open: Vec<Open>,
    /// The receipts of goods without a payment.
    pub unpaid: Vec<Unpaid>,
    pub returned: Vec<Returned>,
    pub undone: Vec<Undone>,
    /// The payments without a purpose that paid a part of a debt for both assets and other things.
    pub mixed: Vec<usize>,
}

impl Matching {
    /// The money of the match returned by the supplier.
    fn undone_of(&self, of: usize) -> Amount {
        self.undone
            .iter()
            .filter(|u| u.of == of)
            .map(|u| u.amount)
            .sum()
    }
}

/// A part of a receipt not yet paid.
struct Debt {
    date: Date,
    receipt: usize,
    part: usize,
    subject: Subject,
    left: Amount,
}

/// What the supplier owes: an advance, or a credit without money (a return of goods already paid).
struct Credit {
    origin: Origin,
    purpose: Option<Purpose>,
    /// The money of the payment matched by the payment itself.
    before: Amount,
    whole: Amount,
    left: Amount,
}

/// Where a credit comes from.
#[derive(Clone, Copy)]
enum Origin {
    Payment(usize),
    /// Goods returned after they were paid for.
    Return(usize),
    /// No money: an offset.
    Settled,
}

impl Origin {
    fn payment(self) -> Option<usize> {
        match self {
            Origin::Payment(at) => Some(at),
            Origin::Return(_) | Origin::Settled => None,
        }
    }
}

impl Credit {
    /// The money of the payment matched so far.
    fn matched(&self) -> Amount {
        self.before + self.whole - self.left
    }

    fn subject(&self) -> Option<Subject> {
        self.purpose.map(Purpose::subject)
    }
}

/// Matches the events of a contract given in time order.
pub fn match_payments(events: &[(Date, Event)]) -> Matching {
    let mut book = Book::default();
    for (at, (date, event)) in events.iter().enumerate() {
        match event {
            Event::Receipt(parts) => book.receipt(at, *date, parts),
            Event::Payment { amount, purpose } => book.payment(at, *amount, *purpose),
            Event::Settled(amount) => {
                let left = book.settle(*amount, None, |_| ());
                book.credit(Origin::Settled, None, (*amount, left));
            }
            Event::Lowered { amount, receipt } => book.lowered(at, *amount, *receipt),
            Event::MoneyBack(amount) => {
                let left = book.money_back(at, *amount);
                book.undo(at, left, |receipt| events[receipt].0);
            }
        }
    }
    book.finish()
}

/// A part of a debt settled.
struct Taken {
    receipt: usize,
    part: usize,
    subject: Subject,
    amount: Amount,
    before: Amount,
}

impl Taken {
    fn paid_by(&self, payment: usize, purpose: Option<Purpose>) -> Match {
        Match {
            payment,
            receipt: self.receipt,
            part: self.part,
            subject: self.subject,
            amount: self.amount,
            before: self.before,
            purpose,
        }
    }
}

#[derive(Default)]
struct Book {
    debts: Vec<Debt>,
    credits: Vec<Credit>,
    out: Matching,
}

impl Book {
    /// Keeps what is `left` of the `amount`.
    fn credit(
        &mut self,
        origin: Origin,
        purpose: Option<Purpose>,
        (amount, left): (Amount, Amount),
    ) {
        if left.is_positive() {
            self.credits.push(Credit {
                origin,
                purpose,
                before: amount - left,
                whole: left,
                left,
            });
        }
    }

    fn payment(&mut self, at: usize, amount: Amount, purpose: Option<Purpose>) {
        let of_assets = self.debts.iter().filter(|d| d.subject == Subject::Asset);
        let both = (1..self.debts.len()).contains(&of_assets.count());
        let mut matches = Vec::new();
        let left = self.settle(amount, purpose.map(Purpose::subject), |taken| {
            matches.push(taken.paid_by(at, purpose));
        });
        self.out.matches.append(&mut matches);
        if both && purpose.is_none() && !self.debts.is_empty() {
            self.out.mixed.push(at);
        }
        self.credit(Origin::Payment(at), purpose, (amount, left));
    }

    /// Goods went back or became cheaper: their own debt is less first. What was already paid for
    /// them pays the other debts of the contract, and then the next receipts.
    fn lowered(&mut self, at: usize, amount: Amount, receipt: Option<usize>) {
        let mut left = amount;
        let own = |d: &&mut Debt| {
            d.subject == Subject::Goods && receipt.is_none_or(|receipt| d.receipt == receipt)
        };
        self.debts.sort_by_key(|d| (d.date, d.receipt, d.part));
        for d in self.debts.iter_mut().filter(own) {
            let taken = d.left.min_of(left);
            if !taken.is_positive() {
                break;
            }
            d.left -= taken;
            left -= taken;
            self.out.lowered.push(Lowered {
                at,
                receipt: d.receipt,
                part: d.part,
                amount: taken,
                whole: amount,
            });
        }
        self.debts.retain(|d| d.left.is_positive());
        if !left.is_positive() {
            return;
        }

        self.out.credited.push(Credited {
            at,
            amount: left,
            whole: amount,
        });
        let mut covered = Vec::new();
        let over = self.settle(left, Some(Subject::Goods), |taken| {
            covered.push(taken.paid_by(at, None));
        });
        self.out.covered.append(&mut covered);
        self.credit(Origin::Return(at), None, (left, over));
    }

    /// Settles the debts, says which, and returns the amount over them.
    fn settle(
        &mut self,
        amount: Amount,
        subject: Option<Subject>,
        mut settled: impl FnMut(Taken),
    ) -> Amount {
        let mut left = amount;
        self.debts.sort_by_key(|d| {
            (
                subject.map(|said| d.subject.distance(said)),
                d.date,
                d.subject.rank(),
                d.receipt,
                d.part,
            )
        });
        for d in &mut self.debts {
            if !left.is_positive() {
                break;
            }
            let taken = d.left.min_of(left);
            let before = amount - left;
            d.left -= taken;
            left -= taken;
            settled(Taken {
                receipt: d.receipt,
                part: d.part,
                subject: d.subject,
                amount: taken,
                before,
            });
        }
        self.debts.retain(|d| d.left.is_positive());
        left
    }

    /// A receipt takes the credits: first those meant for its part, then those meant for nothing
    /// in particular, then the rest; the assets before the other parts.
    fn receipt(&mut self, at: usize, date: Date, parts: &[Part]) {
        let mut debts: Vec<Debt> = parts
            .iter()
            .enumerate()
            .map(|(part, p)| Debt {
                date,
                receipt: at,
                part,
                subject: p.subject,
                left: p.amount,
            })
            .collect();
        debts.sort_by_key(|d| (d.subject.rank(), d.part));
        let meant: [fn(&Credit, Subject) -> bool; 4] = [
            |c, s| c.subject() == Some(s),
            |c, s| c.subject().is_some_and(|said| s.distance(said) == 1),
            |c, _| c.purpose.is_none(),
            |_, _| true,
        ];
        for fits in meant {
            for d in &mut debts {
                self.take(d, fits);
            }
        }
        self.credits.retain(|c| c.left.is_positive());
        self.debts
            .extend(debts.into_iter().filter(|d| d.left.is_positive()));
    }

    fn take(&mut self, debt: &mut Debt, fits: fn(&Credit, Subject) -> bool) {
        for c in &mut self.credits {
            let taken = debt.left.min_of(c.left);
            if !taken.is_positive() || !fits(c, debt.subject) {
                continue;
            }
            let before = c.matched();
            debt.left -= taken;
            c.left -= taken;
            let (payment, list) = match c.origin {
                Origin::Payment(at) => (at, &mut self.out.matches),
                Origin::Return(at) => (at, &mut self.out.covered),
                Origin::Settled => continue,
            };
            list.push(Match {
                payment,
                receipt: debt.receipt,
                part: debt.part,
                subject: debt.subject,
                amount: taken,
                before,
                purpose: c.purpose,
            });
        }
    }

    /// The latest credit goes back first. Returns the money over the credits.
    fn money_back(&mut self, at: usize, amount: Amount) -> Amount {
        let mut left = amount;
        for c in self.credits.iter_mut().rev() {
            let taken = c.left.min_of(left);
            if !taken.is_positive() {
                break;
            }
            let before = c.matched();
            c.left -= taken;
            left -= taken;
            if let Some(payment) = c.origin.payment() {
                self.out.returned.push(Returned {
                    at,
                    payment,
                    amount: taken,
                    before,
                    purpose: c.purpose,
                });
            }
        }
        self.credits.retain(|c| c.left.is_positive());
        left
    }

    /// The money over the credits is for what is received and paid for: the latest payment first,
    /// of the services before the goods. The debt is open again, so a new payment closes it.
    fn undo(&mut self, at: usize, amount: Amount, date: impl Fn(usize) -> Date) {
        let mut left = amount;
        let mut order: Vec<usize> = (0..self.out.matches.len()).rev().collect();
        order.sort_by_key(|i| std::cmp::Reverse(self.out.matches[*i].subject.rank()));
        for of in order {
            let m = self.out.matches[of];
            let taken = (m.amount - self.out.undone_of(of)).min_of(left);
            if !taken.is_positive() {
                continue;
            }
            left -= taken;
            self.out.undone.push(Undone {
                at,
                of,
                amount: taken,
            });
            self.debts.push(Debt {
                date: date(m.receipt),
                receipt: m.receipt,
                part: m.part,
                subject: m.subject,
                left: taken,
            });
        }
    }

    fn finish(mut self) -> Matching {
        self.out.open = self
            .credits
            .iter()
            .filter_map(|c| {
                Some(Open {
                    payment: c.origin.payment()?,
                    amount: c.left,
                    before: c.matched(),
                    purpose: c.purpose,
                })
            })
            .collect();
        self.out.unpaid = self
            .debts
            .iter()
            .filter(|d| d.subject == Subject::Goods)
            .map(|d| Unpaid {
                receipt: d.receipt,
                part: d.part,
                amount: d.left,
            })
            .collect();
        self.out
    }
}

/// Where the money of a payment is an expense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    /// The payment itself.
    Payment,
    /// The later of the payment and the receipt of the part.
    Receipt { receipt: usize, part: usize },
    /// The money returned at the event: the expense goes back. `of`: the receipt and its part, if
    /// they made the payment an expense.
    MoneyBack {
        at: usize,
        of: Option<(usize, usize)>,
    },
}

/// An expense: a part of a payment and the event that makes it an expense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expense {
    pub payment: usize,
    pub on: On,
    /// In the currency of the contract; negative for money returned.
    pub amount: Amount,
    /// The money of the payment matched before this.
    pub before: Amount,
}

/// The payments for services: the amount and what is an expense of the payment's own date. Paid in
/// advance for services, the money is an expense at once, so what the receipts take of it later
/// changes nothing.
fn services(events: &[(Date, Event)]) -> BTreeMap<usize, (Amount, Amount)> {
    events
        .iter()
        .enumerate()
        .filter_map(|(i, (_, e))| match e {
            Event::Payment {
                amount,
                purpose: Some(Purpose::Services),
            } => Some((i, (*amount, *amount))),
            Event::Receipt(_)
            | Event::Payment { .. }
            | Event::Settled(_)
            | Event::Lowered { .. }
            | Event::MoneyBack(_) => None,
        })
        .collect()
}

/// The expenses of the payments' own dates: what is left of the [`services`].
fn services_at_once(services: BTreeMap<usize, (Amount, Amount)>) -> impl Iterator<Item = Expense> {
    services
        .into_iter()
        .filter(|(_, (_, left))| left.is_positive())
        .map(|(payment, (amount, left))| Expense {
            payment,
            on: On::Payment,
            amount: left,
            before: amount - left,
        })
}

/// The expenses of the payments (пп. 177.4.5 ПКУ): never of an asset nor of the upkeep of an object
/// that is not depreciated, and of goods not by the payment alone. `general`: whether a day is one of
/// the general system; an advance for services paid on another day waits for the services.
pub fn expenses(
    events: &[(Date, Event)],
    matching: &Matching,
    general: impl Fn(Date) -> bool,
) -> Vec<Expense> {
    let mut out = Vec::new();
    let mut services = services(events);
    let at_once = |m: &Match| {
        m.purpose == Some(Purpose::Services) && m.in_advance() && general(events[m.payment].0)
    };
    for m in &matching.matches {
        if at_once(m) {
            continue;
        }
        if let Some((_, left)) = services.get_mut(&m.payment) {
            *left -= m.amount;
        }
        if m.subject != Subject::Other || m.purpose == Some(Purpose::Upkeep) {
            continue;
        }
        out.push(Expense {
            payment: m.payment,
            on: On::Receipt {
                receipt: m.receipt,
                part: m.part,
            },
            amount: m.amount,
            before: m.before,
        });
    }
    out.extend(services_at_once(services));
    out.extend(services_returned(matching));
    out.extend(paid_returned(matching, at_once));
    out
}

/// The money the supplier gave back for what was received and paid for: what was an expense goes
/// back with it. `at_once`: the match took money that was an expense of its own date.
fn paid_returned(matching: &Matching, at_once: impl Fn(&Match) -> bool) -> Vec<Expense> {
    let mut out: Vec<(usize, Expense)> = Vec::new();
    for u in &matching.undone {
        let m = matching.matches[u.of];
        let of = match (m.purpose, m.subject) {
            (Some(Purpose::Services), _) if at_once(&m) => None,
            (Some(Purpose::Upkeep), _) | (_, Subject::Asset | Subject::Goods) => continue,
            (_, Subject::Other) => Some((m.receipt, m.part)),
        };
        let earlier: Amount = out
            .iter()
            .filter(|(match_, _)| *match_ == u.of)
            .map(|(_, e)| e.amount)
            .sum();
        let expense = Expense {
            payment: m.payment,
            on: On::MoneyBack { at: u.at, of },
            amount: -u.amount,
            before: m.before + m.amount + earlier,
        };
        out.push((u.of, expense));
    }
    out.into_iter().map(|(_, e)| e).collect()
}

/// The money for services the supplier gave back: the expense goes back with it.
fn services_returned(matching: &Matching) -> impl Iterator<Item = Expense> {
    matching
        .returned
        .iter()
        .filter(|r| r.purpose == Some(Purpose::Services))
        .map(|r| Expense {
            payment: r.payment,
            on: On::MoneyBack { at: r.at, of: None },
            amount: -r.amount,
            before: Amount::ZERO,
        })
}

/// Splits `total` into the parts with the weights `weights`: the last part takes the rest.
pub fn split(total: Amount, weights: &[Amount]) -> Vec<Amount> {
    let sum: Amount = weights.iter().copied().sum();
    let mut left = total;
    let last = weights.len().checked_sub(1);
    weights
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let part = if Some(i) == last {
                left
            } else {
                share(total, *w, sum)
            };
            left -= part;
            part
        })
        .collect()
}

/// The share of `total` that falls on `part` of `whole`.
pub fn share(total: Amount, part: Amount, whole: Amount) -> Amount {
    match (total.exact() * part.exact()).checked_div(whole.exact()) {
        Some(share) => share.round(Rounding::Kopeck),
        // Nothing falls on a part of nothing.
        None => Amount::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(n: i64) -> Amount {
        Amount::from_int(n)
    }

    fn day(month: u32, day: u32) -> Date {
        Date::from_ymd_opt(2026, month, day).expect("a date")
    }

    fn receipt(parts: &[(Subject, i64)]) -> Event {
        Event::Receipt(
            parts
                .iter()
                .map(|(subject, amount)| Part {
                    subject: *subject,
                    amount: a(*amount),
                })
                .collect(),
        )
    }

    fn pay(amount: i64, purpose: Option<Purpose>) -> Event {
        Event::Payment {
            amount: a(amount),
            purpose,
        }
    }

    fn lowered(amount: i64, receipt: usize) -> Event {
        Event::Lowered {
            amount: a(amount),
            receipt: Some(receipt),
        }
    }

    /// The expense of every event: the later of the payment and the receipt.
    fn by_event(events: &[(Date, Event)]) -> Vec<(usize, i64)> {
        let mut sums: BTreeMap<usize, Amount> = BTreeMap::new();
        for e in expenses(events, &match_payments(events), |_| true) {
            let at = match e.on {
                On::Payment => e.payment,
                On::Receipt { receipt, .. } => e.payment.max(receipt),
                On::MoneyBack { at, .. } => at,
            };
            *sums.entry(at).or_insert(Amount::ZERO) += e.amount;
        }
        sums.into_iter()
            .map(|(at, sum)| (at, sum.whole_units()))
            .collect()
    }

    use Subject::{Asset, Goods, Other};

    /// Goods 60 000 and an asset 40 000 of one day, 50 000 paid in March and 50 000 in April: the
    /// asset first — 10 000 in March, 50 000 in April.
    #[test]
    fn the_asset_of_the_same_day_is_paid_first() {
        let events = [
            (day(3, 5), receipt(&[(Other, 60_000)])),
            (day(3, 5), receipt(&[(Asset, 40_000)])),
            (day(3, 10), pay(50_000, None)),
            (day(4, 10), pay(50_000, None)),
        ];
        assert_eq!(by_event(&events), vec![(2, 10_000), (3, 50_000)]);
        assert_eq!(match_payments(&events).mixed, vec![2]);
    }

    /// The accountant's word comes before the order of the debts.
    #[test]
    fn the_purpose_chooses_the_debt() {
        let mut events = vec![
            (day(3, 5), receipt(&[(Asset, 40_000)])),
            (day(3, 6), receipt(&[(Other, 60_000)])),
            (day(3, 10), pay(50_000, Some(Purpose::Goods))),
        ];
        assert_eq!(by_event(&events), vec![(2, 50_000)]);
        assert!(match_payments(&events).mixed.is_empty());
        events[2].1 = pay(50_000, Some(Purpose::Upkeep));
        assert_eq!(by_event(&events), vec![]);
    }

    #[test]
    fn an_advance_waits_for_its_receipt() {
        let advance = (day(3, 25), pay(120_000, None));
        assert_eq!(by_event(std::slice::from_ref(&advance)), vec![]);
        let asset = [advance.clone(), (day(4, 8), receipt(&[(Asset, 120_000)]))];
        assert_eq!(by_event(&asset), vec![]);
        let other = [advance, (day(4, 8), receipt(&[(Other, 100_000)]))];
        assert_eq!(by_event(&other), vec![(1, 100_000)]);
        assert_eq!(match_payments(&other).open[0].amount, a(20_000));
    }

    /// Services paid in advance: the date of the payment, whatever comes later.
    #[test]
    fn services_are_an_expense_when_paid() {
        let pay = (day(3, 25), pay(12_000, Some(Purpose::Services)));
        assert_eq!(by_event(std::slice::from_ref(&pay)), vec![(0, 12_000)]);
        for subject in [Other, Asset] {
            let events = [pay.clone(), (day(4, 8), receipt(&[(subject, 12_000)]))];
            assert_eq!(by_event(&events), vec![(0, 12_000)]);
        }
        let back = [pay, (day(4, 8), Event::MoneyBack(a(5_000)))];
        assert_eq!(by_event(&back), vec![(0, 12_000), (1, -5_000)]);
    }

    /// The supplier gives back a part of the money for services rendered; paid again, it is an
    /// expense again.
    #[test]
    fn money_back_for_services_rendered_lowers_the_expense() {
        let events = [
            (day(3, 5), receipt(&[(Goods, 3_000)])),
            (day(3, 5), receipt(&[(Other, 12_000)])),
            (day(3, 10), pay(15_000, None)),
            (day(3, 20), Event::MoneyBack(a(4_000))),
            (day(4, 1), pay(5_000, None)),
        ];
        assert_eq!(
            by_event(&events),
            vec![(2, 12_000), (3, -4_000), (4, 4_000)]
        );
        assert_eq!(match_payments(&events).open[0].amount, a(1_000));
    }

    /// Goods are matched like the rest, but their payment is no expense here.
    #[test]
    fn the_payment_for_goods_is_no_expense() {
        let events = [
            (day(3, 5), receipt(&[(Goods, 60_000), (Other, 10_000)])),
            (day(3, 10), pay(65_000, None)),
        ];
        assert_eq!(by_event(&events), vec![(1, 5_000)]);
        let goods = match_payments(&events).matches[0];
        assert_eq!((goods.subject, goods.amount), (Goods, a(60_000)));
    }

    /// The goods returned after the payment pay for the next goods.
    #[test]
    fn the_money_for_returned_goods_pays_for_the_next_ones() {
        let events = [
            (day(3, 2), receipt(&[(Goods, 50_000)])),
            (day(3, 3), pay(40_000, None)),
            (day(3, 4), lowered(20_000, 0)),
            (day(3, 5), receipt(&[(Goods, 30_000)])),
        ];
        let matching = match_payments(&events);
        assert_eq!(
            matching.credited,
            vec![Credited {
                at: 2,
                amount: a(10_000),
                whole: a(20_000)
            }]
        );
        let covered = matching.covered[0];
        assert_eq!(
            (covered.payment, covered.receipt, covered.amount),
            (2, 3, a(10_000))
        );
    }

    /// The goods of a paid receipt returned: their money pays the debt for the other receipt.
    #[test]
    fn the_money_for_returned_goods_pays_the_other_debt() {
        let events = [
            (day(3, 2), receipt(&[(Goods, 50_000)])),
            (day(3, 3), pay(50_000, None)),
            (day(3, 4), receipt(&[(Goods, 60_000)])),
            (day(3, 5), lowered(20_000, 0)),
            (day(3, 6), pay(40_000, None)),
        ];
        let matching = match_payments(&events);
        assert!(matching.lowered.is_empty());
        assert_eq!(matching.credited[0].amount, a(20_000));
        let paid: Vec<_> = matching
            .covered
            .iter()
            .chain(&matching.matches)
            .map(|m| (m.payment, m.receipt, m.amount))
            .collect();
        assert_eq!(
            paid,
            vec![(3, 2, a(20_000)), (1, 0, a(50_000)), (4, 2, a(40_000))]
        );
        assert!(matching.open.is_empty());
    }

    /// An offset is no payment, before the receipt and after it.
    #[test]
    fn an_offset_is_no_payment() {
        let settled = |n| Event::Settled(a(n));
        let before = [
            (day(3, 1), receipt(&[(Other, 50_000)])),
            (day(3, 2), receipt(&[(Asset, 100_000)])),
            (day(3, 3), settled(50_000)),
            (day(3, 4), pay(100_000, None)),
        ];
        assert_eq!(by_event(&before), vec![]);
        let after = [
            (day(3, 2), receipt(&[(Other, 50_000)])),
            (day(3, 3), pay(50_000, None)),
            (day(3, 4), settled(50_000)),
            (day(3, 5), receipt(&[(Other, 50_000)])),
        ];
        assert_eq!(by_event(&after), vec![(1, 50_000)]);
    }

    /// The advances meant for something go to it, whatever part comes first.
    #[test]
    fn a_receipt_takes_the_advances_meant_for_it() {
        let events = [
            (day(3, 1), pay(30_000, Some(Purpose::Goods))),
            (day(3, 2), pay(40_000, Some(Purpose::Assets))),
            (day(3, 9), receipt(&[(Other, 30_000), (Asset, 40_000)])),
        ];
        assert_eq!(by_event(&events), vec![(2, 30_000)]);
    }

    #[test]
    fn the_last_part_takes_the_rest() {
        let parts = split(a(100), &[a(1), a(1), a(1)]);
        assert_eq!(
            parts,
            ["33.33", "33.33", "33.34"].map(|s| s.parse().expect("an amount"))
        );
    }
}
