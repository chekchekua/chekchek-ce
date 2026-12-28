//! Step **C** of a level values the WIP by the method of the division ([`super::wip`]). The actual
//! cost of the output is `Pool − WIP` by articles, and the output received at the planned cost is
//! corrected to it ([`super::output`]).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::RegisterRecord;

use super::cost_objects::ObjectCosts;
use super::defects::ShopDefects;
use super::division::Division;
use crate::closing::{Articles, link_card_23, money};
use crate::domain::calc::{Sub, limit_wip, shares, sub_ref};
use crate::model::articles::Attrs;
use crate::queries::month_data::{AuxRec, Consumer, DefectActRec, OutputRec};
use crate::registers::{CalcRecord, ReleaseKind};
use crate::rules::notices::ProductionNotice;

/// Amounts by the articles of cost.
pub(super) type ByArticle = BTreeMap<Sub, Amount>;

/// A product of the division while step C values it.
#[derive(Default)]
pub(super) struct ProductCost {
    /// The product as the subconto of 23 keeps it.
    pub id: String,
    pub name: String,
    /// The planned credits of 23 by the output documents.
    pub planned_stock: BTreeMap<Sub, BTreeMap<Id, Amount>>,
    /// The planned credits of 23 by the consumers of the services.
    pub planned_services: BTreeMap<Sub, BTreeMap<Consumer, Amount>>,
    /// The articles with a balance, a planned credit or a defect.
    articles: BTreeSet<Sub>,
    /// The costs of the month: the balance of 23 with the planned credits put back.
    pub pool: ByArticle,
    planned: ByArticle,
    /// What the acts already credited to 23 for the defects that the step values.
    pub defects_planned: ByArticle,
    /// The actual cost of the output, `Pool − WIP`; with the defects until they are valued.
    pub actual: ByArticle,
    /// What stays in progress at the end of the month.
    pub wip: ByArticle,
    /// The costs of the cost objects whose work was not handed over: in progress, outside `pool`.
    undelivered: ByArticle,
    /// What the step credits to 23 over the planned cost.
    pub corrections: ByArticle,
}

impl ProductCost {
    /// The product as a subconto of 23.
    pub fn sub(&self) -> Sub {
        Some(self.id.clone())
    }

    /// Takes the costs of a work that was not handed over out of the costs of the output.
    pub fn leave_in_progress(&mut self, costs: &ByArticle) {
        for (article, amount) in costs {
            self.articles.insert(article.clone());
            *self.pool.entry(article.clone()).or_default() -= *amount;
            *self.undelivered.entry(article.clone()).or_default() += *amount;
        }
    }

    /// Whether some works of the product are not handed over.
    pub fn has_undelivered(&self) -> bool {
        !self.undelivered.is_empty()
    }

    /// The parts of `amount` by the articles, in proportion to their actual cost.
    pub fn divide_by_articles(&self, amount: Amount) -> Result<ByArticle> {
        let weights: Vec<Exact> = (self.actual.values())
            .map(|cost| cost.exact().max_of(Exact::ZERO))
            .collect();
        let parts = shares(amount, &weights)?;
        Ok(self
            .actual
            .keys()
            .cloned()
            .zip(parts.into_iter().flatten())
            .collect())
    }
}

/// The amount of an article; one without an amount has a zero.
fn amount_of(amounts: &ByArticle, article: &Sub) -> Amount {
    // saturate: an article without an amount in the calculation has a zero there
    amounts.get(article).copied().unwrap_or(Amount::ZERO)
}

/// What a division released of one product in the month.
pub(super) enum Released<'d> {
    /// Received to a warehouse.
    Stock(Vec<&'d OutputRec>),
    Services {
        /// The quantity rendered to customers.
        sold: Qty,
        /// The services of an auxiliary division to its consumers.
        consumed: Vec<&'d AuxRec>,
    },
    Nothing,
}

