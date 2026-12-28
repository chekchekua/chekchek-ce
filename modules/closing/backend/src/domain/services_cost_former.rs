//! The rule of the step `closing.services_cost` for the months closed before the update that
//! brought the closing by cost objects ([`crate::model::changed_rules::COST_OBJECTS`]): such a month
//! closed again gives the entries it was closed with. The rule in force is in
//! [`super::services_cost`].
//!
//! What differs: a count acts on an object and on the pool only in a month with revenue; the share
//! goes from the start, not from the last count; nothing is a storno; a completed object is not
//! told from the others.

use module_sdk_ledger::kernel::{Amount, Exact, Rounding};

use super::services_cost::{
    ContractTerms, Counted, Decision, MonthActivity, ObjectFacts, ObjectWhy, PoolWhy, clamp,
    pool_decision as pool_in_force,
};
use crate::model::policy::UnassignedServiceCosts;

/// The turnovers of 23 of an object from the start as the former rule counted them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Turnovers {
    /// The debit, except the transfers within 23.
    pub costs: Amount,
    /// The credit against 903.
    pub written: Amount,
}

/// The rule for an object of costs.
pub fn object_decision(f: &ObjectFacts, moves: Turnovers) -> Decision<ObjectWhy> {
    let balance = f.balance.max_of(Amount::ZERO);
    let decide = |write_off: Amount, why| Decision {
        write_off: clamp(write_off, balance),
        why,
    };
    if let Some(Counted {
        write_off: Some(reason),
        ..
    }) = f.count
    {
        return decide(balance, ObjectWhy::CountWritesOff(reason));
    }
    if f.product {
        return decide(Amount::ZERO, ObjectWhy::Product);
    }

    let whole_price = match f.terms {
        ContractTerms::Priced(price) => price.is_positive() && f.revenue_to_date >= price,
        ContractTerms::WithoutPrice | ContractTerms::Several => false,
    };
    let kept = match f.count {
        Some(count) => count.amount,
        None => Amount::ZERO,
    };
    if !f.revenue_month.is_positive() {
        if whole_price {
            return decide(balance - kept, ObjectWhy::WholeShare);
        }
        let why = if f.revenue_to_date.is_positive() {
            ObjectWhy::AfterEarlierRevenue
        } else {
            ObjectWhy::NoRevenue
        };
        return decide(Amount::ZERO, why);
    }

    if f.count.is_some() {
        return decide(balance - kept, ObjectWhy::CountKeeps);
    }
    match f.terms {
        ContractTerms::Priced(_) if whole_price => {
            decide(moves.costs - moves.written, ObjectWhy::WholeShare)
        }
        ContractTerms::Priced(price) if price.is_positive() => {
            let share = match Exact::from(f.revenue_to_date).checked_div(Exact::from(price)) {
                Some(s) => s,
                None => Exact::ZERO,
            };
            decide(
                moves.costs.pro_rata(share, Rounding::Kopeck) - moves.written,
                ObjectWhy::Share(share),
            )
        }
        ContractTerms::Priced(_) | ContractTerms::WithoutPrice => {
            decide(balance, ObjectWhy::WithoutPrice)
        }
        ContractTerms::Several => decide(balance, ObjectWhy::SeveralContracts),
    }
}

/// The rule for the pool «без об'єкта»: a count that keeps an amount acts only on what the policy
/// writes off.
pub fn pool_decision(
    balance: Amount,
    month: MonthActivity,
    count: Option<Counted>,
    mode: UnassignedServiceCosts,
) -> Decision<PoolWhy> {
    let balance = balance.max_of(Amount::ZERO);
    let kept = match count {
        Some(Counted {
            write_off: None,
            amount,
        }) => amount,
        Some(_) | None => Amount::ZERO,
    };
    let whole = pool_in_force(
        balance,
        month,
        count.filter(|c| c.write_off.is_some()),
        mode,
    );
    Decision {
        write_off: clamp(whole.write_off - kept, balance),
        why: whole.why,
    }
}

#[cfg(test)]
mod tests {
    use super::super::services_cost::{RevenueBasis, Since};
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn facts() -> ObjectFacts {
        ObjectFacts {
            balance: a("420000"),
            revenue_month: a("300000"),
            revenue_to_date: a("300000"),
            written_to_date: Amount::ZERO,
            costs_fell: false,
            since: Since::default(),
            terms: ContractTerms::Priced(a("900000")),
            count: None,
            completed: false,
            revenue_by: RevenueBasis::Acts,
            product: false,
        }
    }

    /// A stage of 300 000 out of 900 000: a third of the costs of 420 000 from the start.
    #[test]
    fn a_stage_takes_its_share_from_the_start() {
        let moves = Turnovers {
            costs: a("420000"),
            written: Amount::ZERO,
        };
        assert_eq!(object_decision(&facts(), moves).write_off, a("140000"));
    }

    #[test]
    fn a_count_and_a_completed_object_wait_for_revenue() {
        let count = Some(Counted {
            amount: a("100000"),
            write_off: None,
        });
        let f = ObjectFacts {
            revenue_month: Amount::ZERO,
            count,
            completed: true,
            ..facts()
        };
        assert_eq!(
            object_decision(&f, Turnovers::default()).write_off,
            Amount::ZERO
        );
        let quiet = MonthActivity {
            service_revenue: false,
            product_output: false,
        };
        let mode = UnassignedServiceCosts::ExpenseWithRevenue;
        assert_eq!(
            pool_decision(a("420000"), quiet, count, mode).write_off,
            Amount::ZERO
        );
        let earning = MonthActivity {
            service_revenue: true,
            ..quiet
        };
        assert_eq!(
            pool_decision(a("420000"), earning, count, mode).write_off,
            a("320000")
        );
    }

    #[test]
    fn a_negative_balance_is_left_as_it_is() {
        let f = ObjectFacts {
            balance: a("-50"),
            ..facts()
        };
        assert_eq!(
            object_decision(&f, Turnovers::default()).write_off,
            Amount::ZERO
        );
    }
}
