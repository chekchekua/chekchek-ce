//! The income of a commission agent on the single tax from the money of its buyers (п. 292.4 ПКУ: only
//! the fee). Pure: `queries::agent_money` reads the port of the committents' goods, the calculator
//! `fop.income` writes the rows.
//!
//! * The day of the payment decides by the documents of that day (п. 44.1 ПКУ). A payment of goods
//!   of a committent already sold, or of an invoice that names them, gives the fee in it; the rest,
//!   an advance of which no document tells, is income whole.
//! * What becomes known later never rewrites the row of the payment. The document that shows it (the
//!   sale, the report with another fee) gives a correction of the income of the day of the payment.

use std::collections::BTreeMap;

use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::domain::income_split::vat_part;

/// The money of a buyer in a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Payment {
    pub document: Id,
    pub buyer: Ref<Counterparty>,
}

/// A part of a payment for goods of a committent that are sold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sold {
    pub payment: Payment,
    pub paid: Moment,
    /// The sale, and the later of the payment and the sale.
    pub sale: Id,
    pub at: Moment,
    pub amount: Amount,
    /// The fee in the part by the contract.
    pub fee: Amount,
    /// The fee in it by the report to the committent.
    pub reported: Option<Reported>,
}

/// The fee of a part by a report.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reported {
    pub report: Id,
    pub at: Moment,
    pub fee: Amount,
}

/// An advance as it stood on its day.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Advance {
    pub payment: Payment,
    pub paid: Moment,
    pub amount: Amount,
    /// The part for goods of committents by the paid invoice, and the fee in it.
    pub told: Amount,
    pub fee: Amount,
}

/// A part of an advance that a sale of our own or a refund used up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Used {
    pub payment: Payment,
    pub paid: Moment,
    pub by: Id,
    pub at: Moment,
    pub amount: Amount,
    pub own_sale: bool,
}

/// The money of a committent within a payment or a refund, and the fee in it: only the fee is
/// income. VAT included.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Committents {
    pub amount: Amount,
    pub fee: Amount,
}

impl Committents {
    /// What of the money is not the income of the agent.
    pub fn not_income(&self) -> Amount {
        self.amount - self.fee
    }
}

/// The money of committents in the payments that a book of income goes through one by one: a
/// document may bring the money of a buyer in several rows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentPayments(BTreeMap<Payment, Committents>);

impl AgentPayments {
    pub fn insert(&mut self, payment: Payment, money: Committents) {
        self.0.insert(payment, money);
    }

    /// The money of committents in the next `amount` of the buyer in the document.
    pub fn take(&mut self, document: Id, buyer: Ref<Counterparty>, amount: Amount) -> Committents {
        let nothing = Committents::default();
        let Some(left) = self.0.get_mut(&Payment { document, buyer }) else {
            return nothing;
        };
        let part = left.amount.min_of(amount);
        let fee = if part == left.amount {
            left.fee
        } else {
            vat_part(left.fee, part, left.amount)
        };
        left.amount -= part;
        left.fee -= fee;
        Committents { amount: part, fee }
    }
}

/// A change of the income of an earlier payment. VAT included.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Correction {
    /// The document that shows it, and its moment.
    pub document: Id,
    pub at: Moment,
    pub payment: Payment,
    pub paid: Moment,
    /// The change of the income from the goods, and of the fee.
    pub goods: Amount,
    pub fee: Amount,
}

/// The income of the agent from the money of the buyers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentIncome {
    /// By the payment or the refund, with its moment.
    pub committents: BTreeMap<Payment, (Moment, Committents)>,
    /// In the order of time.
    pub corrections: Vec<Correction>,
}

/// What of an advance is not used up yet: told by the invoice (with the fee), and the rest.
#[derive(Debug, Clone, Copy, Default)]
struct Left {
    told: Amount,
    fee: Amount,
    rest: Amount,
}

/// What was booked as income for a part of an advance.
#[derive(Debug, Clone, Copy, Default)]
struct Booked {
    /// The money of the part that was not booked: of a committent by the invoice.
    told: Amount,
    goods: Amount,
    fee: Amount,
}

impl Left {
    /// Takes a part that turned out to be for goods of committents: first what the invoice told.
    fn committents(&mut self, amount: Amount) -> Booked {
        let told = self.told.min_of(amount);
        self.take(told, amount - told)
    }

    /// Takes a part that was not for goods of committents: first what no document told of.
    fn other(&mut self, amount: Amount) -> Booked {
        let rest = self.rest.min_of(amount);
        self.take(amount - rest, rest)
    }

