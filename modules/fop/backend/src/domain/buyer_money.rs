//! What a buyer has paid of every sale under one contract: the sales, the money and the returns in
//! time order. Pure: the events come from `queries::customer_deals`.
//!
//! The cost of the goods sold is an expense of an entrepreneur on the general system as far as the
//! income of the sale is received («витрати, що безпосередньо пов'язані з отриманим доходом»,
//! Порядок № 261 розд. II п. 1, графа 5). The law names no order in which the money covers the
//! sales; here the earliest sale is first, as the settlements are kept.

use module_sdk_ledger::prelude::*;

/// What changed the settlements with the buyer, in the currency of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Sale(Amount),
    /// Goods returned: of the sale (the index of its event), when the return names it.
    Return {
        of: Option<usize>,
        amount: Amount,
    },
    /// The buyer settled a debt or paid in advance. `income`: the money is income of the general
    /// system (money received on the single tax is not).
    Paid {
        amount: Amount,
        income: bool,
    },
    /// Money returned to the buyer.
    Back(Amount),
}

/// A sale after an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaleState {
    /// The index of the event of the sale.
    pub sale: usize,
    /// The amount of the sale without what was returned.
    pub amount: Amount,
    /// Paid by money that is income of the general system.
    pub income: Amount,
    /// Paid by other money.
    other: Amount,
}

impl SaleState {
    fn left(&self) -> Amount {
        self.amount - self.income - self.other
    }
}

/// Money of the buyer that no sale has taken.
struct Credit {
    amount: Amount,
    income: bool,
}

/// The sales whose state each event changed, by the index of the event.
pub fn settle(events: &[Event]) -> Vec<Vec<SaleState>> {
    let mut book = Book::default();
    events
        .iter()
        .enumerate()
        .map(|(at, event)| {
            let before = book.sales.clone();
            book.take(at, *event);
            book.sales
                .iter()
                .filter(|s| !before.contains(s))
                .copied()
                .collect()
        })
        .collect()
}

#[derive(Default)]
struct Book {
    sales: Vec<SaleState>,
    credits: Vec<Credit>,
}

impl Book {
    fn take(&mut self, at: usize, event: Event) {
        match event {
            Event::Sale(amount) => self.sales.push(SaleState {
                sale: at,
                amount,
                income: Amount::ZERO,
                other: Amount::ZERO,
            }),
            Event::Paid { amount, income } => self.credits.push(Credit { amount, income }),
            Event::Return { of, amount } => self.returned(of, amount),
            Event::Back(amount) => self.back(amount),
        }
        self.cover();
    }

    /// The money covers the sales, the earliest first.
    fn cover(&mut self) {
        for sale in &mut self.sales {
            for credit in &mut self.credits {
                let taken = sale.left().min_of(credit.amount);
                if !taken.is_positive() {
                    continue;
                }
                credit.amount -= taken;
                if credit.income {
                    sale.income += taken;
                } else {
                    sale.other += taken;
                }
            }
        }
        self.credits.retain(|c| c.amount.is_positive());
    }

    /// A return makes its sale smaller; the money over the smaller sale is the buyer's again. A
    /// return without a sale settles a debt and is no money.
    fn returned(&mut self, of: Option<usize>, amount: Amount) {
        let sale = self.sales.iter_mut().find(|s| Some(s.sale) == of);
        let Some(sale) = sale else {
            self.credits.push(Credit {
                amount,
                income: false,
            });
            return;
        };
        let taken = sale.amount.min_of(amount);
        sale.amount -= taken;
        let over = -sale.left();
        let income = over.min_of(sale.income);
        for (part, income) in [(income, true), (over - income, false)] {
            if part.is_positive() {
                if income {
                    sale.income -= part;
                } else {
                    sale.other -= part;
                }
                self.credits.push(Credit {
                    amount: part,
                    income,
                });
            }
        }
    }

    /// The latest money goes back first; over it, the money of the latest sales.
    fn back(&mut self, amount: Amount) {
        let mut left = amount;
        for credit in self.credits.iter_mut().rev() {
            let taken = credit.amount.min_of(left);
            credit.amount -= taken;
            left -= taken;
        }
        for sale in self.sales.iter_mut().rev() {
            for part in [&mut sale.income, &mut sale.other] {
                let taken = part.min_of(left);
                *part -= taken;
                left -= taken;
            }
        }
        self.credits.retain(|c| c.amount.is_positive());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn paid(s: &str) -> Event {
        Event::Paid {
            amount: a(s),
            income: true,
        }
    }

    /// `(sale, amount, income)` of the sales an event changed.
    fn seen(events: &[Event]) -> Vec<Vec<(usize, Amount, Amount)>> {
        settle(events)
            .into_iter()
            .map(|c| c.iter().map(|s| (s.sale, s.amount, s.income)).collect())
            .collect()
    }

    /// March: 30 units for 48 000.00, 32 000.00 of them paid; the rest on 14 April.
    #[test]
    fn money_covers_the_earliest_sale() {
        assert_eq!(
            seen(&[
                Event::Sale(a("48000")),
                paid("32000"),
                Event::Sale(a("68000")),
                paid("84000"),
            ]),
            vec![
                vec![(0, a("48000"), a("0"))],
                vec![(0, a("48000"), a("32000"))],
                vec![(2, a("68000"), a("0"))],
                vec![(0, a("48000"), a("48000")), (2, a("68000"), a("68000"))],
            ]
        );
    }

    #[test]
    fn an_advance_waits_for_the_sale() {
        assert_eq!(
            seen(&[paid("16000"), Event::Sale(a("16000"))]),
            vec![vec![], vec![(1, a("16000"), a("16000"))]]
        );
    }

    /// Two units for 100 each, one of them paid; the unpaid one comes back.
    #[test]
    fn a_return_makes_its_sale_smaller() {
        assert_eq!(
            seen(&[
                Event::Sale(a("200")),
                paid("100"),
                Event::Return {
                    of: Some(0),
                    amount: a("100")
                },
            ])[2],
            vec![(0, a("100"), a("100"))]
        );
    }

    /// The return and the money back, in either order, leave the same.
    #[test]
    fn a_paid_return_frees_the_money() {
        let back = Event::Back(a("100"));
        let returned = Event::Return {
            of: Some(0),
            amount: a("100"),
        };
        let one = settle(&[Event::Sale(a("100")), paid("100"), returned, back]);
        let other = settle(&[Event::Sale(a("100")), paid("100"), back, returned]);
        assert_eq!(one[2][0].income, a("0"));
        assert_eq!(other[2][0].income, a("0"));
        assert_eq!(other[3][0].amount, a("0"));
    }

    #[test]
    fn money_of_the_single_tax_is_no_income_of_the_sale() {
        let paid = Event::Paid {
            amount: a("60"),
            income: false,
        };
        let seen = settle(&[paid, Event::Sale(a("100")), super::tests::paid("40")]);
        assert_eq!(seen[2][0].income, a("40"));
    }
}
