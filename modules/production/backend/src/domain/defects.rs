//! The value of the defective units of a product, divided between the acts that found them. Every
//! unit takes the actual cost of a unit of the month, but no act falls below what it already
//! credits to 24: the waste taken to stock, the recovery from the culprit, the claim. КЗпП ст. 133
//! holds the employee liable «у розмірі заподіяної з їх вини шкоди», so a recovery above the damage
//! is not an income of the enterprise and not a reduction of the losses of another act: 24 of the
//! act closes to zero, and the accountant reduces the recovery.

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;

use super::calc::allocate;

/// The defective units of one act.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Defective {
    pub qty: Qty,
    /// What the act credits to 24.
    pub reduced: Amount,
}

impl Defective {
    fn at(&self, unit: Exact) -> Exact {
        (unit * Exact::from(self.qty)).max_of(self.reduced.exact())
    }
}

/// The values of the acts at the actual cost of a `unit`.
pub fn at_unit(unit: Exact, acts: &[Defective]) -> Vec<Exact> {
    acts.iter().map(|act| act.at(unit)).collect()
}

/// The weights that divide the `total` that [`at_unit`] gave back into the values of the acts.
pub fn of_total(total: Amount, acts: &[Defective]) -> Vec<Exact> {
    let mut at_floor = vec![false; acts.len()];
    loop {
        let (mut rest, mut qty) = (total.exact(), Exact::ZERO);
        for (act, floor) in acts.iter().zip(&at_floor) {
            if *floor {
                rest -= act.reduced.exact();
            } else {
                qty += Exact::from(act.qty);
            }
        }
        let Some(unit) = rest.checked_div(qty) else {
            // Every act is at its floor.
            return at_unit(Exact::ZERO, acts);
        };
        let mut settled = true;
        for (act, floor) in acts.iter().zip(at_floor.iter_mut()) {
            if !*floor && unit * Exact::from(act.qty) < act.reduced.exact() {
                *floor = true;
                settled = false;
            }
        }
        if settled {
            return at_unit(unit, acts);
        }
    }
}

/// The parts of `amount` (the value of an article) by the values of the acts.
pub fn parts(amount: Amount, values: &[Exact]) -> Result<Vec<Amount>> {
    if values.iter().all(|value| *value <= Exact::ZERO) {
        return Ok(vec![Amount::ZERO; values.len()]);
    }
    allocate(amount, values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amt(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn act(qty: &str, reduced: &str) -> Defective {
        Defective {
            qty: qty.parse().unwrap(),
            reduced: amt(reduced),
        }
    }

    #[test]
    fn every_unit_takes_the_actual_cost() {
        let acts = [act("2", "160"), act("2", "0")];
        let values = at_unit(amt("150").exact(), &acts);
        assert_eq!(values, [amt("300").exact(), amt("300").exact()]);
        assert_eq!(of_total(amt("600"), &acts), values);
    }

    #[test]
    fn an_act_keeps_what_it_already_credits() {
        // 2 × 2 500,00 = 5 000,00, less than 240,00 + 5 160,00
        let acts = [act("2", "5400"), act("1", "0")];
        let values = at_unit(amt("2500").exact(), &acts);
        assert_eq!(values, [amt("5400").exact(), amt("2500").exact()]);
        assert_eq!(of_total(amt("7900"), &acts), values);
    }

    #[test]
    fn a_total_without_value_has_no_parts() {
        assert_eq!(
            parts(Amount::ZERO, &at_unit(Exact::ZERO, &[act("1", "0")])).unwrap(),
            [Amount::ZERO]
        );
    }
}
