//! What part of the costs on 23 goes to the cost of the services provided (903) in a month: the
//! rules of the step `closing.services_cost` without `ctx`.
//!
//! The quantities of an object count from its **reference point**: the start, or the month of its
//! last inventory count before the month being closed ([`Since`]). The costs are the balance plus
//! what is already on 903, so they do not depend on the form of the entries.
//!
//! There is one order for the cases:
//! 1. what a posted inventory count of the month keeps on 23 for an object (or for the pool «без
//!    об'єкта») stays there, even if it is 0,00, and the rest goes to 903, with revenue or without
//!    (Положення № 879 розд. IV п. 3); a count may instead write off the whole work in progress of
//!    an object ([`WipWriteOff`]: the contract completed (НП(С)БО 16 п. 7) or the recovery not
//!    probable (НП(С)БО 15 п. 14));
//! 2. an object of costs (a service or a project) whose whole price is recognized, or which is
//!    completed with some revenue recognized: the whole balance, also for the costs that come later;
//!    So does an object whose revenue is accrued as it is earned, without waiting for an act (НП(С)БО 15
//!    п. 10–14): its costs are the cost of the same month;
//! 3. in a month with revenue, the share of the costs equals the share of the revenue in the price,
//!    less what is already on 903, cumulatively; for a contract without a price (or several
//!    contracts behind one object), it is the whole remainder, with a warning. A return or a
//!    reduction of the costs gives a storno, not more than what was written off;
//! 4. in a month without revenue, its costs stay on 23 (НП(С)БО 9 п. 6);
//! 5. a negative balance is brought to zero by a storno of 903;
//! 6. the pool «без об'єкта»: by the policy option `closing.unassignedServiceCosts`.

use module_sdk_ledger::kernel::{Amount, Exact, Rounding};
use module_sdk_ledger::ports::WipWriteOff;

use crate::model::policy::UnassignedServiceCosts;

/// What an object's revenue tells about its contract.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ContractTerms {
    /// One contract with its price without VAT.
    Priced(Amount),
    /// One contract without a price, or no contract on the revenue.
    WithoutPrice,
    /// The revenue of one object comes from several contracts (the fallback key «Номенклатура»
    /// cannot tell their costs apart).
    Several,
}

/// A posted work-in-progress count of an object or of the pool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Counted {
    /// What stays on 23.
    pub amount: Amount,
    pub write_off: Option<WipWriteOff>,
}

/// The amounts of an object up to its reference point: zeros without an earlier count.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Since {
    /// The revenue recognized up to the point: the price left is less by it.
    pub revenue: Amount,
    /// What was on 903 at the point.
    pub written: Amount,
}

/// What the revenue of an object is recognized by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevenueBasis {
    Acts,
    /// Accrued as it is earned (`closing.accrued_revenue`), without waiting for an act.
    Earned,
}

/// What the ledger shows for an object of costs in the month being closed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjectFacts {
    /// The object's balance on 23 at the end of the month.
    pub balance: Amount,
    /// The object's revenue in the month (70x, without VAT).
    pub revenue_month: Amount,
    /// The object's revenue from the start, including the month.
    pub revenue_to_date: Amount,
    /// What went from 23 to 903 for the object from the start, before this step.
    pub written_to_date: Amount,
    /// The costs of the object fell in the month (a return of materials, a corrected cost).
    pub costs_fell: bool,
    pub since: Since,
    pub terms: ContractTerms,
    pub count: Option<Counted>,
    /// The card says «Завершено» not later than the end of the month.
    pub completed: bool,
    pub revenue_by: RevenueBasis,
    /// The object is a product: an output from 23 to 25, 26 or an item of the kind «Готова
    /// продукція»: its work in progress is not the cost of a service.
    pub product: bool,
}

