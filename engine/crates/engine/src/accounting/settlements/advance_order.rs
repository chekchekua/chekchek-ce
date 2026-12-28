//! The advances of a currency contract in the order they were paid: a supply takes the oldest one
//! first, each at the rate of its own day (НП(С)БО 21 п. 6: «виходячи з послідовності здійснення
//! авансових платежів» for advances issued, «виходячи з послідовності одержання авансових платежів»
//! for advances received). Two advances of 1 000 USD at 40,00 and 41,00 and two sales of 1 000 USD
//! give an income of 40 000,00 and 41 000,00.
//!
//! The advances are read from the movements of `settlements` before the supply, deal by deal
//! ([`super::invoice`]), as **parts**: a payment above the debt adds one, and what a document takes
//! leaves the oldest. The hryvnias are always those of the books:
//!
//! * a document that took another value than that of the oldest parts (the average one: a supply of
//!   the days before [`ADVANCES_IN_ORDER`], a refund in money) leaves the rest at what is left of
//!   the hryvnias, and that rest is one part from then on. Nothing is taken twice or lost;
//! * when the parts do not add up to the advance account (an entry by hand), the supply takes the
//!   average value of the account.

use kernel::{Amount, CurAmount, Currency, FxRate, Id, Moment, MomentBound, Valued};

use super::invoice;
use super::queries::SettlementKey;
use super::register::SettlementRecord;
use super::service::{Balance, advance_offset_in};
use crate::accounting::fx::DocumentValuation;
use crate::accounting::rule_start::{ChangedRule, GivenIn, acts_on};
use crate::accounting::vat::liability::share;
use crate::document::Document;
use crate::error::{Error, Result};
use crate::posting::BoundedReads;
use crate::registers::StoredMovement;

/// A supply takes the advances of a currency contract in the order of their payment. Formerly it took
/// their average value.
pub const ADVANCES_IN_ORDER: ChangedRule = ChangedRule {
    code: "engine.fx_advances_in_order",
    change: "валютні аванси зараховуються за черговістю оплат, кожен за своїм курсом, а не за середнім",
    given_in: &[GivenIn::Result, GivenIn::VatReturn],
};

/// The open advances of one deal, the oldest first, each in the currency of the contract with its
/// hryvnias.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenAdvances {
    parts: Vec<Valued>,
    /// The debt of the deal: a payment settles it first.
    debt: CurAmount,
}

/// What one document moves a deal by, signed as the register.
#[derive(Debug, Clone, Copy)]
struct Moved {
    cur: CurAmount,
    /// The hryvnias of the document's own movements.
    own: Amount,
    /// The same with the exchange difference that the calculator wrote on it.
    all: Amount,
}

/// `cur` worth `uah`.
fn worth(cur: CurAmount, uah: Amount) -> Result<Valued> {
    Valued::new(cur, uah).ok_or_else(|| Error::internal("аванс у гривні має інші гривні"))
}

impl OpenAdvances {
    fn none(currency: Currency) -> Self {
        OpenAdvances {
            parts: Vec::new(),
            debt: CurAmount::zero(currency),
        }
    }

    fn total(&self) -> Result<Valued> {
        let mut sum = Valued::zero(self.debt.currency());
        for part in &self.parts {
            sum = sum.checked_add(*part)?;
        }
        Ok(sum)
    }

    fn apply(&mut self, m: Moved) -> Result<()> {
        if m.cur.is_negative() {
            self.pay(worth(m.cur.abs(), m.own.abs())?)
        } else if m.cur.is_positive() {
            self.take(worth(m.cur, m.all)?)
        } else {
            Ok(())
        }
    }

    /// A payment, or a return: the part above the debt is a new advance.
    fn pay(&mut self, paid: Valued) -> Result<()> {
        let (cur, uah) = (paid.cur(), paid.uah());
        let settled = self.debt.min_of(cur)?;
        self.debt = self.debt.checked_sub(settled)?;
        let rest = cur.checked_sub(settled)?;
        if rest.is_positive() {
            let settled = share(uah, settled.amount(), cur.amount());
            self.parts.push(worth(rest, uah - settled)?);
        }
        Ok(())
    }

