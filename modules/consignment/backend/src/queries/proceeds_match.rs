//! Which money of the buyers pays for the goods of a committent, and which report shows them. Pure:
//! the events come from [`super::committent_proceeds`] in time order.
//!
//! The law names no order in which the money covers the sales; the earliest debt is first, as the
//! settlements are kept. A report takes the sales of its items from the earliest too.

use std::collections::{BTreeMap, VecDeque};

use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

/// Goods of a committent sold, or shown in a report.
#[derive(Debug, Clone, Copy)]
pub struct GoodsMove {
    pub document: Id,
    pub item: Ref<Item>,
    /// VAT included; positive for both.
    pub amount: Amount,
    pub sold: bool,
}

/// What changed the debt of a buyer under one contract.
#[derive(Debug, Clone, Copy)]
pub enum BuyerEvent {
    /// A debt; `sale`: the sale of goods of a committent it comes from.
    Debt { sale: Option<Id>, amount: Amount },
    /// The debt is settled, or an advance is paid.
    Settled(Amount),
}

/// A part of a settlement that covers a debt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paid {
    /// The index of the event of the settlement.
    pub settled: usize,
    /// The index of the later of the settlement and the debt.
    pub matched: usize,
    /// The sale of goods of a committent paid for; `None`: another debt.
    pub sale: Option<Id>,
    pub amount: Amount,
}

/// How the settlements of a buyer cover its debts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matches {
    pub paid: Vec<Paid>,
    /// The settlements that no debt has used up: the index of the event and what is left.
    pub ahead: Vec<(usize, Amount)>,
}

impl Matches {
    /// What of the settlement `event` ran ahead of the debts of its moment; later debts do not
    /// change it.
    pub fn advance(&self, event: usize) -> Amount {
        let used = self.used_later().filter(|p| p.settled == event);
        let left = self.ahead.iter().filter(|(at, _)| *at == event);
        used.map(|p| p.amount).sum::<Amount>() + left.map(|(_, a)| *a).sum::<Amount>()
    }

    /// The parts of the advances that later debts used up.
    pub fn used_later(&self) -> impl Iterator<Item = &Paid> {
        self.paid.iter().filter(|p| p.matched > p.settled)
    }

    /// What of the settlement `event` paid at once for the goods of committents sold before.
    pub fn committents_at_once(&self, event: usize) -> Amount {
        let at_once = |p: &&Paid| p.settled == event && p.matched == event && p.sale.is_some();
        self.paid.iter().filter(at_once).map(|p| p.amount).sum()
    }
}

/// A part of a sale: the report it is in (`None`: none yet) and its amount.
pub type ReportedPart = (Option<Id>, Amount);

/// The sales by document, split by the reports, in the order of the reports; the rest that no report
/// shows is last.
pub fn reported(moves: &[GoodsMove]) -> BTreeMap<Id, VecDeque<ReportedPart>> {
    let mut left: BTreeMap<Ref<Item>, VecDeque<(Id, Amount)>> = BTreeMap::new();
    let mut out: BTreeMap<Id, VecDeque<ReportedPart>> = BTreeMap::new();
    for m in moves {
        let sales = left.entry(m.item).or_default();
        if m.sold {
            sales.push_back((m.document, m.amount));
            continue;
        }
        let mut rest = m.amount;
        while rest.is_positive()
            && let Some((sale, amount)) = sales.front_mut()
        {
            let part = rest.min_of(*amount);
            add(out.entry(*sale).or_default(), Some(m.document), part);
            *amount -= part;
            rest -= part;
            if !amount.is_positive() {
                sales.pop_front();
            }
        }
    }
    for (sale, amount) in left.into_values().flatten() {
        add(out.entry(sale).or_default(), None, amount);
    }
    out
}

/// Adds a part of a sale to the report it is in: a report shows several items of a sale.
fn add(parts: &mut VecDeque<ReportedPart>, report: Option<Id>, amount: Amount) {
    match parts.iter_mut().find(|(r, _)| *r == report) {
        Some((_, sum)) => *sum += amount,
        None => parts.push_back((report, amount)),
    }
}

/// Covers the debts of a buyer under one contract with its settlements, the earliest first.
pub fn matches(events: &[BuyerEvent]) -> Matches {
    let mut debts: VecDeque<(Option<Id>, usize, Amount)> = VecDeque::new();
    let mut ahead: VecDeque<(usize, Amount)> = VecDeque::new();
    let mut paid = Vec::new();
    for (at, event) in events.iter().enumerate() {
        match *event {
            BuyerEvent::Debt { sale, amount } => debts.push_back((sale, at, amount)),
            BuyerEvent::Settled(amount) => ahead.push_back((at, amount)),
        }

        while let (Some((sale, debt_at, debt)), Some((settled, money))) =
            (debts.front_mut(), ahead.front_mut())
        {
            let part = (*debt).min_of(*money);
            if part.is_positive() {
                paid.push(Paid {
                    settled: *settled,
                    matched: (*debt_at).max(*settled),
                    sale: *sale,
                    amount: part,
                });
            }
            *debt -= part;
            *money -= part;
            let (debt_paid, money_spent) = (!debt.is_positive(), !money.is_positive());
            if debt_paid {
                debts.pop_front();
            }
            if money_spent {
                ahead.pop_front();
            }
        }
    }
    Matches {
        paid,
        ahead: ahead.into_iter().filter(|(_, a)| a.is_positive()).collect(),
    }
}