/// Why the step writes off (or keeps) what it does for an object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ObjectWhy {
    /// A count writes off the whole work in progress.
    CountWritesOff(WipWriteOff),
    /// A count fixes what stays; the rest goes to 903.
    CountKeeps,
    /// The whole price is recognized: share 1.
    WholeShare,
    /// The object is completed and some of its revenue is recognized: share 1.
    Completed,
    /// The revenue is accrued as it is earned: the costs go with it.
    Earned,
    /// The balance is negative: brought to zero.
    Negative,
    /// The recognized revenue's share of the price (below 1).
    Share(Exact),
    /// Revenue in the month, the contract has no price: the whole remainder.
    WithoutPrice,
    /// Revenue in the month from several contracts: the whole remainder.
    SeveralContracts,
    /// The object has no revenue in the month or before: the work in progress.
    NoRevenue,
    /// No revenue in the month, but some earlier: costs after the revenue.
    AfterEarlierRevenue,
    /// The object is a product: kept, the step warns (temporary).
    Product,
}

/// The amount the step writes off for an object (0 means it keeps the costs, a negative one is a
/// storno of 903) and why.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decision<W> {
    pub write_off: Amount,
    pub why: W,
}

pub(super) fn clamp(amount: Amount, balance: Amount) -> Amount {
    amount.max_of(Amount::ZERO).min_of(balance)
}

/// The rule for an object of costs.
pub fn object_decision(f: &ObjectFacts) -> Decision<ObjectWhy> {
    let balance = f.balance.max_of(Amount::ZERO);
    let decide = |write_off: Amount, why| Decision {
        write_off: clamp(write_off, balance),
        why,
    };
    if f.product {
        return match f.count {
            Some(Counted {
                write_off: Some(reason),
                ..
            }) => decide(balance, ObjectWhy::CountWritesOff(reason)),
            _ => decide(Amount::ZERO, ObjectWhy::Product),
        };
    }
    if f.balance.is_negative() {
        return Decision {
            write_off: f.balance,
            why: ObjectWhy::Negative,
        };
    }
    match f.count {
        Some(Counted {
            write_off: Some(reason),
            ..
        }) => return decide(balance, ObjectWhy::CountWritesOff(reason)),
        Some(Counted { amount, .. }) => return decide(balance - amount, ObjectWhy::CountKeeps),
        None => {}
    }

    let whole_price = match f.terms {
        ContractTerms::Priced(price) => price.is_positive() && f.revenue_to_date >= price,
        ContractTerms::WithoutPrice | ContractTerms::Several => false,
    };
    if whole_price {
        // НП(С)БО 16 п. 7: the costs after the whole price is recognized belong to it
        return decide(balance, ObjectWhy::WholeShare);
    }
    if f.completed && f.revenue_to_date.is_positive() {
        return decide(balance, ObjectWhy::Completed);
    }
    if f.revenue_by == RevenueBasis::Earned && f.revenue_to_date.is_positive() {
        return decide(balance, ObjectWhy::Earned);
    }

    let fell = f.costs_fell || f.revenue_month.is_negative();
    if f.revenue_month.is_positive() || fell {
        let by_terms = match f.terms {
            ContractTerms::Priced(price) if price.is_positive() => Some(by_share(f, price, fell)),
            _ if !f.revenue_month.is_positive() => None,
            ContractTerms::Priced(_) | ContractTerms::WithoutPrice => {
                Some(decide(balance, ObjectWhy::WithoutPrice))
            }
            ContractTerms::Several => Some(decide(balance, ObjectWhy::SeveralContracts)),
        };
        if let Some(d) = by_terms
            && (f.revenue_month.is_positive() || d.write_off.is_negative())
        {
            return d;
        }
    }
    let why = if f.revenue_to_date.is_positive() {
        ObjectWhy::AfterEarlierRevenue
    } else {
        ObjectWhy::NoRevenue
    };
    decide(Amount::ZERO, why)
}

