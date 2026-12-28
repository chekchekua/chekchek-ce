//! Defects closed by a level step (Інструкція № 291, рахунок 24; НП(С)БО 16 п. 11). Final shop
//! defects are valued at the month's actual cost of a unit, as the output they share it with, and
//! defects taken from the warehouse are written off after the costing has revalued them, by the
//! rules of step 33.

use std::collections::BTreeSet;

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::RegisterRecord;

use super::actual_cost::{ByArticle, ProductCost};
use super::division::Division;
use super::{LevelStep, Within};
use crate::closing::production_defects::{
    ActShare, DefectTarget, act_exceeds, act_shares, booked_cost, negative_balance, split_by_norm,
    split_with_repairs, write_off,
};
use crate::closing::repair_costs::RepairLoss;
use crate::closing::{Articles, link_card_23, money};
use crate::domain::calc::{Sub, sub_ids, sub_ref};
use crate::domain::defects::{Defective, at_unit, parts};
use crate::model::divisions::WipMethod;
use crate::queries::month_data::{DefectActRec, MonthData};
use crate::registers::CalcRecord;
use crate::rules::notices::ProductionNotice;

impl LevelStep {
    /// Writes off 24 for the pairs with a defect taken from the warehouse whose batches are final
    /// at this level, by the rules of step 33 (НП(С)БО 16 п. 11): above the norms to the cost of
    /// sales, within the norms to 23 [Втрати від браку] of the product. For a division of this
    /// level, the loss was already put in the pool of the product before step C (`assumed`), so it
    /// is in the actual cost of the month's output, or stays in the WIP if there is no output. A
    /// division of a lower level is already closed: the loss stays in its WIP and joins the cost of
    /// next month's output. Returns the within-norm losses of the pairs of this level's divisions.
    pub(super) fn close_warehouse_defects(
        &self,
        read: &ReadCtx<'_>,
        data: &MonthData,
        articles: &Articles,
        assumed: &Within,
        force: bool,
        out: &mut StepOutcome,
    ) -> Result<Within> {
        let chart = read.chart()?;
        let names = read.names();
        let mut written = Within::new();
        for (key, acts) in &data.defect_acts {
            if !data.defects_from_warehouse(key) || data.defect_level(key)? != self.level {
                continue;
            }
            let in_pool = data.settings(&key.0)?.closing_level == self.level;
            // saturate: a key without movements has a zero balance
            let mut balance = data.ledger.bal24.get(key).copied().unwrap_or(Amount::ZERO);
            // The defects of the shop are written off by the level step of the division. If it is this
            // one, its entries are not in the balance yet.
            let shop = data.defects_to_value(key);
            if in_pool {
                let left = act_shares(data, key, shop.iter().copied(), |a| {
                    booked_cost(data, key, a)
                });
                balance -= own_loss(&left);
            }
            let division = data.settings(&key.0)?.name;
            // saturate: a key without a product shows blank
            let pname = key.1.as_deref().map(|x| names.get(x)).unwrap_or_default();
            if balance.is_negative() {
                out.diagnostics.push(negative_balance(
                    &data.org,
                    data.period,
                    &division,
                    &pname,
                    balance,
                )?);
                continue;
            }
            if balance.is_zero() {
                continue;
            }
            let others = acts.iter().filter(|a| !shop.iter().any(|s| s.id == a.id));
            let shares = act_shares(data, key, others, |a| booked_cost(data, key, a));
            let titles = (division.as_str(), pname.as_str());
            let mut loss = split_with_repairs(data, (key, titles), balance, &shares, out)?;
            if loss.has_negative_part() {
                out.diagnostics
                    .push(act_exceeds(&data.org, data.period, &division, &pname)?);
                continue;
            }
            if in_pool {
                if !loss.within_norm.is_zero() {
                    written.insert(key.clone(), loss.within_norm);
                }
                // saturate: a key without movements has a zero balance
                let pooled = assumed.get(key).copied().unwrap_or(Amount::ZERO);
                if force && pooled != loss.within_norm {
                    // The rounding rule of the search: if it did not settle (the secant oscillates
                    // on a cent), the pool keeps the assumed loss, and the cents of the difference
                    // go to the cost of sales with the loss above the norms, so that 23 = WIP and
                    // 24 = 0; the write-off entry shows them. This is a rounding difference of the
                    // method, not a notice, because no data of the accountant change it. (No case
                    // reaches it, so it has no code in the catalogue.)
                    loss.over_norm += loss.within_norm - pooled;
                    loss.within_norm = pooled;
                }
            }
            write_off(
                &chart,
                articles,
                data,
                DefectTarget {
                    division: &key.0,
                    product: &key.1,
                    name: &pname,
                },
                loss,
                &mut out.movements,
            )?;
            if loss.within_norm.is_zero() {
                continue;
            }
            let has_output = key
                .1
                .as_ref()
                .is_some_and(|p| data.output_products(&key.0).contains(p));
            if in_pool && has_output {
                out.diagnostics
                    .push(defect_in_cost(&division, &pname, loss.within_norm));
                continue;
            }
            if !in_pool {
                out.movements.movement(
                    CalcRecord {
                        division: sub_ref(&key.0)?,
                        product: sub_ref(&key.1)?,
                        article: Some(module_sdk_ledger::typed::Ref::new(articles.defects)),
                        wip: loss.within_norm,
                        ..CalcRecord::default()
                    }
                    .receipt(),
                );
            }
            out.diagnostics
                .push(defect_in_wip(&division, &pname, loss.within_norm));
        }
        Ok(written)
    }
}