    fn take(&mut self, told: Amount, rest: Amount) -> Booked {
        let fee = if told == self.told {
            self.fee
        } else {
            vat_part(self.fee, told, self.told)
        };
        self.told -= told;
        self.fee -= fee;
        self.rest -= rest;
        Booked {
            told,
            goods: rest,
            fee,
        }
    }
}

/// What used up a part of an advance, in the order of time.
enum Event<'a> {
    Sold(&'a Sold),
    Used(&'a Used),
}

impl Event<'_> {
    fn key(&self) -> (Moment, Payment) {
        match self {
            Event::Sold(s) => (s.at, s.payment),
            Event::Used(u) => (u.at, u.payment),
        }
    }
}

/// The income by the documents of each day and what later documents corrected.
pub fn agent_income(sold: &[Sold], advances: &[Advance], used: &[Used]) -> AgentIncome {
    let mut out = AgentIncome::default();
    let mut left: BTreeMap<Payment, Left> = BTreeMap::new();
    for a in advances {
        out.add(a.payment, a.paid, (a.told, a.fee));
        let l = left.entry(a.payment).or_default();
        l.told += a.told;
        l.fee += a.fee;
        l.rest += a.amount - a.told;
    }

    let mut events: Vec<Event<'_>> = Vec::new();
    for s in sold {
        if s.at > s.paid {
            events.push(Event::Sold(s));
        } else {
            out.add(s.payment, s.paid, (s.amount, s.fee_at(s.at)));
        }
    }
    events.extend(used.iter().map(Event::Used));
    events.sort_by_key(Event::key);

    for event in &events {
        match event {
            Event::Sold(s) => {
                let was = left.entry(s.payment).or_default().committents(s.amount);
                out.correct(Correction {
                    document: s.sale,
                    at: s.at,
                    payment: s.payment,
                    paid: s.paid,
                    goods: -was.goods,
                    fee: s.fee_at(s.at) - was.fee,
                });
            }
            Event::Used(u) => {
                let was = left.entry(u.payment).or_default().other(u.amount);
                if u.own_sale {
                    out.correct(Correction {
                        document: u.by,
                        at: u.at,
                        payment: u.payment,
                        paid: u.paid,
                        goods: was.told,
                        fee: -was.fee,
                    });
                } else {
                    // Of the money returned only the fee was in the income.
                    let refund = Payment {
                        document: u.by,
                        ..u.payment
                    };
                    out.add(refund, u.at, (was.told, was.fee));
                }
            }
        }
    }
    for s in sold {
        if let Some(r) = s.reported.filter(|r| r.at > s.at) {
            out.correct(Correction {
                document: r.report,
                at: r.at,
                payment: s.payment,
                paid: s.paid,
                goods: Amount::ZERO,
                fee: r.fee - s.fee,
            });
        }
    }
    out.corrections
        .sort_by_key(|c| (c.at, c.document, c.payment));
    out
}

impl Sold {
    /// The fee known at a moment: by the report made by then, otherwise by the contract.
    fn fee_at(&self, at: Moment) -> Amount {
        match self.reported {
            Some(r) if r.at <= at => r.fee,
            Some(_) | None => self.fee,
        }
    }
}

impl AgentIncome {
    /// Adds money of committents, `(the amount, the fee in it)`.
    fn add(&mut self, payment: Payment, at: Moment, (amount, fee): (Amount, Amount)) {
        if amount.is_zero() {
            return;
        }
        let (_, c) = self
            .committents
            .entry(payment)
            .or_insert((at, Committents::default()));
        c.amount += amount;
        c.fee += fee;
    }

    /// Adds a correction to the one that its document already gives for the payment.
    fn correct(&mut self, by: Correction) {
        if by.goods.is_zero() && by.fee.is_zero() {
            return;
        }
        let same = |c: &&mut Correction| c.document == by.document && c.payment == by.payment;
        match self.corrections.iter_mut().find(same) {
            Some(c) => {
                c.goods += by.goods;
                c.fee += by.fee;
            }
            None => self.corrections.push(by),
        }
    }
}

