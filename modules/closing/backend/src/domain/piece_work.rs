//! The labour costs of the piece workers by product (НП(С)БО 16 п. 11, 13, 14), for every employee and
//! place of the pay apart: a cost of the employee × the pay for the product ÷ all his pay. So the
//! pay of an order goes to its products whole, and the top-up to the minimum wage, the ЄСВ and the
//! provision for vacations follow the pay of the same employee (a provisional decision). The part of
//! the work without a product and of the pay by time stays in the pool of the division.

use std::collections::BTreeMap;

use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::ports::{LaborCost, PieceWork};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::labor_allocation::{share_by, split};

/// The costs of the piece workers to move, by side and product, the employees added up: no entry
/// shows the pay of one person.
pub type ByProduct = BTreeMap<(CarriedSide, Ref<Item>), Amount>;

/// The side of 23 without its item of expenses: what the pay of an employee is compared by.
fn place_of(side: &CarriedSide) -> CarriedSide {
    side.regulated().with_sub([None, side.sub[1].clone(), None])
}

/// The pay of an employee at a place.
#[derive(Default)]
struct PayAt {
    by_product: BTreeMap<Ref<Item>, Amount>,
    whole: Amount,
}

/// The costs of the orders by product.
pub fn by_product(work: &PieceWork) -> Result<ByProduct> {
    let mut pay: BTreeMap<_, PayAt> = BTreeMap::new();
    for p in &work.pay {
        let at = pay.entry((p.employee, place_of(&p.place))).or_default();
        at.whole += p.amount;
        if let Some(product) = p.product {
            *at.by_product.entry(product).or_default() += p.amount;
        }
    }
    let mut costs: BTreeMap<_, Vec<&LaborCost>> = BTreeMap::new();
    for c in work.costs.iter().filter(|c| c.side.sub[2].is_none()) {
        costs
            .entry((c.employee, place_of(&c.side)))
            .or_default()
            .push(c);
    }

    let mut out = ByProduct::new();
    for (key, costs) in costs {
        let Some(pay) = pay.get(&key) else {
            continue;
        };
        let (products, sums): (Vec<Ref<Item>>, Vec<Amount>) = pay
            .by_product
            .iter()
            .filter(|(_, sum)| sum.is_positive())
            .map(|(product, sum)| (*product, *sum))
            .unzip();
        if products.is_empty() {
            continue;
        }
        let named: Amount = sums.iter().copied().sum();
        // A recalculation of a past month may take off more than the rest of the pay.
        let rest = (pay.whole - named).max(Amount::ZERO);
        let weights: Vec<Exact> = sums
            .into_iter()
            .chain(std::iter::once(rest))
            .map(|a| Exact::new(a.decimal()))
            .collect();
        for (side, product, amount) in split(&costs, &products, &weights)? {
            *out.entry((side, product)).or_default() += amount;
        }
    }
    out.retain(|_, amount| !amount.is_zero());
    Ok(out)
}

/// Limits the costs moved off every side of 23 by `balances`, what stands there: the accountant may
/// have moved a part to the products already. Returns the part that was not there. A side with the
/// dimensions of the enterprise is limited by its regulated row, as if there were none.
pub fn within_balances(
    moved: ByProduct,
    balances: &BTreeMap<CarriedSide, Amount>,
) -> Result<(ByProduct, Amount)> {
    let mut rows: BTreeMap<CarriedSide, BTreeMap<Ref<Item>, ByProduct>> = BTreeMap::new();
    for ((side, product), amount) in moved {
        rows.entry(side.regulated())
            .or_default()
            .entry(product)
            .or_default()
            .insert((side, product), amount);
    }

    let mut out = ByProduct::new();
    let mut missing = Amount::ZERO;
    for (regulated, by_product) in rows {
        let sums: Vec<Amount> = by_product
            .values()
            .map(|cells| cells.values().copied().sum())
            .collect();
        let total: Amount = sums.iter().copied().sum();
        let there: Amount = balances
            .iter()
            .filter(|(side, _)| side.regulated() == regulated)
            .map(|(_, net)| *net)
            .sum();
        let there = there.max(Amount::ZERO);
        if total <= there {
            out.extend(by_product.into_values().flatten());
            continue;
        }
        missing += total - there;
        for (part, cells) in share_by(there, &weights_of(sums))?
            .into_iter()
            .zip(by_product.into_values())
        {
            let (keys, amounts): (Vec<_>, Vec<Amount>) = cells.into_iter().unzip();
            out.extend(keys.into_iter().zip(share_by(part, &weights_of(amounts))?));
        }
    }
    out.retain(|_, amount| !amount.is_zero());
    Ok((out, missing))
}

