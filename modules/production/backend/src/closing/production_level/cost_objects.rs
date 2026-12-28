//! The cost objects (contracts, orders, projects) of the costs on 23 while a level step works.
//!
//! The step counts its amounts by products. This ledger keeps whose costs they are, by the balance
//! rows of 23 as read, and gives every entry of the step its cost object: the overhead goes to the
//! object of the part of the base it was allocated by (НП(С)БО 16 п. 16: «на кожен об'єкт витрат з
//! використанням бази розподілу»), and the credits go to the rows that have the costs
//! ([`super::rows23`]). A product without cost objects sees no change.
//!
//! **Works for several objects.** The cost of a work handed over is the costs of its own object
//! (НП(С)БО 16 п. 7, 11; НП(С)БО 15 п. 11). When a product has costs of several objects, the report
//! names the object, and the costs of the others stay in progress ([`ObjectCosts::hold`]). A report
//! that names none stops the closing: the program cannot know which contract was handed over.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyItemRef;

use super::actual_cost::ByArticle;
use crate::domain::calc::{Sub, shares};
use crate::model::articles::{Attrs, CostArticle};
use crate::model::divisions::{DirectBase, DivisionSettings, OverheadBase};
use crate::queries::beyond_basic::{BeyondBasic, part_of_pool, pool_of_row};
use crate::queries::month_data::{Key23, MonthData};

/// Amounts by the cost object, `None` for the costs without one.
type ByObject = BTreeMap<Option<Id>, Amount>;

/// The costs on 23 by their cost objects.
pub(super) struct ObjectCosts {
    /// The balance rows of 23, with the entries of the step.
    rows: BTreeMap<Key23, BTreeMap<CarriedSide, Amount>>,
    /// The debits of 23 in the month by the object, with the entries of the step.
    debits: BTreeMap<Key23, ByObject>,
    /// The wages in `debits` beyond the basic wage.
    beyond_basic: BeyondBasic,
    /// The objects of a (division, product) whose costs stay on 23, `None` for the costs without
    /// one: no report handed them over, or they are the costs of a development.
    held: BTreeMap<(Sub, Sub), BTreeSet<Option<Id>>>,
    /// The entries of the step between the rows of 23 (Дт 23 Кт 23).
    transfers: Vec<GlEntry>,
}

/// The articles of the month's costs that make a base; `None` for a base that is not an amount on
/// 23 (a quantity, the planned cost, a manual base).
type Articles = Option<fn(CostArticle) -> bool>;

fn overhead_articles(base: OverheadBase) -> Articles {
    match base {
        OverheadBase::DirectWages => Some(|article| article == CostArticle::Wages),
        OverheadBase::DirectCosts => Some(CostArticle::in_direct_costs_base),
        OverheadBase::DirectMaterials => Some(CostArticle::is_material),
        OverheadBase::OutputQty | OverheadBase::PlannedCost | OverheadBase::Manual => None,
    }
}

fn direct_articles(base: DirectBase) -> Articles {
    match base {
        DirectBase::DirectMaterials => Some(CostArticle::is_material),
        DirectBase::OutputQty | DirectBase::PlannedCost | DirectBase::Manual => None,
    }
}

impl ObjectCosts {
    pub(super) fn new(data: &MonthData) -> ObjectCosts {
        ObjectCosts {
            rows: data.ledger.raw23.clone(),
            debits: data.ledger.debit23_objects.clone(),
            beyond_basic: data.beyond_basic.clone(),
            held: BTreeMap::new(),
            transfers: Vec::new(),
        }
    }

    /// The entries between the rows of 23: their credits name the rows themselves.
    pub(super) fn transfers(&self) -> &[GlEntry] {
        &self.transfers
    }

    /// Gives the costs without a cost object to the only object of their product. A product with
    /// costs of one object is that object itself (НП(С)БО 16 п. 4), so its other costs, booked
    /// without the object, are the object's too: nothing is allocated. The costs of a product with
    /// several objects stay without one, because their object is not known.
    pub(super) fn assign_to_only_object(&mut self, data: &MonthData, division: &Sub) -> Result<()> {
        for (product, objects) in self.objects_by_product(division) {
            let [object] = objects.iter().collect::<Vec<_>>()[..] else {
                continue;
            };
            let keys: Vec<Key23> = (self.rows.keys())
                .filter(|(owner, item, _)| owner == division && *item == product)
                .cloned()
                .collect();
            for key in keys {
                let rows = self.rows[&key].clone();
                let unnamed = (rows.iter()).filter(|(s, a)| s.carrier.is_none() && !a.is_zero());
                for (row, amount) in unnamed {
                    self.transfer(data, to_object(row, *object, *amount));
                }
                self.month_debits_to(key, *object);
            }
        }
        Ok(())
    }

