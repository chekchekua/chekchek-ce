//! The wages on 23 that the base «Основна заробітна плата» does not take: the bonuses, the vacation pay
//! and the other accruals beyond the basic wage (НП(С)БО 16 «Витрати» п. 16; Інструкція зі статистики
//! заробітної плати № 5 п. 2.1, 2.2). The kinds of the accruals are asked through
//! [`WageStructure`].

use std::collections::BTreeMap;

use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::ports::{LaborHours, WageStructure};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::typed::Ref;

use super::month_data::{Key23, MonthData, MovedLabour};
use crate::model::articles::{Attrs, CostArticle};
use crate::model::changed_rules::BASIC_WAGE_BASE;
use crate::model::divisions::{CapacityMeasure, DivisionSettings, OverheadBase};

/// The wages beyond the basic wage in the debits of 23, by the position on 23 and the cost object.
#[derive(Debug, Clone, Default)]
pub struct BeyondBasic(BTreeMap<Key23, BTreeMap<Option<Id>, Amount>>);

impl BeyondBasic {
    /// Reads the month if a division of it counts the basic wage. A month closed by the former rule
    /// has none: its base is all the wages.
    pub(super) fn load(ctx: &ReadCtx<'_>, data: &MonthData) -> Result<BeyondBasic> {
        let mut out = BeyondBasic::default();
        let counts = data.all_settings().any(|(_, s)| counts_basic_wage(s));
        if !counts || !acts_on(ctx, &data.org, &BASIC_WAGE_BASE, data.period.last_day())? {
            return Ok(out);
        }
        let Some(wages) = ctx.app().port::<dyn WageStructure>() else {
            return Ok(out);
        };
        let wages = wages.beyond_basic(ctx, Ref::new(data.org), data.period)?;
        // The wages of a development stay out of the costs the levels divide.
        for (side, amount) in wages.into_iter().filter(|(s, _)| !data.is_development(s)) {
            out.add(data.key23(&side.sub), side.carrier, amount);
        }
        out.follow_orders(ctx, data)?;
        Ok(out)
    }

    /// The labour costs go to a product with the pay by the piece-work orders for it, and only that
    /// pay is the basic wage (Інструкція № 5 п. 2.1). The top-up to the minimum wage and the provision
    /// for vacations, which go with it, are beyond it: they leave the position without a product too.
    fn follow_orders(&mut self, ctx: &ReadCtx<'_>, data: &MonthData) -> Result<()> {
        if data.ledger.labour23.is_empty() {
            return Ok(());
        }
        let Some(port) = ctx.app().port::<dyn LaborHours>() else {
            return Ok(());
        };
        let mut orders: BTreeMap<Place, Amount> = BTreeMap::new();
        for pay in port.piece_work(ctx, Ref::new(data.org), data.period)?.pay {
            if let Some(product) = pay.product {
                let place =
                    pay.place
                        .with_sub([None, pay.place.sub[1].clone(), Some(product.to_string())]);
                *orders.entry(place_of(data, &place)).or_default() += pay.amount;
            }
        }
        let mut attrs = Attrs::new(ctx);
        let mut moved: BTreeMap<Place, Vec<&MovedLabour>> = BTreeMap::new();
        for labour in &data.ledger.labour23 {
            if attrs.of(labour.to.sub[0].as_deref())?.cost_article == CostArticle::Wages {
                let place = place_of(data, &labour.to);
                moved.entry(place).or_default().push(labour);
            }
        }

        for (place, rows) in moved {
            let Some(pay) = orders.get(&place) else {
                continue;
            };
            let all: Amount = rows.iter().map(|row| row.amount).sum();
            // Less than the pay of the orders came where the accountant had moved a part by hand.
            let beyond = all - *pay;
            if !beyond.is_positive() {
                continue;
            }
            let weights: Vec<_> = rows.iter().map(|row| row.amount.decimal()).collect();
            for (row, part) in rows.iter().zip(Amount::allocate(beyond, &weights)?) {
                self.add(data.key23(&row.to.sub), row.to.carrier, part);
                self.add(data.key23(&row.from.sub), row.from.carrier, -part);
            }
        }
        Ok(())
    }

    pub fn add(&mut self, key: Key23, object: Option<Id>, amount: Amount) {
        let by_object = self.0.entry(key).or_default();
        *by_object.entry(object).or_default() += amount;
    }

    /// The amounts of the positions, the cost objects added up.
    pub fn by_key(&self) -> impl Iterator<Item = (&Key23, Amount)> {
        (self.0.iter()).map(|(key, by_object)| (key, by_object.values().copied().sum()))
    }

    /// The amount of a cost object in a position.
    pub fn of_object(&self, key: &Key23, object: Option<Id>) -> Amount {
        let by_object = self.0.get(key).into_iter().flatten();
        (by_object.filter(|(of, _)| **of == object))
            .map(|(_, amount)| *amount)
            .sum()
    }

    /// Gives the amounts of a position without a cost object to `object`.
    pub fn give_to(&mut self, key: &Key23, object: Id) {
        if let Some(by_object) = self.0.get_mut(key)
            && let Some(unnamed) = by_object.remove(&None)
        {
            *by_object.entry(Some(object)).or_default() += unnamed;
        }
    }
}

/// Where the pay of an order stands: the division, the product and the cost object.
type Place = (Option<String>, Option<String>, Option<Id>);

fn place_of(data: &MonthData, side: &CarriedSide) -> Place {
    let (division, product, _) = data.key23(&side.sub);
    (division, product, side.carrier)
}

/// Whether the base of the overhead or the capacity of a division is the basic wage.
fn counts_basic_wage(settings: &DivisionSettings) -> bool {
    settings.overhead_base == OverheadBase::DirectWages
        || settings.capacity_measure == CapacityMeasure::DirectWages
}

/// The part of the wages beyond the basic one (`beyond`) that goes to a product with `share` of the
/// direct costs without a product, `pool` in all.
pub fn part_of_pool(beyond: Amount, share: Amount, pool: Amount) -> Amount {
    let Some(part) = (beyond.exact() * share.exact()).checked_div(pool.exact()) else {
        // An empty pool gives nothing away.
        return Amount::ZERO;
    };
    part.round(Rounding::Kopeck)
}

/// The amount of a balance row of 23 before the step.
pub fn pool_of_row(data: &MonthData, side: &CarriedSide) -> Amount {
    let rows = data.ledger.raw23.get(&data.key23(&side.sub));
    (rows.into_iter().flatten())
        .filter(|(of, _)| *of == side)
        .map(|(_, amount)| *amount)
        .sum()
}