impl<'a> Division<'a> {
    pub(super) fn step_c(
        &mut self,
        ctx: &ReadCtx<'_>,
        arts: &Articles,
        attrs: &mut Attrs<'_, '_>,
        objects: &mut ObjectCosts,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let mut count_missing = false;
        for product in self.products_to_close() {
            let books = (arts, &mut *objects);
            self.close_product(ctx, books, attrs, &product, &mut count_missing, out)?;
        }

        if count_missing {
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ProductionNotice::WipCountMissing, format!(
                        "{}: метод оцінки НЗВ потребує інвентаризації, але опису за місяць немає — НЗВ прийнято нульовим",
                        self.name()
                    ))),
            );
        }
        self.materials_at_plan_notice(ctx, out);
        self.unassigned_in_progress(out)
    }

    /// The products with costs, output or a defect to value, in a stable order.
    fn products_to_close(&self) -> Vec<String> {
        let costed = self.bal.keys().filter_map(|(product, _)| product.clone());
        let released = self.data.output_products(self.d);
        // A defect waiting for the actual cost closes its 24 here even without costs or output.
        let defective = self
            .data
            .defect_acts
            .iter()
            .filter(|((division, _), acts)| {
                division == self.d && acts.iter().any(|act| act.at_closing())
            })
            .filter_map(|((_, product), _)| product.clone());

        let mut products: Vec<String> = Vec::new();
        for product in costed.chain(released).chain(defective) {
            if !products.contains(&product) {
                products.push(product);
            }
        }
        products
    }

    /// The costs without a product left on the division are its WIP.
    fn unassigned_in_progress(&self, out: &mut StepOutcome) -> Result<()> {
        for ((product, article), amount) in &self.bal {
            if product.is_none() && !amount.is_zero() {
                out.movements.movement(
                    CalcRecord {
                        division: sub_ref(self.d)?,
                        article: sub_ref(article)?,
                        wip: *amount,
                        ..CalcRecord::default()
                    }
                    .receipt(),
                );
            }
        }
        Ok(())
    }

    fn close_product(
        &mut self,
        ctx: &ReadCtx<'_>,
        (arts, objects): (&Articles, &mut ObjectCosts),
        attrs: &mut Attrs<'_, '_>,
        product: &str,
        count_missing: &mut bool,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let defects = (self.data).defects_to_value(&(self.d.clone(), Some(product.to_string())));
        let mut cost = self.pool_of(product, ctx.names().get(product), &defects);
        let released = self.released(&cost)?;
        if matches!(released, Released::Nothing) && defects.is_empty() {
            return self.all_in_progress(&cost, out);
        }
        if let Released::Services { sold, .. } = &released
            && !sold.is_zero()
            && !self.keep_undelivered(ctx, objects, &mut cost, out)?
        {
            return Ok(());
        }

        let counted = self.counted_wip(ctx, attrs, &cost, count_missing, out)?;
        self.split_pool(ctx, &mut cost, &counted, out);
        if self.actual_is_negative(&cost, out)? {
            return Ok(());
        }
        self.add_materials_at_plan(ctx, attrs, &cost)?;

        let chart = self.chart(ctx)?;
        if !defects.is_empty() {
            let has_output = !matches!(released, Released::Nothing);
            let defects = ShopDefects::new(defects, has_output);
            self.value_defects(ctx, (&chart, arts), &mut cost, &defects, out)?;
            if self.actual_is_negative(&cost, out)? {
                return Ok(());
            }
            cost.articles.extend(cost.actual.keys().cloned());
            cost.articles.extend(cost.wip.keys().cloned());
        }

        match released {
            Released::Stock(outputs) => {
                self.correct_stock(ctx, &chart, &mut cost, &outputs, out)?;
            }
            Released::Services { sold, consumed } => {
                self.distribute_services(&chart, &mut cost, sold, &consumed, out)?;
            }
            Released::Nothing => {}
        }
        self.record(&cost, out)
    }

    /// The costs of a product: `Pool_e` is the balance of 23 with the planned credits of the output
    /// documents, of the services to consumers and of the `defects` put back.
    fn pool_of(&self, product: &str, name: String, defects: &[&DefectActRec]) -> ProductCost {
        let ledger = &self.data.ledger;
        let ours =
            |division: &Sub, item: &Sub| division == self.d && item.as_deref() == Some(product);
        let planned_stock: BTreeMap<Sub, BTreeMap<Id, Amount>> = ledger
            .output_credits
            .iter()
            .filter(|((division, item, _), _)| ours(division, item))
            .map(|((_, _, article), by_doc)| (article.clone(), by_doc.clone()))
            .collect();
        let planned_services: BTreeMap<Sub, BTreeMap<Consumer, Amount>> = ledger
            .aux_credits
            .iter()
            .filter(|((division, item, _), _)| ours(division, item))
            .map(|((_, _, article), by_consumer)| (article.clone(), by_consumer.clone()))
            .collect();

        let mut planned = ByArticle::new();
        for (article, by_doc) in &planned_stock {
            *planned.entry(article.clone()).or_default() += by_doc.values().copied().sum();
        }
        for (article, by_consumer) in &planned_services {
            *planned.entry(article.clone()).or_default() += by_consumer.values().copied().sum();
        }
        let mut pool = planned.clone();
        for ((item, article), balance) in &self.bal {
            if item.as_deref() == Some(product) {
                *pool.entry(article.clone()).or_default() += *balance;
            }
        }
        let mut defects_planned = ByArticle::new();
        for ((division, item, article), by_act) in &ledger.defect_credits {
            if !ours(division, item) {
                continue;
            }
            let planned: Amount = defects
                .iter()
                .filter_map(|act| by_act.get(&act.id))
                .copied()
                .sum();
            if !planned.is_zero() {
                *defects_planned.entry(article.clone()).or_default() += planned;
                *pool.entry(article.clone()).or_default() += planned;
            }
        }

        ProductCost {
            id: product.to_string(),
            name,
            planned_stock,
            planned_services,
            articles: pool.keys().cloned().collect(),
            pool,
            planned,
            defects_planned,
            actual: ByArticle::new(),
            wip: ByArticle::new(),
            undelivered: ByArticle::new(),
            corrections: ByArticle::new(),
        }
    }

    fn released(&self, cost: &ProductCost) -> Result<Released<'a>> {
        let data = self.data;
        let outputs = || data.outputs_of(self.d).filter(|o| o.item == cost.id);
        let stock: Vec<&OutputRec> = outputs().filter(|o| o.kind.is_stock()).collect();
        let sold: Qty = outputs()
            .filter(|o| o.kind == ReleaseKind::Service)
            .map(|o| o.qty)
            .sum();
        let consumed: Vec<&AuxRec> = data
            .aux_of(self.d)
            .filter(|a| a.service == cost.id)
            .collect();

        let has_services = !sold.is_zero() || !consumed.is_empty();
        match (stock.is_empty(), has_services) {
            (true, false) => Ok(Released::Nothing),
            (true, true) => Ok(Released::Services { sold, consumed }),
            (false, false) => Ok(Released::Stock(stock)),
            // Documents accept an item only in the table for its kind: the products and
            // semi-finished products of «Звіт виробництва» are not services, while its services and
            // «Звіт допоміжного виробництва» take a service (`production_output::validate`,
            // `aux_service_report`). So one item of the month on both sides is a bug in the
            // program, not a problem in the data.
            (false, true) => Err(Error::internal(format!(
                "{}: «{}» випущено і на склад, і як роботи (послуги)",
                self.name(),
                cost.name
            ))),
        }
    }

    /// With no output, everything stays in WIP.
    fn all_in_progress(&self, cost: &ProductCost, out: &mut StepOutcome) -> Result<()> {
        let total: Amount = cost.pool.values().copied().sum();
        if !total.is_zero() {
            out.diagnostics.push(Diagnostic::from(Notice::new(ProductionNotice::WipNoOutput, format!(
                    "{}: «{}» у місяці не випускали — витрати {} залишено в незавершеному виробництві",
                    self.name(),
                    cost.name,
                    money(total)
                ))));
        }

        for (article, amount) in &cost.pool {
            if amount.is_zero() {
                continue;
            }
            out.movements.movement(
                CalcRecord {
                    division: sub_ref(self.d)?,
                    product: sub_ref(&cost.sub())?,
                    article: sub_ref(article)?,
                    wip: *amount,
                    ..CalcRecord::default()
                }
                .receipt(),
            );
        }
        Ok(())
    }

    /// Splits the costs into the WIP, `counted` within the costs of each article, and the actual
    /// cost of the output. An article that the count values without a cost to cover it (the
    /// overhead of a month without any) has no WIP, and the notice names it.
    fn split_pool(
        &self,
        ctx: &ReadCtx<'_>,
        cost: &mut ProductCost,
        counted: &ByArticle,
        out: &mut StepOutcome,
    ) {
        let mut limited: Vec<(Sub, Amount, Amount)> = Vec::new();
        let costless = (counted.keys())
            .filter(|article| !cost.pool.contains_key(*article))
            .map(|article| (article.clone(), Amount::ZERO));
        let costs: Vec<(Sub, Amount)> = (cost.pool.clone().into_iter())
            .chain(costless.collect::<Vec<_>>())
            .collect();
        for (article, costs) in costs {
            // The count values all the works of the product, those not handed over among them.
            let valued = (amount_of(counted, &article) - amount_of(&cost.undelivered, &article))
                .max_of(Amount::ZERO);
            let (wip, over) = limit_wip(valued, costs);
            if over {
                limited.push((article.clone(), valued, wip));
            }
            let actual = costs - wip;
            if !actual.is_zero() {
                cost.actual.insert(article.clone(), actual);
            }
            if cost.pool.contains_key(&article) {
                cost.wip.insert(article, wip);
            }
        }

        if !limited.is_empty() {
            let articles: Vec<String> = (limited.iter())
                .map(|(article, valued, wip)| {
                    let name = match article {
                        Some(id) => ctx.names().get(id),
                        None => "без статті".to_string(),
                    };
                    format!(
                        "«{name}» — {} за описом, витрат {}",
                        money(*valued),
                        money(*wip)
                    )
                })
                .collect();
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ProductionNotice::WipExceedsCosts,
                format!(
                    "{}: оцінка НЗВ «{}» за статтями більша за витрати — НЗВ обмежено сумою витрат: {}",
                    self.name(),
                    cost.name,
                    articles.join("; ")
                ),
            )));
        }
    }

    /// Whether the actual cost of the product is negative, which stops its closing with an error.
    fn actual_is_negative(&self, cost: &ProductCost, out: &mut StepOutcome) -> Result<bool> {
        let total: Amount = cost.actual.values().copied().sum();
        if !total.is_negative() {
            return Ok(false);
        }
        out.diagnostics.push(
            Diagnostic::from(Notice::new(ProductionNotice::NegativeActualCost, format!(
                    "{}: фактична собівартість «{}» від'ємна ({}): зворотні відходи, супутня продукція і брак, списані з рахунку 23, перевищують витрати на продукт",
                    self.name(),
                    cost.name,
                    money(total)
                )))
            // The planned credits of the output are added back to the pool, so only the credits
            // of waste, by-products and defects can make the actual cost negative.
            .cause("Фактична собівартість — це витрати на продукт за місяць мінус оцінка зворотних відходів, супутньої продукції і браку (НП(С)БО 16 п. 11, 12). Оцінка вийшла більшою за витрати (або витрати віднесено на інший продукт чи підрозділ)")
            .link(link_card_23(&self.data.org, self.data.period, self.d)?),
        );
        Ok(true)
    }

    /// Records the calculation of the product in `production.calc`; its WIP is the balance of 23
    /// from now on.
    fn record(&mut self, cost: &ProductCost, out: &mut StepOutcome) -> Result<()> {
        let of = amount_of;
        for article in &cost.articles {
            let calculation = CalcRecord {
                division: sub_ref(self.d)?,
                product: sub_ref(&cost.sub())?,
                article: sub_ref(article)?,
                wip: of(&cost.wip, article) + of(&cost.undelivered, article),
                actual: of(&cost.actual, article),
                planned: of(&cost.planned, article),
                correction: of(&cost.corrections, article),
            };
            self.bal
                .insert((cost.sub(), article.clone()), calculation.wip);
            let amounts = [
                calculation.wip,
                calculation.actual,
                calculation.planned,
                calculation.correction,
            ];
            if amounts.iter().any(|amount| !amount.is_zero()) {
                out.movements.movement(calculation.receipt());
            }
        }
        Ok(())
    }
}