/// The part of an advance for goods of committents: `share` of the whole payment, less what paid
/// at once for the goods sold before, but no more than the `advance`.
pub fn committents_part(share: Amount, at_once: Amount, advance: Amount) -> Amount {
    (share - at_once).max_of(Amount::ZERO).min_of(advance)
}

/// Takes `amount` of a sale from its parts by report, the earliest first; what the parts do not
/// cover is in no report.
pub fn take(parts: &mut VecDeque<ReportedPart>, amount: Amount) -> Vec<ReportedPart> {
    let mut left = amount;
    let mut out = Vec::new();
    while left.is_positive() {
        let Some((report, rest)) = parts.front_mut() else {
            out.push((None, left));
            break;
        };
        let part = left.min_of(*rest);
        if part.is_positive() {
            out.push((*report, part));
        }
        *rest -= part;
        left -= part;
        if !rest.is_positive() {
            parts.pop_front();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn debt(sale: Option<Id>, s: &str) -> BuyerEvent {
        BuyerEvent::Debt { sale, amount: a(s) }
    }

    fn rows(events: &[BuyerEvent]) -> Vec<(usize, usize, Amount)> {
        matches(events)
            .paid
            .into_iter()
            .filter(|p| p.sale.is_some())
            .map(|p| (p.settled, p.matched, p.amount))
            .collect()
    }

    /// Продаж 7 200,00 сплачено двома частинами: 4 000,00 і 3 200,00.
    #[test]
    fn two_payments_of_one_sale() {
        let sale = Id::new();
        let events = [
            debt(Some(sale), "7200"),
            BuyerEvent::Settled(a("4000")),
            BuyerEvent::Settled(a("3200")),
        ];
        assert_eq!(rows(&events), [(1, 1, a("4000")), (2, 2, a("3200"))]);
    }

    /// Аванс 5 000,00 стає грошима за товар комітента разом із продажем; власний продаж 1 000,00,
    /// що був раніше, сплачено першим.
    #[test]
    fn an_advance_and_a_sale_of_our_own() {
        let sale = Id::new();
        let events = [
            debt(None, "1000"),
            BuyerEvent::Settled(a("5000")),
            debt(Some(sale), "7200"),
            BuyerEvent::Settled(a("3200")),
        ];
        assert_eq!(rows(&events), [(1, 2, a("4000")), (3, 3, a("3200"))]);
    }

    /// Борг 1 000,00, сплачено 12 000,00: наперед — 11 000,00. Подальші продажі аванс дня оплати не
    /// змінюють: власний на 5 000,00 і чужий на 4 000,00 лише показують, що його закрило.
    #[test]
    fn later_sales_do_not_change_the_advance() {
        let sale = Id::new();
        let events = [
            debt(None, "1000"),
            BuyerEvent::Settled(a("12000")),
            debt(None, "5000"),
            debt(Some(sale), "4000"),
        ];
        for known in 2..=events.len() {
            assert_eq!(matches(&events[..known]).advance(1), a("11000"));
        }

        let all = matches(&events);
        let used: Vec<_> = all.used_later().map(|p| (p.sale, p.amount)).collect();
        assert_eq!(used, [(None, a("5000")), (Some(sale), a("4000"))]);
        assert_eq!(all.committents_at_once(1), a("0"));
    }

    /// Рахунок: власне 5 000,00 і чужий товар 7 000,00, сплачено 12 000,00. Якщо чужого на 3 000,00
    /// вже було продано, наперед за чужий товар — ще 4 000,00.
    #[test]
    fn an_advance_by_the_rows_of_the_invoice() {
        assert_eq!(committents_part(a("7000"), a("0"), a("12000")), a("7000"));
        assert_eq!(committents_part(a("7000"), a("3000"), a("9000")), a("4000"));
        assert_eq!(committents_part(a("7000"), a("7000"), a("5000")), a("0"));
    }

    /// Продано на 7 200,00, у звіті 4 800,00: решта 2 400,00 — без звіту.
    #[test]
    fn a_report_of_a_part_of_the_sale() {
        let (sale, report, item) = (Id::new(), Id::new(), Ref::new(Id::new()));
        let goods = |document, sold, s| GoodsMove {
            document,
            item,
            amount: a(s),
            sold,
        };
        let mut parts = reported(&[goods(sale, true, "7200"), goods(report, false, "4800")]);
        let of_sale = parts.get_mut(&sale).unwrap();
        assert_eq!(
            take(of_sale, a("5000")),
            [(Some(report), a("4800")), (None, a("200"))]
        );
        assert_eq!(take(of_sale, a("2200")), [(None, a("2200"))]);
    }
}