    /// The objects with costs of every product of a division: left on 23 or debited in the month.
    fn objects_by_product(&self, division: &Sub) -> BTreeMap<Sub, BTreeSet<Id>> {
        let left = (self.rows.iter()).flat_map(|(key, rows)| {
            (rows.iter()).map(move |(side, amount)| (key, side.carrier, *amount))
        });
        let debited = (self.debits.iter()).flat_map(|(key, by_object)| {
            (by_object.iter()).map(move |(object, amount)| (key, *object, *amount))
        });
        let mut objects: BTreeMap<Sub, BTreeSet<Id>> = BTreeMap::new();
        for ((owner, product, _), object, amount) in left.chain(debited) {
            if let Some(object) = object
                && owner == division
                && product.is_some()
                && !amount.is_zero()
            {
                objects.entry(product.clone()).or_default().insert(object);
            }
        }
        objects
    }

    /// The month's debits of a key without an object make the base of the object they went to.
    fn month_debits_to(&mut self, key: Key23, object: Id) {
        self.beyond_basic.give_to(&key, object);
        let by_object = self.debits.entry(key).or_default();
        if let Some(unnamed) = by_object.remove(&None) {
            *by_object.entry(Some(object)).or_default() += unnamed;
        }
    }

    /// Takes an entry between the rows of 23 into the ledger. The debits of the month do not count
    /// it: it is no cost of the month.
    fn transfer(&mut self, data: &MonthData, entry: GlEntry) {
        let side = entry.debit_side();
        let key = data.key23(&side.sub);
        *self.rows.entry(key).or_default().entry(side).or_default() += entry.amount;
        self.credit(data, &entry);
        self.transfers.push(entry);
    }

    /// Takes the credits without a cost object to the objects whose costs they are. A planned cost
    /// of the output, and the closings that did not name the object, credit 23 without it while the
    /// costs stay on the objects: «Без об'єкта витрат» is then below zero, and every object keeps
    /// costs that have left. The credit is shared by the costs of the objects in the same article,
    /// not over them. The balance of the product does not change.
    pub(super) fn settle_credits(&mut self, data: &MonthData, division: &Sub) -> Result<()> {
        let keys: Vec<Key23> = (self.rows.keys())
            .filter(|(owner, product, _)| owner == division && product.is_some())
            .cloned()
            .collect();
        for key in keys {
            let rows = self.rows[&key].clone();
            let credits = (rows.iter()).filter(|(s, a)| s.carrier.is_none() && a.is_negative());
            for (credit, amount) in credits {
                self.share_credit(data, &key, credit, -*amount)?;
            }
        }
        Ok(())
    }

    fn share_credit(
        &mut self,
        data: &MonthData,
        key: &Key23,
        credit: &CarriedSide,
        amount: Amount,
    ) -> Result<()> {
        let costs: Vec<(CarriedSide, Amount)> = (self.rows[key].iter())
            .filter(|(side, amount)| side.carrier.is_some() && amount.is_positive())
            .map(|(side, amount)| (side.clone(), *amount))
            .collect();
        let total: Amount = costs.iter().map(|(_, amount)| *amount).sum();
        let taken = amount.min(total);
        if taken.is_zero() {
            return Ok(());
        }

        let weights: Vec<Exact> = costs.iter().map(|(_, amount)| amount.exact()).collect();
        let Some(parts) = shares(taken, &weights)? else {
            return Ok(());
        };
        for ((object, _), part) in costs.iter().zip(parts) {
            if part.is_zero() {
                continue;
            }
            // The object gives up the costs that the credit without it has already taken.
            let production = acc::PRODUCTION.account();
            let entry = GlEntry::between(production.clone(), production, part)
                .dr_carried(credit)
                .cr_carried(object)
                .internal_turnover()
                .content("Списане без об'єкта витрат віднесено на об'єкт витрат");
            self.transfer(data, entry);
        }
        Ok(())
    }

