//! What an own product was made of in the month of its output: the materials issued into it and the
//! costs debited to it on 23, with the part of each bought with VAT, by the rate of the purchase.
//!
//! It serves the liabilities of п. 198.5 ПКУ on a product supplied untaxed: «за
//! товарами/послугами - виходячи з вартості їх придбання» (п. 189.1). The units of a product in the
//! stock carry their planned cost, so a use takes the planned amount of an article in the share that
//! the purchases with VAT had in what was really spent on that article in the month: 250 of 500
//! units with 6 000,00 of 10 000,00 bought at 14 % give 3 000,00. All the material articles are one
//! group, because the requisition may name another of them than the calculation. A service of
//! another enterprise is found by its article; the salary and the overhead were not bought.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::gl::EntryQuery;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::kinds::{ExpenseItem, Item};
use module_sdk_ledger::posting::memo::remember;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, RegisterRecord};
use module_sdk_ledger::vat::compensated::{ByRate, MadeInto, issued_purchases, service_purchases};

use crate::model::articles::Attrs;
use crate::model::catalogs::prod_bom::Spec;
use crate::registers::{IssueRecord, OutputRecord};

/// A cost of the month and its part bought with VAT.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Spent {
    all: Amount,
    by_rate: ByRate,
}

impl Spent {
    fn add(&mut self, all: Amount, by_rate: &ByRate) {
        self.all += all;
        for (rate, amount) in by_rate {
            *self.by_rate.entry(*rate).or_insert(Amount::ZERO) += *amount;
        }
    }

    /// The part of `planned` bought with VAT: `planned × by_rate / all`.
    fn share(&self, planned: Amount, out: &mut ByRate) {
        self.in_proportion(planned.into(), self.all.into(), out);
    }

    /// The purchases with VAT of `norm` units when the cost is that of `units`.
    fn of_quantity(&self, norm: Qty, units: Qty, out: &mut ByRate) {
        self.in_proportion(norm.into(), units.into(), out);
    }

    fn in_proportion(&self, part: Exact, whole: Exact, out: &mut ByRate) {
        for (rate, amount) in &self.by_rate {
            let part = match (part * Exact::from(*amount)).checked_div(whole) {
                Some(v) => v.round(Rounding::Kopeck),
                None => Amount::ZERO,
            };
            if part.is_positive() {
                *out.entry(*rate).or_insert(Amount::ZERO) += part;
            }
        }
    }
}

/// The composition of a product of an organization by the path of the products it goes into, itself
/// the last one with the month of its output.
#[derive(Hash, PartialEq, Eq)]
struct CompositionKey(Id, Vec<(Id, Period)>);

/// The composition of a product in the month of its output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Composition {
    /// The materials issued into the product.
    materials: Spent,
    /// The other direct costs by article.
    articles: BTreeMap<Id, Spent>,
    /// The articles of materials of the calculation.
    material_articles: BTreeSet<Id>,
}

impl Composition {
    /// The composition of `item` of `org` in the month of its last output through `on`. `None` when
    /// there was no output, or no material was issued into the product in that month, or the
    /// composition of the product in that month is being counted already (`inside`).
    pub(crate) fn of(
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        on: Date,
        inside: &MadeInto,
    ) -> Result<Option<Composition>> {
        let Some(month) = month_of_output(ctx, org, item, on)? else {
            return Ok(None);
        };
        let this = (item.id(), month);
        if inside.contains(&this) {
            return Ok(None);
        }
        let path = [inside, &[this]].concat();
        remember(ctx, CompositionKey(*org, path.clone()), || {
            Composition::load(ctx, org, item, month, &path)
        })
    }

    /// The composition of `item` in `month`, the last product of the path `path`.
    fn load(
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        month: Period,
        path: &MadeInto,
    ) -> Result<Option<Composition>> {
        let mut out = Composition::default();
        out.load_materials(ctx, org, item, month, path)?;
        if !out.materials.all.is_positive() {
            return Ok(None);
        }
        out.load_articles(ctx, org, item, month)?;
        Ok(Some(out))
    }