/// The loss of the acts themselves: their cost less what they credit to 24.
fn own_loss(acts: &[ActShare]) -> Amount {
    let loss: Exact = acts.iter().map(|act| act.cost - act.reduced).sum();
    loss.round(Rounding::Kopeck)
}

/// The loss on a warehouse defect within the norms is in the cost of the month's output.
fn defect_in_cost(division: &str, product: &str, loss: Amount) -> Diagnostic {
    Diagnostic::from(Notice::new(
        ProductionNotice::DefectWarehouseInCost,
        format!(
            "{division}: втрати від браку «{product}», виявленого на складі, у межах норм {} включено до собівартості випуску місяця",
            money(loss)
        ),
    ))
}

/// The loss on a warehouse defect within the norms stays in the WIP of a division without output.
fn defect_in_wip(division: &str, product: &str, loss: Amount) -> Diagnostic {
    Diagnostic::from(Notice::new(
        ProductionNotice::DefectWarehouseWip,
        format!(
            "{division}: втрати від браку «{product}», виявленого на складі, у межах норм {} залишено в незавершеному виробництві — у місяці підрозділ не випускав цього продукту, тож вони увійдуть у собівартість випуску наступного місяця",
            money(loss)
        ),
    ))
}

/// The final defects of one product that the step values.
pub(super) struct ShopDefects<'d> {
    pub acts: Vec<&'d DefectActRec>,
    pub qty: Qty,
    /// The numbers of the acts, for the texts.
    numbers: String,
    /// Whether the division released the product in the month.
    has_output: bool,
}

impl<'d> ShopDefects<'d> {
    pub fn new(acts: Vec<&'d DefectActRec>, has_output: bool) -> Self {
        let numbers: Vec<_> = acts.iter().map(|act| act.number.as_str()).collect();
        ShopDefects {
            qty: acts.iter().map(|act| act.qty).sum(),
            numbers: numbers.join(", "),
            acts,
            has_output,
        }
    }
}

/// The value of the defects of a product.
pub(super) struct Valued {
    /// The actual cost of a unit; none when the acts keep the cost they were posted with.
    pub unit: Option<Exact>,
    /// The value of every act, in the order of [`ShopDefects::acts`].
    pub by_act: Vec<Amount>,
    pub total: Amount,
}

impl Valued {
    /// The cost the acts were posted with stays.
    fn as_posted(posted: impl Iterator<Item = Exact>) -> Self {
        let by_act: Vec<Amount> = posted.map(|cost| cost.round(Rounding::Kopeck)).collect();
        Valued {
            unit: None,
            total: by_act.iter().copied().sum(),
            by_act,
        }
    }

    /// The acts at the actual cost of a `unit`.
    fn at(unit: Exact, defective: &[Defective]) -> Result<Self> {
        let values = at_unit(unit, defective);
        let total = values.iter().sum::<Exact>().round(Rounding::Kopeck);
        Ok(Valued {
            unit: Some(unit),
            by_act: parts(total, &values)?,
            total,
        })
    }

    /// The value of an act of the product, if the step values it.
    fn of(&self, defects: &ShopDefects<'_>, act: &DefectActRec) -> Option<Exact> {
        let at = defects.acts.iter().position(|valued| valued.id == act.id)?;
        self.by_act.get(at).map(|value| value.exact())
    }
}