    /// The costs of a product of a division by its cost objects, the costs without one aside.
    pub(super) fn of_product(&self, division: &Sub, product: &str) -> BTreeMap<Id, ByArticle> {
        let mut objects: BTreeMap<Id, ByArticle> = BTreeMap::new();
        for ((owner, item, article), rows) in &self.rows {
            if owner != division || item.as_deref() != Some(product) {
                continue;
            }
            for (side, amount) in rows {
                if let Some(object) = side.carrier {
                    let costs = objects.entry(object).or_default();
                    *costs.entry(article.clone()).or_default() += *amount;
                }
            }
        }
        objects.retain(|_, costs| costs.values().any(|amount| !amount.is_zero()));
        objects
    }

    /// The costs of a product of a division that name no cost object.
    pub(super) fn without_object(&self, division: &Sub, product: &str) -> ByArticle {
        let mut costs = ByArticle::new();
        for ((owner, item, article), rows) in &self.rows {
            if owner == division && item.as_deref() == Some(product) {
                let unnamed = rows.iter().filter(|(side, _)| side.carrier.is_none());
                let amount: Amount = unnamed.map(|(_, amount)| *amount).sum();
                *costs.entry(article.clone()).or_default() += amount;
            }
        }
        costs.retain(|_, amount| !amount.is_zero());
        costs
    }

    /// Keeps the costs of the objects of a product on 23: the credits of the step pass their rows.
    pub(super) fn hold(&mut self, division: &Sub, product: &str, objects: BTreeSet<Option<Id>>) {
        let key = (division.clone(), Some(product.to_string()));
        self.held.insert(key, objects);
    }

    /// Keeps the costs of the developments of a division on 23 for the capitalization (НП(С)БО 8
    /// п. 7) and returns them by article.
    pub(super) fn hold_development(&mut self, data: &MonthData, division: &Sub) -> ByArticle {
        let mut kept = ByArticle::new();
        let mut objects: BTreeSet<Option<Id>> = BTreeSet::new();
        for ((owner, _, article), rows) in &self.rows {
            let of_development = rows.iter().filter(|(side, _)| data.is_development(side));
            for (side, amount) in of_development.filter(|_| owner == division) {
                *kept.entry(article.clone()).or_default() += *amount;
                objects.insert(side.carrier);
            }
        }
        self.held.insert((division.clone(), None), objects);
        kept
    }

    /// Whether the credits of the step pass a balance row of a key.
    pub(super) fn is_held(&self, key: &Key23, row: &CarriedSide) -> bool {
        let product = (key.0.clone(), key.1.clone());
        let held = self.held.get(&product);
        held.is_some_and(|held| held.contains(&row.carrier))
    }

    /// Gives the debits of 23 in `entries` (the allocations of the step) the objects of the base
    /// they were counted by, and takes the entries into the ledger.
    pub(super) fn place(
        &mut self,
        data: &MonthData,
        attrs: &mut Attrs<'_, '_>,
        entries: Vec<GlEntry>,
    ) -> Result<Vec<GlEntry>> {
        let mut placed = Vec::with_capacity(entries.len());
        for entry in entries {
            let to_product = acc::PRODUCTION.covers(&entry.dr)
                && entry.dr_carrier.is_none()
                && data.key23(&entry.dr_sub).1.is_some();
            if !to_product {
                placed.push(entry);
                continue;
            }

            // The direct costs of an object without a product stay the costs of that object.
            if let Some(object) = entry.credit_side().carrier {
                let part = entry.dr_cost_object(AnyItemRef(object));
                self.debit(data, &part);
                placed.push(part);
                continue;
            }

            let (division, product, _) = data.key23(&entry.dr_sub);
            let settings = data.settings(&division)?;
            let weights = self.weights(&(division, product), &entry, &settings, attrs)?;
            let parts = split(entry, weights)?;
            for part in parts {
                self.debit(data, &part);
                placed.push(part);
            }
        }
        Ok(placed)
    }

    /// Takes a credit of 23 that names its row out of the costs.
    pub(super) fn credit(&mut self, data: &MonthData, entry: &GlEntry) {
        let side = entry.credit_side();
        let key = data.key23(&side.sub);
        *self.rows.entry(key).or_default().entry(side).or_default() -= entry.amount;
    }

