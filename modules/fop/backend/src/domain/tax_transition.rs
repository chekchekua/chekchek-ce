//! The money of the buyers of a legal entity that moved from other taxes to the single tax. Under
//! the profit tax the income is a sale, under the single tax it is money, so between the two a sum
//! would be taxed twice or never:
//!
//! * money for what was sold under the other taxes is no income of the single tax (пп. 6, 7
//!   п. 292.11 ПКУ);
//! * what is sold under the single tax for an advance received under the other taxes is income of
//!   the day of the sale (абз. 4 п. 292.3, абз. 2 п. 292.6 ПКУ).
//!
//! Money covers the sales of its own deal: a payment for an invoice never settles the debt of another
//! one, as in the register of the settlements, whose rows are the events. Within a deal the law names
//! no order; here the earliest sale is first and the latest money is returned first, as in
//! [`crate::domain::buyer_money`]. Pure: the events of a contract come from `queries::tax_transition`.

use module_sdk_ledger::prelude::*;

/// What the taxes of a day do with the money of a buyer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Day {
    /// The payer is on the profit tax: a sale is income, money is not.
    OtherTaxes,
    /// The single tax, but the book of the day stays as it was made before the program knew the
    /// rule: money is income, a sale is not.
    AsBooked,
    /// The single tax.
    SingleTax,
}

/// An event of a deal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub day: Day,
    /// Which document of the contract it is: one document may settle several deals.
    pub document: usize,
    /// The invoice for payment that the settlements are kept by; `None`: without one.
    pub deal: Option<Id>,
    /// Entered with the opening balances: a debt and an advance entered together are two sums, the
    /// advance has not covered the debt.
    pub opening: bool,
    pub event: Event,
}

/// What changed the settlements with the buyer, in the currency of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Sale(Amount),
    /// Goods returned or a lower price: of the sale (its document), when the document names it, else
    /// of the latest sales.
    Return {
        of: Option<usize>,
        amount: Amount,
    },
    /// The buyer settled a debt or paid in advance; `money`: not by an offset or a write-off.
    Paid {
        amount: Amount,
        money: bool,
    },
    /// Money returned to the buyer.
    Back(Amount),
}

/// A part of an advance of the other taxes that a sale under the single tax took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shipped {
    /// The index of the event of the payment.
    pub paid: usize,
    pub amount: Amount,
}

/// What an event changes in the income of the single tax. On a day [`Day::AsBooked`] it is what the
/// book of that day lacks or has too much.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Of the money of the event: paid for a sale of the other taxes, or returned out of money that
    /// was no income.
    pub not_income: Amount,
    /// The income of the day of the event from advances of the other taxes.
    pub shipped: Vec<Shipped>,
}

/// A part of a payment; `taxed`: it is in the income of the single tax.
#[derive(Debug, Clone, Copy)]
struct Part {
    paid: usize,
    deal: Option<Id>,
    opening: bool,
    amount: Amount,
    taxed: bool,
}

struct Sale {
    document: usize,
    deal: Option<Id>,
    opening: bool,
    amount: Amount,
    /// Sold under the other taxes.
    other_taxes: bool,
    money: Vec<Part>,
}

impl Sale {
    fn left(&self) -> Amount {
        self.amount - self.money.iter().map(|p| p.amount).sum::<Amount>()
    }
}

/// What each event changes, by its index.
pub fn transition(steps: &[Step]) -> Vec<Found> {
    let mut book = Book::default();
    steps
        .iter()
        .enumerate()
        .map(|(at, step)| book.take(at, *step))
        .collect()
}

#[derive(Default)]
struct Book {
    sales: Vec<Sale>,
    /// Money of the buyer that no sale has taken.
    credits: Vec<Part>,
}