impl Division<'_> {
    /// Brings the final defects of the shop to the actual cost and writes off 24 of the product
    /// (Інструкція № 291, рахунок 24 «Брак у виробництві»; НП(С)БО 16 п. 11).
    ///
    /// The defective units share the actual cost of the month with the good output:
    /// `V = (Pool − WIP) × q_defect / (q_output + q_defect)`, by articles in proportion to their
    /// actual cost; an act does not fall below the waste, the recovery and the claim that it already
    /// credits to 24 ([`crate::domain::defects`]). Without output the defect takes all of
    /// `Pool − WIP` if a count of the WIP has separated what is left in production; without such a
    /// count the costs stay in the WIP and the defect is not valued. The entry is Дт 24 [division,
    /// product] Кт 23 [article, division, product] for the difference from the planned cost that the
    /// acts posted. The balance of 24 less the waste, the recoveries and the claims is written off
    /// as in step 33: within the norms to 23 [Втрати від браку], where it joins the actual cost of
    /// the output (or stays in the WIP of the product without output), above them to the cost of
    /// sales (Дт 901 / 903).
    pub(super) fn value_defects(
        &self,
        ctx: &ReadCtx<'_>,
        (chart, arts): (&Chart, &Articles),
        cost: &mut ProductCost,
        defects: &ShopDefects<'_>,
        out: &mut StepOutcome,
    ) -> Result<()> {
        // The losses within the norms put into the pool belong to the output, not to these defects.
        let losses = Some(arts.defects.to_string());
        // saturate: a product without such losses has none in the pool
        let assumed = (self.assumed.get(&cost.sub()).copied()).unwrap_or(Amount::ZERO);
        if !assumed.is_zero() {
            *cost.actual.entry(losses.clone()).or_default() -= assumed;
        }
        let valued = self.defects_at_actual_cost(cost, defects, out)?;
        self.notices_of_acts(ctx, cost, defects, &valued, out)?;
        let correction = self.book_defects(chart, cost, defects, &valued, out)?;
        if !assumed.is_zero() {
            *cost.actual.entry(losses).or_default() += assumed;
        }

        let Some(within_norms) =
            self.write_off_24((chart, arts), cost, defects, (&valued, correction), out)?
        else {
            return Ok(());
        };
        if !within_norms.is_zero() {
            let target = if defects.has_output {
                &mut cost.actual
            } else {
                &mut cost.wip
            };
            *target.entry(Some(arts.defects.to_string())).or_default() += within_norms;
        }
        Ok(())
    }

    /// The part of the actual cost of the month that the defective units take.
    fn defects_at_actual_cost(
        &self,
        cost: &mut ProductCost,
        defects: &ShopDefects<'_>,
        out: &mut StepOutcome,
    ) -> Result<Valued> {
        let ShopDefects {
            acts, qty, numbers, ..
        } = defects;
        let key = (self.d.clone(), cost.sub());
        let as_posted =
            || Valued::as_posted(acts.iter().map(|act| booked_cost(self.data, &key, act)));
        let total: Amount = cost.actual.values().copied().sum();
        // Without output the costs of the month are the WIP unless a count of the WIP has separated
        // what is left in production: only then the rest belongs to the defect.
        let counted =
            self.s.wip_method != WipMethod::None && self.data.wip_counts.contains_key(self.d);
        if !defects.has_output && !counted {
            for (article, amount) in std::mem::take(&mut cost.actual) {
                *cost.wip.entry(article).or_default() += amount;
            }
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ProductionNotice::DefectNoOutput, format!(
                        "{}: брак «{}» ({numbers}) не оцінено — у місяці немає випуску продукту, тож фактичну собівартість одиниці не визначити; витрати залишено в незавершеному виробництві",
                        self.name(),
                        cost.name
                    ))),
            );
            return Ok(as_posted());
        }
        if !total.is_positive() || !qty.is_positive() {
            if acts.iter().any(|act| act.at_closing()) {
                out.diagnostics.push(
                    Notice::new(
                        ProductionNotice::DefectNoCosts,
                        format!(
                            "{}: брак «{}» ({numbers}) оцінено нулем — у місяці немає фактичних витрат на продукт",
                            self.name(),
                            cost.name
                        ),
                    )
                    .cause("У місяці немає фактичних витрат на продукт підрозділу: перевірте підрозділ і продукт в акті про брак та у вимогах на матеріали")
                    .link(link_card_23(&self.data.org, self.data.period, self.d)?)
                    .into(),
                );
            }
            return Ok(as_posted());
        }

        // The defective units are among all the units of the month.
        let units = Exact::from(self.data.output_qty(self.d, &cost.id)) + Exact::from(*qty);
        let Some(unit) = total.exact().checked_div(units) else {
            return Ok(as_posted());
        };
        Valued::at(unit, &self.defective(&key, acts))
    }

    /// The units of the acts with what each act credits to 24.
    pub(super) fn defective(&self, key: &(Sub, Sub), acts: &[&DefectActRec]) -> Vec<Defective> {
        let credits = self.data.ledger.credit24.get(key);
        let of = |act: &&DefectActRec| Defective {
            qty: act.qty,
            reduced: credits
                .and_then(|by_act| by_act.get(&act.id))
                .copied()
                // saturate: an act without credits has none
                .unwrap_or(Amount::ZERO),
        };
        acts.iter().map(of).collect()
    }

    /// Moves the value of the defects from the costs of the product to 24, by articles, over the
    /// planned cost that the acts moved there. Returns what it moved.
    fn book_defects(
        &self,
        chart: &Chart,
        cost: &mut ProductCost,
        defects: &ShopDefects<'_>,
        valued: &Valued,
        out: &mut StepOutcome,
    ) -> Result<Amount> {
        let ShopDefects { qty, numbers, .. } = defects;
        let by_article = match valued.unit {
            Some(_) => cost.divide_by_articles(valued.total)?,
            None => cost.defects_planned.clone(),
        };
        let product = cost.sub();
        let defect_subs = sub_ids(&self.subs23(&None, &product))?;
        let mut moved = Amount::ZERO;
        let articles: BTreeSet<Sub> = (by_article.keys())
            .chain(cost.defects_planned.keys())
            .cloned()
            .collect();
        for article in articles {
            let of = |amounts: &ByArticle| {
                // saturate: an article that the value or the acts do not have adds nothing
                amounts.get(&article).copied().unwrap_or(Amount::ZERO)
            };
            let value = of(&by_article);
            if !value.is_zero() {
                *cost.actual.entry(article.clone()).or_default() -= value;
            }
            let correction = value - of(&cost.defects_planned);
            if correction.is_zero() {
                continue;
            }
            moved += correction;
            out.movements.entry(
                GlEntry::between(
                    acc::PRODUCTION_DEFECTS.account(),
                    acc::PRODUCTION.account(),
                    correction,
                )
                .dr_by_kind(chart, defect_subs.clone())
                .cr_by_kind(chart, sub_ids(&self.subs23(&article, &product))?)
                .content(format!(
                    "Брак «{}» за фактичною собівартістю ({numbers})",
                    cost.name
                )),
            );
        }

        if let Some(unit) = valued.unit {
            // saturate: a unit cost beyond the range of a price shows as zero
            let price = unit.round(Rounding::Kopeck);
            out.diagnostics.push(Diagnostic::from(Notice::new(ProductionNotice::DefectValuedAtActual, format!(
                    "{}: брак «{}» {} од. ({numbers}) оцінено за фактичною собівартістю одиниці {} — {}",
                    self.name(),
                    cost.name,
                    format::qty(*qty),
                    money(price),
                    money(valued.total)
                ))));
        }
        Ok(moved)
    }

    /// Writes off the balance of 24 of the product with the `correction` of the value put on it, by
    /// the norms. Returns the loss within the norms, `None` if the balance cannot be written off.
    fn write_off_24(
        &self,
        (chart, arts): (&Chart, &Articles),
        cost: &ProductCost,
        defects: &ShopDefects<'_>,
        (valued, correction): (&Valued, Amount),
        out: &mut StepOutcome,
    ) -> Result<Option<Amount>> {
        let data = self.data;
        let key = (self.d.clone(), cost.sub());
        let cost_of = |act: &DefectActRec| {
            (valued.of(defects, act)).unwrap_or_else(|| booked_cost(data, &key, act))
        };
        // The defects from the warehouse and the repairs wait for the costing
        // ([`LevelStep::close_warehouse_defects`]).
        let apart = data.defects_from_warehouse(&key);
        let (balance, shares) = if apart {
            let shares = act_shares(data, &key, defects.acts.iter().copied(), cost_of);
            (own_loss(&shares), shares)
        } else {
            // saturate: a product without entries on 24 has no balance there
            let booked = data.ledger.bal24.get(&key).copied().unwrap_or(Amount::ZERO);
            let acts = data.defect_acts.get(&key).into_iter().flatten();
            // An act valued here brings its share of the valuation as its cost.
            let shares = act_shares(data, &key, acts, cost_of);
            (booked + correction, shares)
        };
        if balance.is_negative() {
            out.diagnostics.push(negative_balance(
                &data.org,
                data.period,
                self.name(),
                &cost.name,
                balance,
            )?);
            return Ok(None);
        }
        if balance.is_zero() {
            return Ok(None);
        }

        let loss = if apart {
            split_by_norm(balance, &shares, &RepairLoss::default())?
        } else {
            let titles = (self.name(), cost.name.as_str());
            split_with_repairs(data, (&key, titles), balance, &shares, out)?
        };
        if loss.has_negative_part() {
            out.diagnostics.push(act_exceeds(
                &data.org,
                data.period,
                self.name(),
                &cost.name,
            )?);
            return Ok(None);
        }
        write_off(
            chart,
            arts,
            data,
            DefectTarget {
                division: self.d,
                product: &key.1,
                name: &cost.name,
            },
            loss,
            &mut out.movements,
        )?;
        Ok(Some(loss.within_norm))
    }
}
