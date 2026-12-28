//! Between the steps **A** and **B** of a workshop that another division serves
//! ([`super::overhead_service`]): the overhead the division gave to the products of the workshop is
//! divided between them again, by the base of the workshop itself.
//!
//! The division closes on a lower level, when the own semi-finished products are still at the planned
//! cost, so the direct costs without a product, and with them the base, are divided another way than
//! at the closing of the workshop. The base of a product is one for the month (НП(С)БО 16 п. 16
//! divides the overhead «на кожен об'єкт витрат з використанням бази розподілу»). The part of the
//! workshop does not change, only its division between the products (Дт 23 [ЗВВ, workshop, product]
//! Кт 91 [the serving division], a storno for the products whose part falls).

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::kinds::{Division as DivisionKind, ExpenseItem};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, RegisterRecord};

use super::division::Division;
use super::overhead::overhead_article;
use crate::closing::Articles;
use crate::domain::calc::{Sub, shares, sub_ids, sub_ref};
use crate::model::articles::{Attrs, Behavior};
use crate::registers::{OverheadRecord, ServedShop};

/// The overhead that a serving division gave to the workshop.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Given {
    division: Sub,
    article: Sub,
    behavior: Behavior,
}

/// What a product has from the division of the serving department and what the final base gives it.
#[derive(Default)]
struct Parts {
    allocated: Amount,
    interim_base: Amount,
    base: Amount,
    part: Amount,
}

/// The parts of the products of the workshop with their bases.
type ByProduct = BTreeMap<Sub, (Amount, Amount)>;

impl Division<'_> {
    /// Divides the overhead of the divisions that serve the workshop by its final base.
    pub(super) fn served_by_final_base(
        &mut self,
        ctx: &ReadCtx<'_>,
        articles: &Articles,
        attrs: &mut Attrs<'_, '_>,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let mut given: BTreeMap<Given, ByProduct> = BTreeMap::new();
        for share in (self.data.served.iter()).filter(|share| share.shop == *self.d) {
            let part = given
                .entry(Given {
                    division: share.division.clone(),
                    article: share.article.clone(),
                    behavior: share.behavior,
                })
                .or_default()
                .entry(share.product.clone())
                .or_default();
            part.0 += share.allocated;
            part.1 += share.base;
        }
        if given.is_empty() {
            return Ok(());
        }
        // The messages about the base belong to step B, which reads the same one.
        let bases = self.overhead_bases(attrs, &mut StepOutcome::default())?;
        let chart = self.chart(ctx)?;
        for (given, interim) in given {
            self.divide_again((&chart, articles), &given, &interim, &bases, out)?;
        }
        Ok(())
    }

    fn divide_again(
        &mut self,
        (chart, articles): (&Chart, &Articles),
        given: &Given,
        interim: &ByProduct,
        bases: &[(Sub, Exact)],
        out: &mut StepOutcome,
    ) -> Result<()> {
        let mut products: BTreeMap<&Sub, Parts> = BTreeMap::new();
        for (product, (allocated, base)) in interim {
            let parts = products.entry(product).or_default();
            (parts.allocated, parts.interim_base) = (*allocated, *base);
        }
        for (product, base) in bases {
            products.entry(product).or_default().base = base.round(Rounding::Kopeck);
        }
        if (products.values()).all(|parts| parts.interim_base == parts.base) {
            return Ok(());
        }

        let total: Amount = interim.values().map(|(allocated, _)| *allocated).sum();
        let weights: Vec<Exact> = bases.iter().map(|(_, base)| *base).collect();
        let Some(shares) = shares(total, &weights)? else {
            // Nothing to divide by: the parts of the serving division stay.
            return Ok(());
        };
        for ((product, _), share) in bases.iter().zip(shares) {
            products.entry(product).or_default().part = share;
        }

        for (product, parts) in products {
            let part = parts.part - parts.allocated;
            let base = parts.base - parts.interim_base;
            if part.is_zero() && base.is_zero() {
                continue;
            }
            self.move_served((chart, articles), given, product, (part, base), out)?;
        }
        Ok(())
    }

    /// Adds `part` of the overhead to the product (a storno when it is negative), and `base` to its
    /// base in the register.
    fn move_served(
        &mut self,
        (chart, articles): (&Chart, &Articles),
        given: &Given,
        product: &Sub,
        (part, base): (Amount, Amount),
        out: &mut StepOutcome,
    ) -> Result<()> {
        if !part.is_zero() {
            let target = Some(overhead_article(articles, given.behavior).to_string());
            let mut credit = Vec::new();
            if let Some(article) = &given.article {
                credit.push((ExpenseItem::CODE, article.clone()));
            }
            if let Some(division) = &given.division {
                credit.push((DivisionKind::CODE, division.clone()));
            }
            out.movements.entry(
                GlEntry::between(acc::PRODUCTION.account(), acc::OVERHEADS.account(), part)
                    .dr_by_kind(chart, sub_ids(&self.subs23(&target, product))?)
                    .cr_by_kind(chart, sub_ids(&credit)?)
                    .content(
                        "Загальновиробничі витрати підрозділу, що обслуговує цех, — за остаточною базою цеху",
                    ),
            );
            self.move23(product, &target, part, true);
        }
        let record = OverheadRecord {
            division: sub_ref(&given.division)?,
            article: sub_ref(&given.article)?,
            behavior: Some(given.behavior),
            product: sub_ref(product)?,
            allocated: part,
            base,
            ..OverheadRecord::default()
        }
        .receipt();
        out.movements.movement(match sub_ref(self.d)? {
            Some(shop) => record.with(&ServedShop(shop)),
            None => record,
        });
        Ok(())
    }
}