impl Book {
    fn take(&mut self, at: usize, step: Step) -> Found {
        let Step {
            day, deal, opening, ..
        } = step;
        let mut found = Found::default();
        let mut received = None;
        match step.event {
            Event::Sale(amount) => self.sales.push(Sale {
                document: step.document,
                deal,
                opening,
                amount,
                other_taxes: day == Day::OtherTaxes,
                money: Vec::new(),
            }),
            Event::Paid { amount, money } => {
                received = money.then_some(at);
                self.credits.push(Part {
                    paid: at,
                    deal,
                    opening,
                    amount,
                    // An offset is no advance received: a sale it covers changes nothing.
                    taxed: day != Day::OtherTaxes || !money,
                });
            }
            Event::Return { of, amount } => self.returned(at, deal, of, amount),
            Event::Back(amount) => found.not_income += self.back(deal, amount),
        }
        self.cover(day, received, &mut found);
        found
    }

    /// The money covers the sales of its deal, the earliest first. `received`: the event is money.
    fn cover(&mut self, day: Day, received: Option<usize>, found: &mut Found) {
        for sale in &mut self.sales {
            for credit in &mut self.credits {
                if credit.deal != sale.deal || credit.opening && sale.opening {
                    continue;
                }
                let amount = sale.left().min_of(credit.amount);
                if !amount.is_positive() {
                    continue;
                }
                credit.amount -= amount;
                let mut part = Part { amount, ..*credit };
                if sale.other_taxes {
                    if part.taxed && received == Some(part.paid) && day != Day::OtherTaxes {
                        found.not_income += amount;
                        part.taxed = day == Day::AsBooked;
                    }
                } else if !part.taxed && day != Day::OtherTaxes {
                    found.shipped.push(Shipped {
                        paid: part.paid,
                        amount,
                    });
                    part.taxed = true;
                }
                sale.money.push(part);
            }
        }
        self.credits.retain(|c| c.amount.is_positive());
    }

    /// A return makes its sale smaller; the money over the smaller sale is the buyer's again. What
    /// is over all the sales settles a debt and is no money.
    fn returned(&mut self, at: usize, deal: Option<Id>, of: Option<usize>, amount: Amount) {
        let mut left = amount;
        // The sale may be recorded on another deal than its return: its own deal is first.
        for own_deal in [true, false] {
            for sale in self.sales.iter_mut().rev() {
                if of.is_some_and(|of| of != sale.document) || (sale.deal == deal) != own_deal {
                    continue;
                }
                let taken = sale.amount.min_of(left);
                sale.amount -= taken;
                left -= taken;
                let over = -sale.left();
                if over.is_positive() {
                    let rest = take_latest(&mut sale.money, over, |part| {
                        self.credits.push(Part {
                            deal,
                            opening: false,
                            ..part
                        });
                    });
                    debug_assert!(rest.is_zero(), "the sale has the money over it");
                }
            }
        }
        if left.is_positive() {
            self.credits.push(Part {
                paid: at,
                deal,
                opening: false,
                amount: left,
                taxed: true,
            });
        }
    }

    /// The latest money of the deal goes back first; over it, the money of its latest sales, then
    /// that of the other deals. Returns what of it was no income.
    fn back(&mut self, deal: Option<Id>, amount: Amount) -> Amount {
        let mut not_income = Amount::ZERO;
        let mut count = |part: Part| {
            if !part.taxed {
                not_income += part.amount;
            }
        };
        let mut left = amount;
        for own_deal in [true, false] {
            let of_deal = |part: &Part| (part.deal == deal) == own_deal;
            left = take_latest_of(&mut self.credits, left, of_deal, &mut count);
            for sale in self.sales.iter_mut().rev() {
                if (sale.deal == deal) == own_deal {
                    left = take_latest(&mut sale.money, left, &mut count);
                }
            }
        }
        not_income
    }
}

/// Takes `amount` from the latest parts; returns what they do not cover.
fn take_latest(parts: &mut Vec<Part>, amount: Amount, taken: impl FnMut(Part)) -> Amount {
    take_latest_of(parts, amount, |_| true, taken)
}

