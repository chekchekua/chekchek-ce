//! The costs of a capitalized object by the date the criteria were met: the earlier ones are never a
//! part of the asset (НП(С)БО 8 п. 8). What is taken off the object reduces the costs the operation
//! names. If it names none and the object has both, the later costs are reduced: the only order that
//! cannot overstate the asset (НП(С)БО 1 розд. III п. 6, prudence).

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;

/// Which costs an operation that takes an amount off the object is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum About {
    /// The document it is based on is from before the criteria.
    Early,
    /// The document it is based on is from the date of the criteria or later.
    Late,
    /// The costs go to 941, the account of the costs that never become an asset (п. 8, 9): the
    /// early ones while the object has them.
    Expensed,
    /// Nothing says it.
    Unnamed,
}

/// What happened to the object on 23 since the criteria were met.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Cost(Amount),
    Taken(About, Amount),
}

/// What the month being closed says about the early costs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EarlyCosts {
    /// The early costs still on 23.
    pub left: Amount,
    /// Taken off the later costs in the month although nothing says which costs these are.
    pub unnamed: Amount,
    /// Expensed to 941 in the month: counted as early costs, and what the later ones gave.
    pub expensed: (Amount, Amount),
}

/// The state of the object while its months are read.
struct Costs {
    early: Amount,
    late: Amount,
    /// The object has had costs since the criteria were met.
    any_late: bool,
}

impl Costs {
    fn add(&mut self, cost: Amount) {
        self.late += cost;
        self.any_late |= cost.is_positive();
    }

    /// Takes `amount` off, returning the part of the early costs in it.
    fn take(&mut self, about: About, amount: Amount) -> Amount {
        let from_early = match about {
            About::Late => Amount::ZERO,
            About::Unnamed if self.any_late => {
                (amount - self.late.max_of(Amount::ZERO)).max_of(Amount::ZERO)
            }
            About::Early | About::Expensed | About::Unnamed => amount,
        }
        .min_of(self.early);
        self.early -= from_early;
        self.late -= amount - from_early;
        from_early
    }
}

/// The early costs left on 23 at the end of `period`: `early` at the date of the criteria and the
/// `changes` by month since. In a month the costs come first, then the operations that name the
/// costs, so the order of the documents within it changes nothing.
pub fn early_costs(
    early: Amount,
    changes: &BTreeMap<Period, Vec<Change>>,
    period: Period,
) -> EarlyCosts {
    let mut costs = Costs {
        early,
        late: Amount::ZERO,
        any_late: false,
    };
    let mut out = EarlyCosts::default();
    for (month, changes) in changes {
        let mut taken: Vec<(About, Amount)> = Vec::new();
        for change in changes {
            match change {
                Change::Cost(amount) => costs.add(*amount),
                Change::Taken(about, amount) => taken.push((*about, *amount)),
            }
        }
        taken.sort_by_key(|(about, _)| *about);
        for (about, amount) in taken {
            let had_early = costs.early.is_positive();
            let from_early = costs.take(about, amount);
            if *month != period || !had_early {
                continue;
            }
            let from_late = amount - from_early;
            match about {
                About::Unnamed => out.unnamed += from_late,
                About::Expensed => {
                    out.expensed.0 += from_early;
                    out.expensed.1 += from_late;
                }
                About::Early | About::Late => {}
            }
        }
    }
    out.left = costs.early;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::kernel::period;

    fn a(hryvnias: i64) -> Amount {
        Amount::from_int(hryvnias)
    }

    fn run(changes: Vec<Change>) -> EarlyCosts {
        let month = period!(2027, 2);
        early_costs(a(10000), &BTreeMap::from([(month, changes)]), month)
    }

    #[test]
    fn an_unnamed_removal_reduces_the_later_costs() {
        let r = run(vec![
            Change::Taken(About::Unnamed, a(4000)),
            Change::Cost(a(50000)),
        ]);
        assert_eq!((r.left, r.unnamed), (a(10000), a(4000)));
    }

    #[test]
    fn with_early_costs_only_there_is_nothing_to_ask() {
        let r = run(vec![Change::Taken(About::Unnamed, a(4000))]);
        assert_eq!((r.left, r.unnamed), (a(6000), Amount::ZERO));
    }

    #[test]
    fn an_unnamed_removal_over_the_later_costs_takes_the_early_ones() {
        let r = run(vec![
            Change::Cost(a(3000)),
            Change::Taken(About::Unnamed, a(4000)),
        ]);
        assert_eq!((r.left, r.unnamed), (a(9000), a(3000)));
    }

    #[test]
    fn a_named_document_decides() {
        let r = run(vec![
            Change::Cost(a(50000)),
            Change::Taken(About::Early, a(4000)),
            Change::Taken(About::Late, a(1000)),
        ]);
        assert_eq!((r.left, r.unnamed), (a(6000), Amount::ZERO));
    }

    #[test]
    fn the_expensed_costs_are_the_early_ones_while_there_are_any() {
        let r = run(vec![
            Change::Cost(a(50000)),
            Change::Taken(About::Expensed, a(12000)),
        ]);
        assert_eq!((r.left, r.expensed), (Amount::ZERO, (a(10000), a(2000))));
    }

    #[test]
    fn the_notes_are_only_about_the_month_being_closed() {
        let changes = BTreeMap::from([(
            period!(2027, 2),
            vec![
                Change::Cost(a(50000)),
                Change::Taken(About::Unnamed, a(4000)),
            ],
        )]);
        let r = early_costs(a(10000), &changes, period!(2027, 3));
        assert_eq!((r.left, r.unnamed), (a(10000), Amount::ZERO));
    }
}
