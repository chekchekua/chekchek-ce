//! Step **B** of a level allocates the division's overhead (91): variable in full, fixed within the
//! normal capacity, the rest to the cost of sales (НП(С)БО 16 п. 16; Дт 23
//! [ЗВВ змінні / постійні, division, product] Кт 91, Дт 901 (903) Кт 91).

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::kinds::{Division as DivisionKind, ExpenseItem};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{Account, Kind, RegisterRecord};

use super::division::Division;
use crate::closing::{Articles, link_card, money};
use crate::documents::allocation_base_input::BasePurpose;
use crate::domain::calc::{
    Capacity, OverheadInput, OverheadLine, OverheadResult, OverheadShare, Sub, allocate_overhead,
    sub_ids, sub_ref,
};
use crate::model::articles::{Attrs, Behavior, CostArticle};
use crate::model::divisions::{CapacityMeasure, OutputKind, OverheadBase};
use crate::registers::{CapacityRecord, OverheadRecord, ReleaseKind};
use crate::rules::notices::ProductionNotice;

impl Division<'_> {
    pub(super) fn overhead_weight(
        &self,
        base: OverheadBase,
        product: &str,
        attrs: &mut Attrs<'_, '_>,
    ) -> Result<Exact> {
        Ok(match base {
            OverheadBase::DirectWages => self.basic_wage_of(product, attrs)?,
            OverheadBase::DirectCosts => {
                self.debit_of(product, attrs, CostArticle::in_direct_costs_base)?
            }
            OverheadBase::DirectMaterials => {
                self.debit_of(product, attrs, CostArticle::is_material)?
            }
            OverheadBase::OutputQty => Exact::from(self.data.output_qty(self.d, product)),
            OverheadBase::PlannedCost => self.data.output_planned(self.d, product).exact(),
            OverheadBase::Manual => {
                self.data
                    .base(self.d, &Some(product.to_string()), BasePurpose::Overhead)
            }
        })
    }

    pub(super) fn actual_capacity(
        &self,
        bases: &[(Sub, Exact)],
        attrs: &mut Attrs<'_, '_>,
    ) -> Result<Capacity> {
        Ok(Capacity::new(match self.s.capacity_measure {
            CapacityMeasure::OutputQty => {
                // The volume of the activity: the products and the works together, since the fixed
                // overhead goes to every object of costs (НП(С)БО 16 п. 16).
                let mut volume = Exact::ZERO;
                for o in self.data.outputs_of(self.d) {
                    match o.kind {
                        ReleaseKind::Product | ReleaseKind::Semi | ReleaseKind::Service => {
                            volume += Exact::from(o.qty);
                        }
                        // A by-product is not the output the capacity measures.
                        ReleaseKind::ByProduct => {}
                    }
                }
                for a in self.data.aux_of(self.d) {
                    volume += Exact::from(a.qty);
                }
                volume
            }
            CapacityMeasure::DirectWages => {
                if self.s.overhead_base == OverheadBase::DirectWages {
                    bases.iter().map(|(_, b)| *b).sum()
                } else {
                    let mut sum = Exact::ZERO;
                    for (p, _) in bases {
                        if let Some(p) = p {
                            sum += self.basic_wage_of(p, attrs)?;
                        }
                    }
                    sum
                }
            }
            CapacityMeasure::Manual => self.data.base(self.d, &None, BasePurpose::Capacity),
        }))
    }

    pub(super) fn step_b(
        &mut self,
        ctx: &ReadCtx<'_>,
        articles: &Articles,
        attrs: &mut Attrs<'_, '_>,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let lines = self.overhead_lines(attrs)?;
        if lines.is_empty() {
            return Ok(());
        }
        if !self.s.serves.is_empty() {
            return self.overhead_to_workshops(ctx, articles, attrs, &lines, out);
        }
        let bases = self.overhead_bases(attrs, out)?;
        let capacity = self.actual_capacity(&bases, attrs)?;
        let result = allocate_overhead(&OverheadInput {
            lines: &lines,
            bases: &bases,
            actual_capacity: capacity,
            normal_capacity: self.s.normal_capacity,
            method: self.data.policy.fixed_overhead_method,
            fixed_norm: self.s.fixed_overhead_norm,
        })?;

        let chart = self.chart(ctx)?;
        self.book_overhead(&chart, articles, &bases, &result, out)?;
        self.record_overhead(&lines, &result, out)?;
        self.record_capacity(capacity, out)?;

        let totals = OverheadTotals::of(&lines, &result);
        if result.base_zero {
            out.diagnostics.push(self.no_base(&totals)?);
            return Ok(());
        }
        self.missing_settings(&result, &totals, out);
        if let Some(mixed) = self.mixed_products(ctx, capacity, &totals) {
            out.diagnostics.push(mixed);
        }
        out.diagnostics
            .push(self.overhead_allocated(capacity, &totals));
        Ok(())
    }

    /// The balance of 91 of the division by articles.
    fn overhead_lines(&self, attrs: &mut Attrs<'_, '_>) -> Result<Vec<OverheadLine>> {
        let mut lines = Vec::new();
        for ((division, article), amount) in &self.data.ledger.bal91 {
            if division != self.d || amount.is_zero() {
                continue;
            }
            lines.push(OverheadLine {
                article: article.clone(),
                behavior: attrs.of(article.as_deref())?.overhead_behavior,
                amount: *amount,
            });
        }
        Ok(lines)
    }

    /// The base of the allocation by products.
    ///
    /// If a division with output has a zero base (no wages, say), the output quantity takes its
    /// place, so that a working division's overhead stays in the cost of its products (НП(С)БО 16
    /// п. 15–16). Without output, the overhead goes to the cost of sales.
    pub(super) fn overhead_bases(
        &self,
        attrs: &mut Attrs<'_, '_>,
        out: &mut StepOutcome,
    ) -> Result<Vec<(Sub, Exact)>> {
        let sum = |bases: &[(Sub, Exact)]| bases.iter().map(|(_, base)| *base).sum::<Exact>();
        let recipients = self.recipients();
        let mut bases: Vec<(Sub, Exact)> = Vec::new();
        for product in &recipients {
            let weight = self.overhead_weight(self.s.overhead_base, product, attrs)?;
            bases.push((Some(product.clone()), weight));
        }
        if !sum(&bases).is_zero() || self.s.overhead_base == OverheadBase::OutputQty {
            return Ok(bases);
        }

        let by_quantity: Vec<(Sub, Exact)> = recipients
            .into_iter()
            .map(|product| {
                let qty = self.data.output_qty(self.d, &product);
                (Some(product), Exact::from(qty))
            })
            .collect();
        if sum(&by_quantity).is_zero() {
            return Ok(bases);
        }
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ProductionNotice::OverheadBaseFallback,
            format!(
                "{}: база розподілу ЗВВ «{}» дорівнює нулю — ЗВВ розподілено пропорційно кількості випуску",
                self.name(),
                self.s.overhead_base.label().to_lowercase()
            ),
        )));
        Ok(by_quantity)
    }

    /// The entries of the overhead (Дт 23 for the products, Дт 901 / 903 for the rest, Кт 91) and
    /// the share of every product in the register.
    fn book_overhead(
        &mut self,
        chart: &Chart,
        articles: &Articles,
        bases: &[(Sub, Exact)],
        result: &OverheadResult,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let credits = self.overhead_debits(chart, articles, result)?;
        for share in &result.shares {
            let target = Some(overhead_article(articles, share.behavior).to_string());
            self.move23(&share.product, &target, share.amount, true);
            out.movements.movement(product_share(self.d, share, bases)?);
        }
        for entry in self.credit91_by_rows(chart, credits)? {
            out.movements.entry(entry);
        }
        Ok(())
    }

    /// The entries that debit the products of the division (Дт 23) and the cost of sales (Дт 901 /
    /// 903) with the overhead, in their order, with the article of 91 they credit: the caller sets
    /// the credit by the balance rows ([`Division::credit91_by_rows`]).
    pub(super) fn overhead_debits(
        &self,
        chart: &Chart,
        articles: &Articles,
        result: &OverheadResult,
    ) -> Result<Vec<(Sub, GlEntry)>> {
        let capacity = capacity_percent(result);
        let mut credits: Vec<(Sub, GlEntry)> = Vec::new();
        for share in &result.shares {
            let content = match share.behavior {
                Behavior::Variable => "Розподіл змінних загальновиробничих витрат".to_string(),
                Behavior::Fixed => {
                    format!("Розподіл постійних загальновиробничих витрат{capacity}")
                }
            };
            let target = Some(overhead_article(articles, share.behavior).to_string());
            let entry = GlEntry::between(
                acc::PRODUCTION.account(),
                acc::OVERHEADS.account(),
                share.amount,
            )
            .dr_by_kind(chart, sub_ids(&self.subs23(&target, &share.product))?)
            .content(content);
            credits.push((share.article.clone(), entry));
        }

        for (article, amount) in &result.unallocated {
            let content = if result.base_zero {
                "Загальновиробничі витрати без бази розподілу — до собівартості реалізації"
                    .to_string()
            } else {
                format!("Нерозподілені постійні загальновиробничі витрати{capacity}")
            };
            let entry = GlEntry::between(self.cost_account(), acc::OVERHEADS.account(), *amount)
                .content(content);
            credits.push((article.clone(), entry));
        }
        Ok(credits)
    }

    /// The account of the overhead that no product bears: the cost of sales.
    fn cost_account(&self) -> Account {
        match self.s.output_kind {
            OutputKind::Services => acc::COST_OF_SERVICES.account(),
            OutputKind::Products => acc::COST_OF_FINISHED_GOODS_SOLD.account(),
        }
    }

    /// Records what happened to every article of the overhead.
    pub(super) fn record_overhead(
        &self,
        lines: &[OverheadLine],
        result: &OverheadResult,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let of = |amounts: &[(Sub, Amount)], article: &Sub| -> Amount {
            amounts
                .iter()
                .filter(|(a, _)| a == article)
                .map(|(_, amount)| *amount)
                .sum()
        };
        for line in lines {
            out.movements.movement(
                OverheadRecord {
                    division: sub_ref(self.d)?,
                    article: sub_ref(&line.article)?,
                    behavior: Some(line.behavior),
                    amount: line.amount,
                    unallocated: of(&result.unallocated, &line.article),
                    allocated: of(&result.allocated, &line.article),
                    ..OverheadRecord::default()
                }
                .receipt(),
            );
        }
        Ok(())
    }

    fn record_capacity(&self, actual: Capacity, out: &mut StepOutcome) -> Result<()> {
        out.movements.movement(
            CapacityRecord {
                division: sub_ref(self.d)?,
                measure: Some(self.s.capacity_measure),
                actual: actual.stored(),
                // saturate: a division without its normal capacity stores none (П(С)БО 16 п. 12: all the fixed overhead is allocated)
                normal: self.s.normal_capacity.unwrap_or(Capacity::ZERO).stored(),
            }
            .receipt(),
        );
        Ok(())
    }

    /// The overhead went to the cost of sales, because the products have no base.
    pub(super) fn no_base(&self, totals: &OverheadTotals) -> Result<Diagnostic> {
        let card = link_card(
            &self.data.org,
            self.data.period,
            acc::OVERHEADS.code(),
            Some(self.d),
        )?;
        Ok(Diagnostic::from(Notice::new(ProductionNotice::OverheadBaseZero, format!(
                "{}: загальновиробничі витрати {} віднесено на собівартість реалізації ({}) — немає бази розподілу",
                self.name(),
                money(totals.unallocated),
                self.cost_account()
            )).cause("У місяці підрозділ не випускав продукції і не мав прямих витрат на продукти (база розподілу дорівнює нулю)").link(card)))
    }

    /// The settings of the division that the allocation needed and did not find.
    pub(super) fn missing_settings(
        &self,
        result: &OverheadResult,
        totals: &OverheadTotals,
        out: &mut StepOutcome,
    ) {
        if result.capacity_missing {
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ProductionNotice::NormalCapacityMissing, format!(
                        "{}: нормальну потужність не задано — постійні ЗВВ {} розподілено повністю",
                        self.name(),
                        money(totals.fixed)
                    )).cause("НП(С)БО 16 п. 16: постійні ЗВВ розподіляються на продукцію в межах нормальної потужності, решта — до собівартості реалізації")),
            );
        }
        if result.norm_missing {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ProductionNotice::OverheadNormMissing,
                format!(
                    "{}: для розподілу за нормативною ставкою немає нормативних постійних ЗВВ або нормальної потужності — застосовано коефіцієнт потужності",
                    self.name()
                ),
            )));
        }
    }

    /// Capacity counted in pieces of different products adds up units of different labor (a
    /// wardrobe and a chest of drawers).
    ///
    /// The normal capacity is «очікуваний середній обсяг діяльності» (НП(С)БО 16 п. 16), and for
    /// several products it is measured in comparable units: standard hours, machine hours, direct
    /// wages (unverified: the norm does not name the unit). This is an information notice with
    /// advice, not a warning: the figures follow the policy the enterprise chose, and a monthly
    /// warning about a setting teaches users to skip the diagnostics. The allocation stays as set.
    fn mixed_products(
        &self,
        ctx: &ReadCtx<'_>,
        actual: Capacity,
        totals: &OverheadTotals,
    ) -> Option<Diagnostic> {
        let counts_pieces = self.s.capacity_measure == CapacityMeasure::OutputQty
            && self.s.normal_capacity.is_some_and(|n| !n.is_zero())
            && totals.fixed.is_positive();
        if !counts_pieces {
            return None;
        }

        let products = self.data.output_products(self.d);
        if products.len() < 2 {
            return None;
        }
        let has_services = self.data.aux_of(self.d).next().is_some()
            || (self.data.outputs_of(self.d)).any(|o| o.kind == ReleaseKind::Service);
        let what = if has_services {
            "виробів і послуг"
        } else {
            "виробів"
        };

        let names = ctx.names();
        Some(Diagnostic::from(Notice::new(ProductionNotice::CapacityMixedProducts, format!(
                "{}: фактичну потужність {} пораховано в кількості випуску {} різних {what} ({}) — коефіцієнт потужності складає непорівнянні одиниці",
                self.name(),
                format::decimal(actual.exact().decimal(), 0, 3),
                products.len(),
                products
                    .iter()
                    .map(|p| format!("«{}»", names.get(p)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )).cause("Нормальна потужність — очікуваний середній обсяг діяльності (НП(С)БО 16 п. 16); вироби різної трудомісткості в штуках не порівнянні, тож частка постійних ЗВВ у собівартості залежить від асортименту, а не від завантаження цеху")))
    }

    /// The summary of the allocation.
    pub(super) fn overhead_allocated(
        &self,
        actual: Capacity,
        totals: &OverheadTotals,
    ) -> Diagnostic {
        let capacity = match self.s.normal_capacity {
            Some(normal) if !normal.is_zero() => format!(
                "; потужність {} / {} ({})",
                format::decimal(actual.exact().decimal(), 0, 3),
                format::decimal(normal.exact().decimal(), 0, 3),
                self.s.capacity_measure.label()
            ),
            _ => String::new(),
        };
        Diagnostic::from(Notice::new(
            ProductionNotice::OverheadAllocated,
            format!(
                "{}: розподілено ЗВВ — змінні {}, постійні {} з {}, не розподілено {}{capacity}",
                self.name(),
                money(totals.variable),
                money(totals.fixed_allocated),
                money(totals.fixed),
                money(totals.unallocated)
            ),
        ))
    }

    /// Splits the Кт 91 of the step's entries by the balance rows of 91 behind the key (division,
    /// article) as read (Інструкція № 291, рах. 91 — аналітика «за місцями виникнення, центрами і
    /// статтями (видами) витрат»). With one row, the entries take its division as they were posted,
    /// or none when the policy's default division stood in for it. With several rows (with and
    /// without a division), `Amount::allocate_table` splits the entries of the article, so that
    /// each row is credited exactly its balance and 91 closes by every row, not only by the key.
    /// The entries keep their order.
    pub(super) fn credit91_by_rows(
        &self,
        chart: &Chart,
        credits: Vec<(Sub, GlEntry)>,
    ) -> Result<Vec<GlEntry>> {
        let mut by_article: BTreeMap<Sub, Vec<usize>> = BTreeMap::new();
        for (i, (article, _)) in credits.iter().enumerate() {
            by_article.entry(article.clone()).or_default().push(i);
        }
        // What each entry becomes: one entry per balance row it credits.
        let mut split: Vec<Vec<GlEntry>> = vec![Vec::new(); credits.len()];
        for (article, indices) in by_article {
            let mut rows: Vec<(Sub, Amount)> = Vec::new();
            if let Some(raw) = self
                .data
                .ledger
                .raw91
                .get(&(self.d.clone(), article.clone()))
            {
                rows.extend(
                    raw.iter()
                        .filter(|(_, a)| !a.is_zero())
                        .map(|(d, a)| (d.clone(), *a)),
                );
            }
            if rows.is_empty() {
                rows.push((self.d.clone(), Amount::ZERO));
            }
            let credit = |division: &Sub| -> Vec<(&'static str, String)> {
                let mut v = Vec::new();
                if let Some(a) = &article {
                    v.push((ExpenseItem::CODE, a.clone()));
                }
                if let Some(d) = division {
                    v.push((DivisionKind::CODE, d.clone()));
                }
                v
            };
            if let [(division, _)] = rows.as_slice() {
                for &i in &indices {
                    let e = credits[i].1.clone();
                    split[i].push(e.cr_by_kind(chart, sub_ids(&credit(division))?));
                }
                continue;
            }
            let parts: Vec<Amount> = indices.iter().map(|&i| credits[i].1.amount).collect();
            let nets: Vec<Amount> = rows.iter().map(|(_, a)| *a).collect();
            let cells = Amount::allocate_table(&parts, &nets)
                .map_err(|e| Error::internal(e.to_string()))?;
            for (&i, by_row) in indices.iter().zip(cells) {
                for ((division, _), part) in rows.iter().zip(by_row) {
                    if part.is_zero() {
                        continue;
                    }
                    let mut entry = credits[i].1.clone();
                    entry.amount = part;
                    split[i].push(entry.cr_by_kind(chart, sub_ids(&credit(division))?));
                }
            }
        }
        Ok(split.into_iter().flatten().collect())
    }
}

/// The share of a product in an article of the overhead, in `production.overhead`: `division` is the one
/// whose overhead it is.
pub(super) fn product_share(
    division: &Sub,
    share: &OverheadShare,
    bases: &[(Sub, Exact)],
) -> Result<RegMovement> {
    Ok(OverheadRecord {
        division: sub_ref(division)?,
        article: sub_ref(&share.article)?,
        behavior: Some(share.behavior),
        product: sub_ref(&share.product)?,
        allocated: share.amount,
        // The register keeps the product's base with two decimals.
        base: bases
            .iter()
            .find(|(product, _)| *product == share.product)
            .map(|(_, base)| base.round(Rounding::Kopeck))
            // saturate: a product without an allocation base counts as zero
            .unwrap_or(Amount::ZERO),
        ..OverheadRecord::default()
    }
    .receipt())
}

/// The article on 23 that keeps the overhead of a behaviour.
pub(super) fn overhead_article(articles: &Articles, behavior: Behavior) -> Id {
    match behavior {
        Behavior::Variable => articles.overhead_variable,
        Behavior::Fixed => articles.overhead_fixed,
    }
}

/// The overhead of a division in the texts of the step.
pub(super) struct OverheadTotals {
    /// The fixed overhead of the month.
    fixed: Amount,
    /// The variable overhead put on the products.
    variable: Amount,
    /// The fixed overhead put on the products.
    fixed_allocated: Amount,
    unallocated: Amount,
}

impl OverheadTotals {
    pub(super) fn of(lines: &[OverheadLine], result: &OverheadResult) -> OverheadTotals {
        let allocated = |behavior: Behavior| {
            result
                .shares
                .iter()
                .filter(|share| share.behavior == behavior)
                .map(|share| share.amount)
                .sum()
        };
        OverheadTotals {
            fixed: lines
                .iter()
                .filter(|line| line.behavior == Behavior::Fixed)
                .map(|line| line.amount)
                .sum(),
            variable: allocated(Behavior::Variable),
            fixed_allocated: allocated(Behavior::Fixed),
            unallocated: result.unallocated.iter().map(|(_, amount)| *amount).sum(),
        }
    }
}

/// « (потужність 80,00 %)» for the content of the entries; empty for a division without its normal
/// capacity.
fn capacity_percent(result: &OverheadResult) -> String {
    match result.ratio {
        Some(ratio) => format!(
            " (потужність {} %)",
            format::decimal(ratio.percent_value(), 2, 2)
        ),
        None => String::new(),
    }
}