/// [`take_latest`] of the parts that `of` accepts.
fn take_latest_of(
    parts: &mut Vec<Part>,
    amount: Amount,
    of: impl Fn(&Part) -> bool,
    mut taken: impl FnMut(Part),
) -> Amount {
    let mut left = amount;
    for part in parts.iter_mut().rev().filter(|part| of(part)) {
        let of_part = part.amount.min_of(left);
        if !of_part.is_positive() {
            break;
        }
        part.amount -= of_part;
        left -= of_part;
        taken(Part {
            amount: of_part,
            ..*part
        });
    }
    parts.retain(|p| p.amount.is_positive());
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn a(n: i64) -> Amount {
        Amount::from_int(n)
    }

    fn paid(n: i64) -> Event {
        Event::Paid {
            amount: a(n),
            money: true,
        }
    }

    fn returned(of: usize, n: i64) -> Event {
        Event::Return {
            of: Some(of),
            amount: a(n),
        }
    }

    /// `(not income, income from advances)` of every event.
    fn sums(events: &[(Day, Event)]) -> Vec<(Amount, Amount)> {
        let steps: Vec<Step> = events
            .iter()
            .enumerate()
            .map(|(i, (day, event))| step(i, None, (*day, *event)))
            .collect();
        of_steps(&steps)
    }

    fn step(document: usize, deal: Option<Id>, (day, event): (Day, Event)) -> Step {
        Step {
            day,
            document,
            deal,
            opening: false,
            event,
        }
    }

    fn of_steps(steps: &[Step]) -> Vec<(Amount, Amount)> {
        transition(steps)
            .iter()
            .map(|f| (f.not_income, f.shipped.iter().map(|s| s.amount).sum()))
            .collect()
    }

    use Day::{AsBooked, OtherTaxes as Before, SingleTax as After};

    /// 600 sold before the transition, 700 paid after it: 600 is no income, 100 is an advance.
    #[test]
    fn money_for_an_earlier_sale_is_no_income() {
        assert_eq!(
            sums(&[(Before, Event::Sale(a(600))), (After, paid(700))]),
            [(a(0), a(0)), (a(600), a(0))]
        );
    }

    #[test]
    fn a_sale_for_an_earlier_advance_is_income() {
        assert_eq!(
            sums(&[
                (Before, paid(200)),
                (After, Event::Sale(a(150))),
                (After, Event::Sale(a(80))),
                (After, paid(30)),
            ]),
            [(a(0), a(0)), (a(0), a(150)), (a(0), a(50)), (a(0), a(0))]
        );
    }

    /// An advance of the other taxes given back was no income; one of the single tax was.
    #[test]
    fn a_refund_takes_the_latest_money() {
        assert_eq!(
            sums(&[
                (Before, paid(100)),
                (After, paid(40)),
                (After, Event::Back(a(60))),
            ])[2],
            (a(20), a(0))
        );
    }

    /// Goods of the other taxes, paid after the transition, come back and so does the money, in
    /// either order: nothing of it was income.
    #[test]
    fn the_money_of_a_returned_earlier_sale_was_no_income() {
        let sold = [(Before, Event::Sale(a(100))), (After, paid(100))];
        let (goods, money) = ((After, returned(0, 100)), (After, Event::Back(a(100))));
        assert_eq!(sums(&[sold[0], sold[1], goods, money])[3], (a(100), a(0)));
        assert_eq!(sums(&[sold[0], sold[1], money, goods])[2], (a(100), a(0)));
    }

    /// Goods sold for an advance of the other taxes come back: the income of the sale goes with the
    /// money, once, in either order.
    #[test]
    fn the_income_of_a_shipped_advance_is_taken_back_once() {
        let sold = [(Before, paid(100)), (After, Event::Sale(a(100)))];
        let (goods, money) = ((After, returned(1, 100)), (After, Event::Back(a(100))));
        for end in [[goods, money], [money, goods]] {
            let all = sums(&[sold[0], sold[1], end[0], end[1]]);
            assert_eq!(all[1], (a(0), a(100)));
            assert_eq!(all[2..], [(a(0), a(0)), (a(0), a(0))]);
        }
        // The money of the return paid for the next goods: it is in the income already.
        let next = sums(&[sold[0], sold[1], goods, (After, Event::Sale(a(100)))]);
        assert_eq!(next[3], (a(0), a(0)));
    }

    /// The money of returned goods of the other taxes pays for goods of the single tax.
    #[test]
    fn the_money_of_a_returned_earlier_sale_is_income_with_the_next_goods() {
        assert_eq!(
            sums(&[
                (Before, Event::Sale(a(100))),
                (After, paid(100)),
                (After, returned(0, 100)),
                (After, Event::Sale(a(100))),
            ])[3],
            (a(0), a(100))
        );
    }

    #[test]
    fn an_offset_is_no_advance() {
        let offset = Event::Paid {
            amount: a(100),
            money: false,
        };
        assert_eq!(
            sums(&[(Before, offset), (After, Event::Sale(a(100)))])[1],
            (a(0), a(0))
        );
        assert_eq!(
            sums(&[(Before, Event::Sale(a(100))), (After, offset)])[1],
            (a(0), a(0))
        );
    }

    /// Money for an invoice settles that invoice, not the earlier debt of the contract.
    #[test]
    fn money_for_an_invoice_is_not_for_an_earlier_debt() {
        let invoice = Some(Id::new());
        assert_eq!(
            of_steps(&[
                step(0, None, (Before, Event::Sale(a(600)))),
                step(1, invoice, (After, paid(50))),
                step(2, None, (After, paid(20))),
            ]),
            [(a(0), a(0)), (a(0), a(0)), (a(20), a(0))]
        );
    }

    /// Goods sold on an invoice come back, and the return credits the money to the contract: the next
    /// goods of the contract are income, the money was none.
    #[test]
    fn the_money_of_a_return_goes_to_the_deal_of_the_return() {
        let invoice = Some(Id::new());
        assert_eq!(
            of_steps(&[
                step(0, invoice, (Before, Event::Sale(a(100)))),
                step(1, invoice, (After, paid(100))),
                step(2, None, (After, returned(0, 100))),
                step(3, None, (After, Event::Sale(a(100)))),
            ]),
            [(a(0), a(0)), (a(100), a(0)), (a(0), a(0)), (a(0), a(100))]
        );
    }

    /// The opening balances have a debt of 100 and an advance of 40 of one contract: 40 is the income
    /// of the sale, the 100 paid is for the debt, in either order.
    #[test]
    fn a_debt_and_an_advance_of_the_opening_balances_do_not_settle_each_other() {
        let opening = |event| Step {
            opening: true,
            ..step(0, None, (Before, event))
        };
        let (debt, advance) = (opening(Event::Sale(a(100))), opening(paid(40)));
        let sold = (After, Event::Sale(a(40)));
        let (sale, money) = ((a(0), a(40)), (a(100), a(0)));
        let first = of_steps(&[
            debt,
            advance,
            step(1, None, sold),
            step(2, None, (After, paid(100))),
        ]);
        assert_eq!(first[2..], [sale, money]);
        let second = of_steps(&[
            debt,
            advance,
            step(1, None, (After, paid(100))),
            step(2, None, sold),
        ]);
        assert_eq!(second[2..], [money, sale]);
    }

    /// The book of a day before the rule has the payment in the income: a refund takes it out.
    #[test]
    fn what_was_booked_as_income_stays_income() {
        assert_eq!(
            sums(&[
                (Before, Event::Sale(a(100))),
                (AsBooked, paid(100)),
                (After, returned(0, 100)),
                (After, Event::Back(a(100))),
            ]),
            [(a(0), a(0)), (a(100), a(0)), (a(0), a(0)), (a(0), a(0))]
        );
    }
}