/// The weights of a split in proportion to `amounts`.
fn weights_of(amounts: Vec<Amount>) -> Vec<Exact> {
    amounts
        .into_iter()
        .map(|a| Exact::new(a.decimal()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::ports::PieceWorkPay;
    use rust_decimal_macros::dec;

    fn side(article: &str) -> CarriedSide {
        CarriedSide::plain([Some(article.into()), Some("shop".into()), None])
    }

    fn sums(moved: &ByProduct, product: Ref<Item>) -> Amount {
        moved
            .iter()
            .filter(|((_, p), _)| *p == product)
            .map(|(_, a)| *a)
            .sum()
    }

    /// The first seamstress: orders for shirts 7 000,00 and dresses 3 000,00, a top-up of 1 000,00,
    /// the ЄСВ 2 420,00; the second: shirts 12 000,00, the ЄСВ 2 640,00. By the orders of the same
    /// employee: shirts 7 700 + 1 694 + 12 000 + 2 640 = 24 034,00, dresses 3 300 + 726 =
    /// 4 026,00 (by the orders of the division it would be 24 233,64 and 3 826,36).
    #[test]
    fn a_top_up_goes_to_the_products_of_its_employee() {
        let (first, second) = (Ref::new(Id::new()), Ref::new(Id::new()));
        let (shirts, dresses) = (Ref::new(Id::new()), Ref::new(Id::new()));
        let place = place_of(&side("wages"));
        let pay = |employee, product, amount| PieceWorkPay {
            employee,
            place: place.clone(),
            product: Some(product),
            amount: Amount::from_int(amount),
        };
        let cost = |employee, article, amount| LaborCost {
            employee,
            side: side(article),
            amount: Amount::from_int(amount),
        };
        let moved = by_product(&PieceWork {
            pay: vec![
                pay(first, shirts, 7000),
                pay(first, dresses, 3000),
                pay(second, shirts, 12000),
            ],
            costs: vec![
                cost(first, "wages", 11000),
                cost(first, "esv", 2420),
                cost(second, "wages", 12000),
                cost(second, "esv", 2640),
            ],
        })
        .unwrap();

        assert_eq!(sums(&moved, shirts), Amount::from_int(24034));
        assert_eq!(sums(&moved, dresses), Amount::from_int(4026));
    }

    /// 100,00 for two products by 200,00 and 100,00 with 100,00 left on the side: 66,67 and 33,33.
    #[test]
    fn no_more_goes_than_stands_on_the_side() {
        let (a, b) = (Ref::new(Id::new()), Ref::new(Id::new()));
        let moved = ByProduct::from([
            ((side("wages"), a), Amount::from_int(200)),
            ((side("wages"), b), Amount::from_int(100)),
        ]);
        let balances = BTreeMap::from([(side("wages"), Amount::from_int(100))]);
        let (kept, missing) = within_balances(moved, &balances).unwrap();

        assert_eq!(sums(&kept, a), Amount::new(dec!(66.67)));
        assert_eq!(sums(&kept, b), Amount::new(dec!(33.33)));
        assert_eq!(missing, Amount::from_int(200));
    }
}