    /// A supply or a refund. When it takes only a part of the advances, all its hryvnias are theirs.
    fn take(&mut self, taken: Valued) -> Result<()> {
        let open = self.total()?;
        let rest = open.cur().checked_sub(taken.cur())?;
        if !rest.is_positive() {
            self.parts.clear();
            self.debt = self.debt.checked_add(rest.abs())?;
            return Ok(());
        }

        let in_order = self.take_oldest(taken.cur())?;
        if (in_order.uah() - taken.uah()).abs() > kopeck() {
            self.parts = vec![open.checked_sub(taken)?];
        }
        Ok(())
    }

    /// Takes `cur` from the oldest parts.
    fn take_oldest(&mut self, cur: CurAmount) -> Result<Valued> {
        let mut want = cur;
        let mut out = Valued::zero(cur.currency());
        for part in &mut self.parts {
            let taken = part.cur().min_of(want)?;
            let value = if taken == part.cur() {
                *part
            } else {
                let uah = share(part.uah(), taken.amount(), part.cur().amount());
                worth(taken, uah)?
            };
            *part = part.checked_sub(value)?;
            want = want.checked_sub(taken)?;
            out = out.checked_add(value)?;
        }
        self.parts.retain(|p| p.cur().is_positive());
        Ok(out)
    }
}

/// The rounding of one part.
fn kopeck() -> Amount {
    Amount::from_scaled(1)
}

/// The document that takes the advances: what stands before it is read without its own rows.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taker {
    pub org: Id,
    pub document: Id,
    pub moment: Moment,
}

impl Taker {
    pub(crate) fn of(doc: &Document) -> Taker {
        Taker {
            org: doc.org,
            document: doc.id,
            moment: doc.moment(),
        }
    }
}

/// Values the supply `doc` of `total` (in the currency of its contract, at the `rate` of the day)
/// against the `balance` of its settlements just before it: what the advances cover is at their
/// hryvnias, the oldest first, and the rest at the rate (НП(С)БО 21 п. 5, 6).
pub fn supply_valuation(
    ctx: &dyn BoundedReads,
    doc: &Document,
    key: SettlementKey,
    balance: Balance,
    total: CurAmount,
    rate: &FxRate,
) -> Result<DocumentValuation> {
    let offset = advance_offset_in_order(ctx, doc, key, balance, total)?;
    DocumentValuation::new(total, offset, rate)
}

/// The part of `total` that the advance `balance` covers, as [`advance_offset_in`], with the
/// hryvnias of the oldest advances of the deal `key` that `doc` settles.
fn advance_offset_in_order(
    ctx: &dyn BoundedReads,
    doc: &Document,
    key: SettlementKey,
    balance: Balance,
    total: CurAmount,
) -> Result<Valued> {
    let average = advance_offset_in(balance, total)?;
    let advance = balance.offsettable_advance();
    if !total.currency().is_foreign()
        || !average.cur().is_positive()
        || average.cur() == advance.cur()
    {
        return Ok(average);
    }

    let at = MomentBound::Before(doc.moment());
    let deals = match invoice::settled_balances(ctx, doc, key, at)? {
        Some((deal, balances)) => balances.reached(deal),
        None => vec![None],
    };
    let in_order = value_in_order(ctx, Taker::of(doc), key, &deals, advance, average.cur())?;
    if let Some(in_order) = in_order {
        return Ok(in_order);
    }
    // The books do not tell the advances apart, so their average value stands.
    Ok(average)
}