/// The fee of a report in each of the `parts` of its proceeds: rounded by the running total, so that
/// the shares add up to the fee.
pub fn shares_of_fee(proceeds: Amount, fee: Amount, parts: &[Amount]) -> Vec<Amount> {
    let mut paid = Amount::ZERO;
    let mut before = Amount::ZERO;
    parts
        .iter()
        .map(|part| {
            paid += *part;
            let through = vat_part(fee, paid, proceeds);
            let share = through - before;
            before = through;
            share
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn at(day: &str) -> Moment {
        Moment::start_of(day.parse().unwrap())
    }

    fn payment() -> Payment {
        Payment {
            document: Id::new(),
            buyer: Ref::new(Id::new()),
        }
    }

    fn sold(paid: (Payment, &str), sale: (Id, &str), amount: &str, fee: &str) -> Sold {
        Sold {
            payment: paid.0,
            paid: at(paid.1),
            sale: sale.0,
            at: at(sale.1),
            amount: a(amount),
            fee: a(fee),
            reported: None,
        }
    }

    /// The money of committents of a payment and the fee in it.
    fn part(income: &AgentIncome, payment: Payment) -> Option<(Amount, Amount)> {
        income
            .committents
            .get(&payment)
            .map(|(_, c)| (c.amount, c.fee))
    }

    /// The document, the date and the sums of each correction.
    fn corrections(income: &AgentIncome) -> Vec<(Id, Moment, Amount, Amount)> {
        income
            .corrections
            .iter()
            .map(|c| (c.document, c.at, c.goods, c.fee))
            .collect()
    }

    /// Проданий товар оплачено двома частинами: винагорода 400,00 і 320,00.
    #[test]
    fn a_payment_of_goods_sold_gives_the_fee_in_it() {
        let (p1, p2, sale) = (payment(), payment(), Id::new());
        let income = agent_income(
            &[
                sold((p1, "2027-03-30"), (sale, "2027-03-30"), "4000", "400"),
                sold((p2, "2027-04-05"), (sale, "2027-04-05"), "3200", "320"),
            ],
            &[],
            &[],
        );
        assert_eq!(part(&income, p1), Some((a("4000"), a("400"))));
        assert_eq!(part(&income, p2), Some((a("3200"), a("320"))));
        assert!(corrections(&income).is_empty());
    }

    /// Аванс 12 000,00 без документів: дохід повністю; після продажу — зменшення на 10 800,00.
    #[test]
    fn a_sale_corrects_an_advance_no_document_told_of() {
        let (p, sale) = (payment(), Id::new());
        let income = agent_income(
            &[sold(
                (p, "2027-03-20"),
                (sale, "2027-04-10"),
                "12000",
                "1200",
            )],
            &[Advance {
                payment: p,
                paid: at("2027-03-20"),
                amount: a("12000"),
                told: Amount::ZERO,
                fee: Amount::ZERO,
            }],
            &[],
        );
        assert_eq!(part(&income, p), None);
        assert_eq!(
            corrections(&income),
            [(sale, at("2027-04-10"), a("-12000"), a("1200"))]
        );
    }

    /// Рахунок називав товар комітента, а продано власне: дохід зростає з 1 200,00 до 12 000,00.
    /// Повернення тих самих грошей знімає лише винагороду.
    #[test]
    fn an_own_sale_corrects_an_advance_by_the_invoice_and_a_refund_does_not() {
        let (p, by) = (payment(), Id::new());
        let advance = Advance {
            payment: p,
            paid: at("2027-03-20"),
            amount: a("12000"),
            told: a("12000"),
            fee: a("1200"),
        };
        let used = |own_sale| Used {
            payment: p,
            paid: at("2027-03-20"),
            by,
            at: at("2027-04-05"),
            amount: a("12000"),
            own_sale,
        };
        let sale = agent_income(&[], &[advance], &[used(true)]);
        assert_eq!(part(&sale, p), Some((a("12000"), a("1200"))));
        assert_eq!(
            corrections(&sale),
            [(by, at("2027-04-05"), a("12000"), a("-1200"))]
        );

        let refund = agent_income(&[], &[advance], &[used(false)]);
        let returned = Payment { document: by, ..p };
        assert_eq!(part(&refund, returned), Some((a("12000"), a("1200"))));
        assert!(corrections(&refund).is_empty());
    }

    /// Винагорода за звітом інша, ніж за договором: різниця — датою звіту.
    #[test]
    fn a_report_corrects_the_fee_of_the_contract() {
        let (p, sale, report) = (payment(), Id::new(), Id::new());
        let paid = Sold {
            reported: Some(Reported {
                report,
                at: at("2027-04-10"),
                fee: a("500"),
            }),
            ..sold((p, "2027-03-30"), (sale, "2027-03-30"), "4000", "400")
        };
        let income = agent_income(&[paid], &[], &[]);
        assert_eq!(part(&income, p), Some((a("4000"), a("400"))));
        assert_eq!(
            corrections(&income),
            [(report, at("2027-04-10"), Amount::ZERO, a("100"))]
        );
    }

    #[test]
    fn the_shares_of_a_fee_add_up_to_it() {
        let shares = shares_of_fee(a("100"), a("10"), &[a("33.33"), a("33.33"), a("33.34")]);
        assert_eq!(shares, [a("3.33"), a("3.34"), a("3.33")]);
        assert_eq!(shares.into_iter().sum::<Amount>(), a("10"));
    }
}