    /// The part bought with VAT, by rate, of a quantity whose planned cost is `planned`.
    pub(crate) fn purchased(&self, planned: &[(Ref<ExpenseItem>, Amount)]) -> ByRate {
        let mut out = ByRate::new();
        for (article, amount) in planned {
            if self.material_articles.contains(&article.id()) {
                self.materials.share(*amount, &mut out);
            } else if let Some(spent) = self.articles.get(&article.id()) {
                spent.share(*amount, &mut out);
            }
        }
        out
    }

    /// The materials issued into the product: the records of `production.issues` name the document,
    /// the material and its quantity, and the costing request of the document its cost.
    fn load_materials(
        &mut self,
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        month: Period,
        path: &MadeInto,
    ) -> Result<()> {
        for (id, rows) in issued_into(ctx, org, item, month)? {
            let Some(doc) = ctx.document_opt(&id)? else {
                continue;
            };
            for p in issued_purchases(ctx, &doc, &rows, path)? {
                self.materials.add(p.written, &p.by_rate);
            }
        }
        Ok(())
    }

    /// The costs of the month debited to the product on 23 by article, and the services bought with
    /// VAT among them.
    fn load_articles(
        &mut self,
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        month: Period,
    ) -> Result<()> {
        let chart = ctx.chart()?;
        let mut attrs = Attrs::new(ctx);
        let mut documents: BTreeSet<Id> = BTreeSet::new();
        for e in ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            from: Some(month.first_day()),
            to: Some(month.last_day()),
            dr: Some(acc::PRODUCTION.code().to_string()),
            ..Default::default()
        })? {
            // A transfer within 23 is not a cost of the month.
            if chart.is_under(&e.entry.cr, acc::PRODUCTION.code()) {
                continue;
            }
            let account = chart.get(&e.entry.dr);
            let at = |kind: &str| {
                account
                    .and_then(|a| a.subconto_index(kind))
                    .and_then(|i| e.entry.dr_sub[i].as_deref())
            };
            if at(Item::CODE) != Some(item.to_string().as_str()) {
                continue;
            }
            let Some(article) = at(ExpenseItem::CODE) else {
                continue;
            };
            if attrs.of(Some(article))?.cost_article.is_material() {
                continue;
            }
            let article = Id::parse(article)
                .map_err(|e| Error::internal(format!("стаття витрат проводки: {e}")))?;
            self.articles
                .entry(article)
                .or_default()
                .add(e.entry.amount, &ByRate::new());
            documents.insert(e.recorder_id);
        }

        for id in documents {
            let Some(doc) = ctx.document_opt(&id)? else {
                continue;
            };
            for (article, rate, net) in service_purchases(ctx, &doc, item)? {
                if let Some(spent) = article.and_then(|a| self.articles.get_mut(&a)) {
                    spent.add(Amount::ZERO, &ByRate::from([(rate, net)]));
                }
            }
        }
        Ok(())
    }

    /// Marks the articles of materials among those of the calculation `planned`.
    pub(crate) fn with_material_articles(
        mut self,
        ctx: &dyn PostingReads,
        planned: &[(Ref<ExpenseItem>, Amount)],
    ) -> Result<Composition> {
        let mut attrs = Attrs::new(ctx);
        for (article, _) in planned {
            let kind = attrs.of(Some(&article.to_string()))?.cost_article;
            if kind.is_material() {
                self.material_articles.insert(article.id());
            }
        }
        Ok(self)
    }
}

/// The part bought with VAT, by the rate of the purchase, of the materials that the specification
/// `spec` norms for `qty` units of its product: the norm of each at the price of the requisitions
/// into the product in the month of `on`, or, when that month has none, in the month of the last
/// output. `None` when a material of the specification was not issued into the product: its price is
/// not known.
pub(crate) fn purchased_by_norms(
    ctx: &dyn PostingReads,
    org: &Id,
    spec: &Spec,
    qty: Qty,
    on: Date,
) -> Result<Option<ByRate>> {
    let product = spec.product;
    let mut month = Period::of(on);
    let mut issued = issued_into(ctx, org, product, month)?;
    if issued.is_empty() {
        let Some(last) = month_of_output(ctx, org, product, on)? else {
            return Ok(None);
        };
        month = last;
        issued = issued_into(ctx, org, product, month)?;
    }

    let path = [(product.id(), month)];
    let mut out = ByRate::new();
    for (material, norm) in spec.norms_for(qty) {
        let mut units = Qty::ZERO;
        let mut purchases = Spent::default();
        for (document, rows) in &issued {
            let rows: Vec<(Id, Qty)> = (rows.iter())
                .filter(|(item, _)| *item == material.item.id())
                .copied()
                .collect();
            let Some(doc) = ctx.document_opt(document)? else {
                continue;
            };
            if rows.is_empty() {
                continue;
            }
            units += rows.iter().map(|(_, qty)| *qty).sum::<Qty>();
            for purchase in issued_purchases(ctx, &doc, &rows, &path)? {
                purchases.add(purchase.written, &purchase.by_rate);
            }
        }
        if !units.is_positive() {
            return Ok(None);
        }
        purchases.of_quantity(norm, units, &mut out);
    }
    Ok(Some(out))
}