/// The share of the revenue in the price, from the reference point (rule 3). A negative difference
/// is a storno only when the revenue or the costs of the month `fell`: a new price is a change of an
/// estimate and does not touch the cost of the past (НП(С)БО 6 п. 6–8).
fn by_share(f: &ObjectFacts, price: Amount, fell: bool) -> Decision<ObjectWhy> {
    let revenue = (f.revenue_to_date - f.since.revenue).max_of(Amount::ZERO);
    let written = f.written_to_date - f.since.written;
    let costs = f.balance + written;
    let share = match Exact::from(revenue).checked_div(Exact::from(price - f.since.revenue)) {
        Some(s) => s,
        None => Exact::ZERO,
    };
    let difference = costs.pro_rata(share, Rounding::Kopeck) - written;
    let least = if fell {
        (Amount::ZERO - written).min_of(Amount::ZERO)
    } else {
        Amount::ZERO
    };
    Decision {
        write_off: difference.max_of(least).min_of(f.balance),
        why: ObjectWhy::Share(share),
    }
}

/// Why the step writes off (or keeps) what it does for the pool «без об'єкта».
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolWhy {
    CountWritesOff(WipWriteOff),
    /// A count fixes what stays; the rest goes to 903.
    CountKeeps,
    /// The balance is negative: brought to zero.
    Negative,
    /// EXPENSE_WITH_REVENUE in a month with revenue from services: the whole pool.
    WithRevenue,
    /// EXPENSE_WITH_REVENUE in a month without revenue from services: kept.
    NoRevenue,
    /// KEEP_AS_WIP: kept.
    KeptByPolicy,
    /// EXPENSE_WITH_REVENUE, but the organization outputs products from 23 (Кт 23 Дт 25, 26): what
    /// is on 23 without an object may be the work in progress of the products, so it is kept, with
    /// a warning (the default never writes off the work in progress of products; the mixed case is
    /// an open reading).
    ProductOutput,
}

/// What the organization did in the month, for the pool «без об'єкта»: earned a revenue of the
/// services, output products from 23.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonthActivity {
    pub service_revenue: bool,
    pub product_output: bool,
}

