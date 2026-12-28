//! The costs of repairing defects on 24, divided between the losses within and above the norms.
//!
//! The costs of a document that names its act follow the mark of the act (НП(С)БО 16 п. 14: the
//! losses from a defect are «витрати на виправлення такого технічно неминучого браку»; п. 11: the
//! costs above the norms are not in the production cost). The costs of the documents without an act
//! follow the fixable acts of the month when these are of one kind. For acts of both kinds no norm
//! gives the method: the costs are divided by the quantity of the repaired units, and a notice names
//! the sums.

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;

use super::money;
use super::production_defects::ActShare;
use crate::domain::calc::{Sub, allocate};
use crate::queries::month_data::{DefectActRec, DefectValue, MonthData, Repairs};
use crate::rules::notices::ProductionNotice;
use module_sdk_ledger::kernel::{Exact, Rounding};

/// The costs of the repairs by the kind of the loss.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct RepairLoss {
    pub within: Amount,
    pub over: Amount,
    /// The costs that no fixable act of the month stands for.
    pub left: Amount,
    /// The part divided by the quantities.
    pub by_quantity: Option<ByQuantity>,
}

/// The costs without an act, divided by the quantity of the repaired units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ByQuantity {
    pub within: Amount,
    pub over: Amount,
    pub qty_within: Qty,
    pub qty_over: Qty,
}

impl ByQuantity {
    fn total(&self) -> Amount {
        self.within + self.over
    }

    /// The costs that fall on `qty` of the repaired units.
    fn of(&self, qty: Qty) -> Amount {
        qty.share_of(self.qty_within + self.qty_over, self.total())
    }
}

impl RepairLoss {
    pub fn of(repairs: &Repairs, acts: &[ActShare]) -> Result<Self> {
        let named = |within: bool| -> Amount {
            (repairs.named.iter())
                .filter(|(act, _)| act.within == within)
                .map(|(_, amount)| *amount)
                .sum()
        };
        let mut loss = RepairLoss {
            within: named(true),
            over: named(false),
            ..RepairLoss::default()
        };
        let units = |within: bool| -> Qty {
            (acts.iter())
                .filter(|act| act.within == within)
                .filter_map(|act| act.repaired)
                .sum()
        };

        let (qty_within, qty_over) = (units(true), units(false));
        match (qty_within.is_positive(), qty_over.is_positive()) {
            (false, false) => loss.left = repairs.unnamed,
            (true, false) => loss.within += repairs.unnamed,
            (false, true) => loss.over += repairs.unnamed,
            (true, true) if repairs.unnamed.is_zero() => {}
            (true, true) => {
                let weights = [Exact::from(qty_within), Exact::from(qty_over)];
                let [within, over] = allocate(repairs.unnamed, &weights)?[..] else {
                    return Err(Error::internal(
                        "розподіл витрат на виправлення на дві частини",
                    ));
                };
                loss.within += within;
                loss.over += over;
                loss.by_quantity = Some(ByQuantity {
                    within,
                    over,
                    qty_within,
                    qty_over,
                });
                loss.cover_reductions(acts);
            }
        }
        Ok(loss)
    }

    /// A recovery may exceed the share that the quantities give to its act. The share is an
    /// estimate, so the act does not fall below zero: the other kind bears the less.
    fn cover_reductions(&mut self, acts: &[ActShare]) {
        let reduced = |within: bool| -> Amount {
            let sum: Exact = (acts.iter())
                .filter(|act| act.within == within && act.repaired.is_some())
                .map(|act| act.reduced)
                .sum();
            sum.round(Rounding::Kopeck)
        };
        let short = |costs: Amount, reduced: Amount| (reduced - costs).max(Amount::ZERO);
        let (over, within) = (
            short(self.over, reduced(false)),
            short(self.within, reduced(true)),
        );
        self.over += over - within;
        self.within += within - over;
    }
}

/// The notices on the costs divided by the quantities, for the product `name` of the division `shop`.
pub(super) fn notices(
    data: &MonthData,
    key: &(Sub, Sub),
    (shop, name): (&str, &str),
    loss: &RepairLoss,
) -> Vec<Diagnostic> {
    let Some(split) = &loss.by_quantity else {
        return Vec::new();
    };
    let mut notices = vec![Diagnostic::from(Notice::new(
        ProductionNotice::RepairsByQuantity,
        format!(
            "{shop}: витрати на виправлення браку «{name}» {} без акта в документі поділено за кількістю виправлених виробів: у межах норм {} ({} од.), понад норми {} ({} од.)",
            money(split.total()),
            money(split.within),
            format::qty(split.qty_within),
            money(split.over),
            format::qty(split.qty_over)
        ),
    ))];
    let recovered = |act: &&DefectActRec| {
        act.value == DefectValue::Repair && !act.within && act.recovered().is_positive()
    };
    for act in (data.defect_acts.get(key).into_iter().flatten()).filter(recovered) {
        notices.push(Diagnostic::from(Notice::new(
            ProductionNotice::RecoveryByQuantity,
            format!(
                "{shop}: за актом про брак {} утримано й пред'явлено {}, а витрати на його виправлення обліком не доведено: за кількістю виробів на нього припадає {}. Укажіть акт у вимогах на виправлення",
                act.number,
                money(act.recovered()),
                money(split.of(act.qty))
            ),
        )));
    }
    notices
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amt(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn repair(within: bool, qty: &str, reduced: &str) -> ActShare {
        ActShare {
            within,
            repaired: Some(qty.parse().unwrap()),
            cost: Exact::ZERO,
            reduced: amt(reduced).exact(),
        }
    }

    fn unnamed(amount: &str) -> Repairs {
        Repairs {
            named: Vec::new(),
            unnamed: amt(amount),
        }
    }

    fn parts(loss: &RepairLoss) -> (Amount, Amount, Amount) {
        (loss.within, loss.over, loss.left)
    }

    #[test]
    fn the_acts_of_one_kind_take_all_the_costs() {
        let loss = RepairLoss::of(&unnamed("22.5"), &[repair(true, "5", "0")]).unwrap();
        assert_eq!(parts(&loss), (amt("22.5"), Amount::ZERO, Amount::ZERO));
        assert_eq!(loss.by_quantity, None);
    }

    #[test]
    fn without_a_fixable_act_the_costs_are_left() {
        let loss = RepairLoss::of(&unnamed("22.5"), &[]).unwrap();
        assert_eq!(parts(&loss), (Amount::ZERO, Amount::ZERO, amt("22.5")));
    }

    #[test]
    fn the_acts_of_both_kinds_take_the_costs_by_quantity() {
        // 3 940,00 × 10 / 15 = 2 626,67; the rest 1 313,33
        let acts = [repair(true, "10", "0"), repair(false, "5", "0")];
        let loss = RepairLoss::of(&unnamed("3940"), &acts).unwrap();
        assert_eq!(parts(&loss), (amt("2626.67"), amt("1313.33"), Amount::ZERO));
    }

    #[test]
    fn a_recovery_above_the_estimate_is_covered() {
        // 2 500,00 recovered against 1 313,33: 2 500,00 − 2 500,00 = 0 above, 1 440,00 within
        let acts = [repair(true, "10", "0"), repair(false, "5", "2500")];
        let loss = RepairLoss::of(&unnamed("3940"), &acts).unwrap();
        assert_eq!(parts(&loss), (amt("1440"), amt("2500"), Amount::ZERO));
    }
}