    fn debit(&mut self, data: &MonthData, entry: &GlEntry) {
        let side = entry.debit_side();
        let key = data.key23(&side.sub);
        self.debit_beyond_basic(data, entry, (&key, side.carrier));
        let by_object = self.debits.entry(key.clone()).or_default();
        *by_object.entry(side.carrier).or_default() += entry.amount;
        *self.rows.entry(key).or_default().entry(side).or_default() += entry.amount;
    }

    /// The part of the wages beyond the basic wage that came to a product with an allocated entry.
    fn debit_beyond_basic(
        &mut self,
        data: &MonthData,
        entry: &GlEntry,
        (key, object): (&Key23, Option<Id>),
    ) {
        if !acc::PRODUCTION.covers(&entry.cr) {
            return;
        }
        let row = entry.credit_side();
        let from = data.key23(&row.sub);
        let beyond = self.beyond_basic.of_object(&from, row.carrier);
        if from.1.is_some() || beyond.is_zero() {
            return;
        }

        let part = part_of_pool(beyond, entry.amount, pool_of_row(data, &row));
        self.beyond_basic.add(key.clone(), object, part);
    }

    /// What the objects of a product weigh in the base of an entry. A base that is not an amount on
    /// 23 gives the weight of all the costs of the object.
    fn weights(
        &self,
        (division, product): &(Sub, Sub),
        entry: &GlEntry,
        settings: &DivisionSettings,
        attrs: &mut Attrs<'_, '_>,
    ) -> Result<ByObject> {
        let overhead = acc::OVERHEADS.covers(&entry.cr);
        let articles = if overhead {
            overhead_articles(settings.overhead_base)
        } else {
            direct_articles(settings.direct_base)
        };
        let basic_wage = overhead && settings.overhead_base == OverheadBase::DirectWages;
        let mut base = ByObject::new();
        let mut costs = ByObject::new();
        for (key, by_object) in &self.debits {
            let (owner, item, article) = key;
            if owner != division || item != product {
                continue;
            }
            let in_base = match articles {
                Some(is_base) => is_base(attrs.of(article.as_deref())?.cost_article),
                None => false,
            };
            for (object, amount) in by_object {
                *costs.entry(*object).or_default() += *amount;
                if in_base {
                    let beyond = if basic_wage {
                        self.beyond_basic.of_object(key, *object)
                    } else {
                        Amount::ZERO
                    };
                    *base.entry(*object).or_default() += *amount - beyond;
                }
            }
        }

        let has_weight = base.values().any(|amount| amount.is_positive());
        Ok(if has_weight { base } else { costs })
    }
}

/// The entry that moves the amount of a row of 23 without an object to `object`; what was written off
/// without the object comes off the object's costs.
fn to_object(row: &CarriedSide, object: Id, amount: Amount) -> GlEntry {
    let production = acc::PRODUCTION.account();
    let entry = if amount.is_positive() {
        GlEntry::between(production.clone(), production, amount)
            .dr_carried(&row.regulated())
            .cr_carried(row)
            .dr_cost_object(AnyItemRef(object))
    } else {
        GlEntry::between(production.clone(), production, -amount)
            .dr_carried(row)
            .cr_carried(&row.regulated())
            .cr_cost_object(AnyItemRef(object))
    };
    entry
        .internal_turnover()
        .content("Витрати без об'єкта витрат віднесено на єдиний об'єкт продукту")
}

/// Splits an entry between the cost objects by their weights. Without objects it is left as it is.
fn split(entry: GlEntry, weights: ByObject) -> Result<Vec<GlEntry>> {
    if weights.keys().all(Option::is_none) {
        return Ok(vec![entry]);
    }
    let bases: Vec<Exact> = (weights.values())
        .map(|amount| amount.exact().max_of(Exact::ZERO))
        .collect();
    let Some(parts) = shares(entry.amount, &bases)? else {
        return Ok(vec![entry]);
    };

    let mut out = Vec::new();
    for (object, part) in weights.into_keys().zip(parts) {
        if part.is_zero() {
            continue;
        }
        let mut entry = entry.clone();
        entry.amount = part;
        out.push(match object {
            Some(object) => entry.dr_cost_object(AnyItemRef(object)),
            None => entry,
        });
    }
    Ok(out)
}