/// The rule for the pool «без об'єкта».
pub fn pool_decision(
    balance: Amount,
    month: MonthActivity,
    count: Option<Counted>,
    mode: UnassignedServiceCosts,
) -> Decision<PoolWhy> {
    if balance.is_negative() && !month.product_output {
        return Decision {
            write_off: balance,
            why: PoolWhy::Negative,
        };
    }
    let balance = balance.max_of(Amount::ZERO);
    let decide = |write_off: Amount, why| Decision {
        write_off: clamp(write_off, balance),
        why,
    };
    match count {
        Some(Counted {
            write_off: Some(reason),
            ..
        }) => return decide(balance, PoolWhy::CountWritesOff(reason)),
        // The pool of a manufacturer may hold the work in progress of its products.
        Some(Counted { amount, .. }) if !month.product_output => {
            // What the count does not keep goes to 903; with the revenue, for the reason the policy
            // names, so the closing tells the accountant about the costs without an object.
            let why = match mode {
                UnassignedServiceCosts::ExpenseWithRevenue if month.service_revenue => {
                    PoolWhy::WithRevenue
                }
                UnassignedServiceCosts::ExpenseWithRevenue | UnassignedServiceCosts::KeepAsWip => {
                    PoolWhy::CountKeeps
                }
            };
            return decide(balance - amount, why);
        }
        Some(_) | None => {}
    }
    match mode {
        UnassignedServiceCosts::KeepAsWip => decide(Amount::ZERO, PoolWhy::KeptByPolicy),
        UnassignedServiceCosts::ExpenseWithRevenue if !month.service_revenue => {
            decide(Amount::ZERO, PoolWhy::NoRevenue)
        }
        UnassignedServiceCosts::ExpenseWithRevenue if month.product_output => {
            decide(Amount::ZERO, PoolWhy::ProductOutput)
        }
        UnassignedServiceCosts::ExpenseWithRevenue => decide(balance, PoolWhy::WithRevenue),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn facts(balance: &str, month: &str, to_date: &str, written: &str) -> ObjectFacts {
        ObjectFacts {
            balance: a(balance),
            revenue_month: a(month),
            revenue_to_date: a(to_date),
            written_to_date: a(written),
            costs_fell: false,
            since: Since::default(),
            terms: ContractTerms::Priced(a("900000")),
            count: None,
            completed: false,
            revenue_by: RevenueBasis::Acts,
            product: false,
        }
    }

    #[test]
    fn the_stages_are_written_off_cumulatively() {
        // 420 000 × 300 000 / 900 000 = 140 000
        let jan = object_decision(&facts("420000", "300000", "300000", "0"));
        assert_eq!(jan.write_off, a("140000"));
        assert!(matches!(jan.why, ObjectWhy::Share(_)));
        // 540 000 × 600 000 / 900 000 − 140 000 = 220 000
        let feb = object_decision(&facts("400000", "300000", "600000", "140000"));
        assert_eq!(feb.write_off, a("220000"));
        // 630 000 × 1 − 360 000 = 270 000: the remainder
        let mar = object_decision(&facts("270000", "300000", "900000", "360000"));
        assert_eq!(mar.write_off, a("270000"));
        assert_eq!(mar.why, ObjectWhy::WholeShare);
    }

    /// 150 000 of costs against the earned 225 000 of 600 000: the whole of them, not 56 250.
    #[test]
    fn the_costs_of_an_earned_revenue_go_with_it() {
        let mut f = facts("150000", "225000", "225000", "0");
        f.terms = ContractTerms::Priced(a("600000"));
        f.revenue_by = RevenueBasis::Earned;
        assert_eq!(object_decision(&f).write_off, a("150000"));
        assert_eq!(object_decision(&f).why, ObjectWhy::Earned);
    }

    #[test]
    fn a_count_has_the_priority_also_at_zero() {
        let mut f = facts("420000", "300000", "300000", "0");
        f.count = Some(Counted {
            amount: Amount::ZERO,
            write_off: None,
        });
        assert_eq!(object_decision(&f).write_off, a("420000"));
        f.count = Some(Counted {
            amount: a("40000"),
            write_off: None,
        });
        assert_eq!(object_decision(&f).write_off, a("380000"));
    }

    /// The results of a count belong to the month in which it is finished (Положення № 879 розд. IV
    /// п. 3), with revenue or without: 280 000 − 200 000 = 80 000.
    #[test]
    fn a_count_acts_in_a_month_without_revenue() {
        let mut f = facts("280000", "0", "300000", "140000");
        f.count = Some(Counted {
            amount: a("200000"),
            write_off: None,
        });
        assert_eq!(object_decision(&f).write_off, a("80000"));
    }

    /// The count kept 200 000 with 220 000 on 903 and 300 000 of the price recognized; 40 000 of
    /// costs and an act of 300 000 later: 240 000 × 300 000 / 600 000 = 120 000, and the last act
    /// takes the rest. From the start it would be 460 000 × 2/3 − 220 000 = 86 666,67.
    #[test]
    fn after_a_count_the_share_goes_from_it() {
        let mut f = facts("240000", "300000", "600000", "220000");
        f.since = Since {
            revenue: a("300000"),
            written: a("220000"),
        };
        assert_eq!(object_decision(&f).write_off, a("120000"));
        let mut last = facts("120000", "300000", "900000", "340000");
        last.since = f.since;
        assert_eq!(object_decision(&last).write_off, a("120000"));
    }

    /// A return of 100 000 of 300 000: 420 000 × 200 000 / 900 000 − 140 000 = −46 666,67.
    #[test]
    fn a_return_gives_a_storno_and_a_new_price_does_not() {
        let mut f = facts("280000", "-100000", "200000", "140000");
        assert_eq!(object_decision(&f).write_off, a("-46666.67"));
        f = facts("280000", "0", "300000", "140000");
        f.terms = ContractTerms::Priced(a("1200000"));
        assert_eq!(object_decision(&f).write_off, Amount::ZERO);
    }

    #[test]
    fn a_completed_object_keeps_nothing_once_it_has_revenue() {
        let mut f = facts("280000", "0", "300000", "140000");
        f.completed = true;
        assert_eq!(object_decision(&f).write_off, a("280000"));
        f = facts("280000", "0", "0", "0");
        f.completed = true;
        assert_eq!(object_decision(&f).write_off, Amount::ZERO);
    }

    #[test]
    fn a_negative_balance_is_brought_to_zero() {
        let d = object_decision(&facts("-10000", "0", "300000", "140000"));
        assert_eq!((d.write_off, d.why), (a("-10000"), ObjectWhy::Negative));
    }

    #[test]
    fn without_revenue_the_costs_stay() {
        let f = facts("150000", "0", "0", "0");
        assert_eq!(
            object_decision(&f),
            Decision {
                write_off: Amount::ZERO,
                why: ObjectWhy::NoRevenue
            }
        );
        let mut later = facts("20000", "0", "150000", "100000");
        later.terms = ContractTerms::WithoutPrice;
        assert_eq!(object_decision(&later).why, ObjectWhy::AfterEarlierRevenue);
        assert_eq!(object_decision(&later).write_off, Amount::ZERO);
    }

    #[test]
    fn after_the_whole_price_later_costs_go_to_903() {
        let mut f = facts("10000", "0", "80000", "50000");
        f.terms = ContractTerms::Priced(a("80000"));
        assert_eq!(object_decision(&f).write_off, a("10000"));
    }

    #[test]
    fn a_product_is_never_written_off_by_the_revenue() {
        let mut f = facts("40000", "50000", "50000", "0");
        f.terms = ContractTerms::WithoutPrice;
        f.product = true;
        assert_eq!(
            object_decision(&f),
            Decision {
                write_off: Amount::ZERO,
                why: ObjectWhy::Product
            }
        );
    }

    #[test]
    fn a_count_writes_off_whatever_the_revenue() {
        let mut f = facts("80000", "0", "0", "0");
        f.count = Some(Counted {
            amount: Amount::ZERO,
            write_off: Some(WipWriteOff::Unrecoverable),
        });
        assert_eq!(object_decision(&f).write_off, a("80000"));
    }

    #[test]
    fn a_contract_without_a_price_writes_off_the_remainder() {
        let mut f = facts("420000", "300000", "300000", "0");
        f.terms = ContractTerms::WithoutPrice;
        assert_eq!(object_decision(&f).write_off, a("420000"));
        f.terms = ContractTerms::Several;
        assert_eq!(object_decision(&f).why, ObjectWhy::SeveralContracts);
    }

    #[test]
    fn the_pool_by_the_option() {
        let mode = UnassignedServiceCosts::ExpenseWithRevenue;
        let count = Some(Counted {
            amount: a("150000"),
            write_off: None,
        });
        assert_eq!(
            pool_decision(
                a("500000"),
                MonthActivity {
                    service_revenue: true,
                    product_output: false
                },
                count,
                mode
            )
            .write_off,
            a("350000")
        );
        assert_eq!(
            pool_decision(
                a("207282.46"),
                MonthActivity {
                    service_revenue: true,
                    product_output: false
                },
                None,
                mode
            )
            .write_off,
            a("207282.46")
        );
        assert_eq!(
            pool_decision(
                a("10000"),
                MonthActivity {
                    service_revenue: false,
                    product_output: false
                },
                None,
                mode
            )
            .why,
            PoolWhy::NoRevenue
        );
        let keep = pool_decision(
            a("24400"),
            MonthActivity {
                service_revenue: true,
                product_output: false,
            },
            None,
            UnassignedServiceCosts::KeepAsWip,
        );
        assert_eq!(keep.write_off, Amount::ZERO);
        assert_eq!(keep.why, PoolWhy::KeptByPolicy);
        // A manufacturer: the work in progress of the products is never written off by default.
        let plant = pool_decision(
            a("8200"),
            MonthActivity {
                service_revenue: true,
                product_output: true,
            },
            None,
            mode,
        );
        assert_eq!(plant.write_off, Amount::ZERO);
        assert_eq!(plant.why, PoolWhy::ProductOutput);
    }
}