/// The part bought with VAT, by the rate of the purchase, of a quantity of `item` whose planned cost
/// is `amounts`, by the composition of its last output through `on` ([`Composition::of`]).
pub(crate) fn purchased_in(
    ctx: &dyn PostingReads,
    org: &Id,
    item: Ref<Item>,
    on: Date,
    inside: &MadeInto,
    amounts: &[(Ref<ExpenseItem>, Amount)],
) -> Result<Option<ByRate>> {
    let Some(composition) = Composition::of(ctx, org, item, on, inside)? else {
        return Ok(None);
    };
    let composition = composition.with_material_articles(ctx, amounts)?;
    Ok(Some(composition.purchased(amounts)))
}

/// The materials that the documents of `month` issued into `product`, by document: the item and the
/// quantity of every row.
fn issued_into(
    ctx: &dyn PostingReads,
    org: &Id,
    product: Ref<Item>,
    month: Period,
) -> Result<BTreeMap<Id, Vec<(Id, Qty)>>> {
    let mut issued: BTreeMap<Id, Vec<(Id, Qty)>> = BTreeMap::new();
    for m in movements(ctx, org, month, IssueRecord::CODE)? {
        let r = IssueRecord::from_reg_row(&m.row)?;
        if r.product != Some(product) || m.sign < 0 {
            continue;
        }
        if let Some(material) = r.item {
            let rows = issued.entry(m.recorder_id).or_default();
            rows.push((material.id(), r.qty));
        }
    }
    Ok(issued)
}

/// The month of the last output of `item` through `on`.
fn month_of_output(
    ctx: &dyn PostingReads,
    org: &Id,
    item: Ref<Item>,
    on: Date,
) -> Result<Option<Period>> {
    let mut last: Option<Date> = None;
    for m in ctx.movements(
        &MovementQuery::new(OutputRecord::CODE, *org).through(MomentBound::end_of_day(on)),
    )? {
        if OutputRecord::from_reg_row(&m.row)?.item == Some(item) && m.sign > 0 {
            last = last.max(Some(m.moment.date));
        }
    }
    Ok(last.map(Period::of))
}

fn movements(
    ctx: &dyn PostingReads,
    org: &Id,
    month: Period,
    register: &str,
) -> Result<Vec<StoredMovement>> {
    ctx.movements(
        &MovementQuery::new(register, *org)
            .after(MomentBound::start_of_day(month.first_day()))
            .through(MomentBound::end_of_day(month.last_day())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::testing::amount;
    use module_sdk_ledger::vat::VatRate;

    #[test]
    fn a_quantity_takes_the_share_of_the_purchases_with_vat() {
        // 6 000,00 of 10 000,00 were bought at 14 %; 250 of 500 units have 5 000,00 of materials.
        let (corn, wages) = (Ref::new(Id::new()), Ref::new(Id::new()));
        let mut c = Composition {
            material_articles: BTreeSet::from([corn.id()]),
            ..Composition::default()
        };
        c.materials.add(
            amount("10000"),
            &ByRate::from([(VatRate::Fourteen, amount("6000"))]),
        );
        let planned = [(corn, amount("5000")), (wages, amount("2500"))];
        assert_eq!(
            c.purchased(&planned),
            ByRate::from([(VatRate::Fourteen, amount("3000"))])
        );
    }
}