/// The value of `cur` of the oldest advances on `deals` of `key` before the document `by`; `None`
/// when it is of the days of the former rule or the advances do not add up to `advance`.
pub(crate) fn value_in_order(
    ctx: &dyn BoundedReads,
    by: Taker,
    key: SettlementKey,
    deals: &[Option<Id>],
    advance: Valued,
    cur: CurAmount,
) -> Result<Option<Valued>> {
    if !acts_on(ctx, &by.org, &ADVANCES_IN_ORDER, by.moment.date)? {
        return Ok(None);
    }
    let movements = ctx.key_movements(
        SettlementRecord::CODE,
        &by.org,
        &key.reg_key(),
        None,
        Some(MomentBound::Before(by.moment)),
    )?;
    let earlier: Vec<&StoredMovement> = movements
        .iter()
        .filter(|m| m.recorder_id != by.document)
        .collect();

    let mut open = OpenAdvances::none(cur.currency());
    for deal in deals {
        let of_deal = of_deal(&earlier, *deal, cur.currency())?;
        open.parts.extend(of_deal.parts);
    }
    let sum = open.total()?;
    let rounding: Amount = open.parts.iter().map(|_| kopeck()).sum();
    if sum.cur() != advance.cur() || (sum.uah() - advance.uah()).abs() > rounding {
        return Ok(None);
    }
    open.take_oldest(cur).map(Some)
}

/// The open advances of `deal` after `movements`.
fn of_deal(
    movements: &[&StoredMovement],
    deal: Option<Id>,
    currency: Currency,
) -> Result<OpenAdvances> {
    let f = SettlementRecord::F;
    let mut steps: Vec<(Id, Moved)> = Vec::new();
    for m in movements {
        if m.row.dim_id(invoice::dim())? != deal {
            continue;
        }
        let signed = |v: Amount| if m.sign < 0 { -v } else { v };
        let uah = signed(m.row.amount(f.amount.name())?);
        let cur = CurAmount::new(signed(m.row.amount(f.cur_amount.name())?), currency);
        let own = if m.source == "primary" {
            uah
        } else {
            Amount::ZERO
        };
        match steps.last_mut() {
            Some((recorder, step)) if *recorder == m.recorder_id => {
                step.cur = step.cur.checked_add(cur)?;
                step.own += own;
                step.all += uah;
            }
            _ => steps.push((m.recorder_id, Moved { cur, own, all: uah })),
        }
    }

    let mut open = OpenAdvances::none(currency);
    for (_, step) in steps {
        open.apply(step)?;
    }
    Ok(open)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usd(v: &str) -> CurAmount {
        CurAmount::new(v.parse().unwrap(), Currency::parse("USD").unwrap())
    }

    fn part(cur: &str, uah: &str) -> Valued {
        Valued::new(usd(cur), uah.parse().unwrap()).unwrap()
    }

    fn none() -> OpenAdvances {
        OpenAdvances::none(usd("0").currency())
    }

    fn two_advances() -> OpenAdvances {
        let mut open = none();
        open.pay(part("1000", "40000")).unwrap();
        open.pay(part("1000", "41000")).unwrap();
        open
    }

    #[test]
    fn the_oldest_advance_is_taken_first() {
        let mut open = two_advances();
        assert_eq!(
            open.take_oldest(usd("1000")).unwrap(),
            part("1000", "40000")
        );
        assert_eq!(open.parts, [part("1000", "41000")]);
    }

    #[test]
    fn a_supply_takes_a_part_of_the_next_advance() {
        // 1 000 × 40 + 500 × 41
        let mut open = two_advances();
        assert_eq!(
            open.take_oldest(usd("1500")).unwrap(),
            part("1500", "60500")
        );
        assert_eq!(open.parts, [part("500", "20500")]);
    }

    #[test]
    fn a_document_at_the_average_value_leaves_one_advance() {
        let mut open = two_advances();
        open.take(part("1000", "40500")).unwrap();
        assert_eq!(open.parts, [part("1000", "40500")]);
    }

    #[test]
    fn a_payment_first_settles_the_debt() {
        // 1 000 of 3 000 settle the debt: the advance keeps 2 000 × 41
        let mut open = none();
        open.take(part("1000", "40000")).unwrap();
        open.pay(part("3000", "123000")).unwrap();
        assert_eq!(open.parts, [part("2000", "82000")]);
        assert_eq!(open.debt, usd("0"));
    }

    #[test]
    fn a_supply_above_the_advances_leaves_a_debt() {
        let mut open = two_advances();
        open.take(part("5000", "207000")).unwrap();
        assert_eq!((open.parts.len(), open.debt), (0, usd("3000")));
    }
}
