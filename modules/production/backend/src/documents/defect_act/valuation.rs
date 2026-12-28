//! The valuation of a final shop defect by the closing: the level step brings it to the actual cost
//! (Дт 24 Кт 23 over the planned cost that the act posted), and the print form and the report
//! «Втрати від браку» read the share of each act here.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, RegisterRecord};

use super::{DEFECT_ACT, DefectActHeader, DefectKind, DefectSource};
use crate::domain::calc::Sub;
use crate::domain::defects::{Defective, of_total, parts};
use crate::registers::{AuxRecord, CalcRecord, OutputRecord, ReleaseKind};

/// The amounts by costing article (the id of the expense item, blank without one).
type ByArticle = BTreeMap<String, Amount>;

/// A posted final defect of the shop as the valuation reads it.
struct ShopDefect {
    act: Id,
    units: Defective,
    /// The planned cost that the act moved to 24.
    posted: ByArticle,
}

impl ShopDefect {
    /// None for a draft, a fixable defect, and a defect taken from the stock at its cost.
    fn read(ctx: &ReadCtx<'_>, act: &Document) -> Result<Option<ShopDefect>> {
        if act.status != DocStatus::Posted || act.doc_type != DEFECT_ACT || act.deletion_mark {
            return Ok(None);
        }
        let h = DefectActHeader::read_draft(&act.header).strict()?;
        if h.defect_kind != Some(DefectKind::Final) || from_stock(&h) {
            return Ok(None);
        }
        let (mut posted, mut reduced) = (ByArticle::new(), Amount::ZERO);
        for entry in ctx.recorder_entries(&act.id)? {
            let g = &entry.entry;
            if g.dr.starts_with(acc::PRODUCTION_DEFECTS.code()) {
                *posted.entry(article_of(g)).or_default() += g.amount;
            } else if g.cr.starts_with(acc::PRODUCTION_DEFECTS.code()) {
                reduced += g.amount;
            }
        }
        posted.retain(|_, amount| !amount.is_zero());
        Ok(Some(ShopDefect {
            act: act.id,
            units: Defective {
                // saturate: a blank quantity has zero weight
                qty: h.qty.unwrap_or(Qty::ZERO),
                reduced,
            },
            posted,
        }))
    }
}

fn from_stock(h: &<DefectActHeader as FieldSet>::Draft) -> bool {
    h.source.is_some_and(DefectSource::from_stock)
}

/// The costing article on 23 of a valuation.
fn article_of(entry: &GlEntry) -> String {
    // saturate: an entry without a subconto gets a separate key
    entry.cr_sub[0].clone().unwrap_or_default()
}

/// Whether a posted act is waiting for (or has got) the closing's valuation in full: a final shop
/// defect without its own debits to 24 (the product had no planned cost when the act was posted).
pub(crate) fn valued_by_closing(ctx: &ReadCtx<'_>, act: &Document) -> Result<bool> {
    Ok(ShopDefect::read(ctx, act)?.is_some_and(|defect| defect.posted.is_empty()))
}

/// The defects of a (division, product) that the level step of the month valued together.
struct Valuation {
    org: Id,
    period: Period,
    division: Sub,
    product: Sub,
    defects: Vec<ShopDefect>,
    /// The actual cost of all the defects.
    actual: ByArticle,
    /// Whether the step corrected the planned cost of the acts.
    corrected: bool,
}

impl Valuation {
    /// The valuation that has the act.
    fn of(ctx: &ReadCtx<'_>, act: &Document) -> Result<Valuation> {
        let period = Period::of(act.date);
        let (division, product) = pair(act)?;
        let mut actual = ByArticle::new();
        for e in ctx.gl_entries(&EntryQuery {
            org: Some(act.org),
            from: Some(period.first_day()),
            to: Some(period.last_day()),
            dr: Some(acc::PRODUCTION_DEFECTS.to_string()),
            cr: Some(acc::PRODUCTION.to_string()),
            ..Default::default()
        })? {
            let g = &e.entry;
            if e.source.starts_with("production.level_")
                && g.dr_sub[0] == division
                && g.dr_sub[1] == product
            {
                *actual.entry(article_of(g)).or_default() += g.amount;
            }
        }
        let corrected = !actual.is_empty();

        // The acts sharing the valuation, in a stable order.
        let mut defects = Vec::new();
        for d in ctx.all_documents(&DocFilter {
            org: Some(act.org),
            types: Some(vec![DEFECT_ACT.into()]),
            from: Some(period.first_day()),
            to: Some(period.last_day()),
            status: Some(DocStatus::Posted),
            ascending: true,
            ..Default::default()
        })? {
            if d.deletion_mark || pair(&d)? != (division.clone(), product.clone()) {
                continue;
            }
            defects.extend(ShopDefect::read(ctx, &d)?);
        }
        for (article, amount) in defects.iter().flat_map(|defect| &defect.posted) {
            *actual.entry(article.clone()).or_default() += *amount;
        }
        Ok(Valuation {
            org: act.org,
            period,
            division,
            product,
            defects,
            actual,
            corrected,
        })
    }

    fn total(&self) -> Amount {
        self.actual.values().copied().sum()
    }

    /// The weights of the acts in the total.
    fn weights(&self) -> Vec<Exact> {
        let units: Vec<Defective> = self.defects.iter().map(|defect| defect.units).collect();
        of_total(self.total(), &units)
    }

    /// The cost of the defect of `act` after the closing.
    fn value(&self, defect: &ShopDefect) -> Result<Amount> {
        let at = self.defects.iter().position(|d| d.act == defect.act);
        let (Some(at), true) = (at, self.corrected) else {
            return Ok(defect.posted.values().copied().sum());
        };
        let values = parts(self.total(), &self.weights())?;
        // saturate: the parts are as many as the acts
        Ok(values.get(at).copied().unwrap_or(Amount::ZERO))
    }

    /// The actual cost of the defect of `act`, by article.
    fn share(&self, act: &Id) -> Result<Vec<(String, Amount)>> {
        let Some(at) = self.defects.iter().position(|defect| defect.act == *act) else {
            return Ok(Vec::new());
        };
        let values = self.weights();
        let mut out = Vec::new();
        for (article, amount) in &self.actual {
            if let Some(part) = parts(*amount, &values)?.get(at) {
                out.push((article.clone(), *part));
            }
        }
        Ok(out)
    }

    /// The actual cost of a unit of the month: the costs of the output and of the defects over all
    /// their units. None before the closing.
    fn unit(&self, ctx: &ReadCtx<'_>, losses: &Id) -> Result<Option<Exact>> {
        let ours =
            |division: Sub, product: Sub| division == self.division && product == self.product;
        let mut cost = self.total().exact();
        let mut closed = false;
        for m in self.movements(ctx, CalcRecord::CODE)? {
            let r = CalcRecord::from_reg_row(&m.row)?;
            let of_losses = r.article.is_some_and(|article| article.id() == *losses);
            if ours(text(r.division), text(r.product)) && !of_losses {
                cost += r.actual.exact();
                closed = true;
            }
        }
        if !closed {
            return Ok(None);
        }
        let mut units: Exact = (self.defects.iter())
            .map(|defect| Exact::from(defect.units.qty))
            .sum();
        for m in self.movements(ctx, OutputRecord::CODE)? {
            let r = OutputRecord::from_reg_row(&m.row)?;
            if ours(text(r.division), text(r.item)) && r.kind != Some(ReleaseKind::ByProduct) {
                units += Exact::from(if m.sign < 0 { -r.qty } else { r.qty });
            }
        }
        for m in self.movements(ctx, AuxRecord::CODE)? {
            let r = AuxRecord::from_movement(&m)?;
            if ours(text(r.aux_division), text(r.service)) {
                units += Exact::from(r.qty);
            }
        }
        Ok(cost.checked_div(units))
    }

    fn movements(&self, ctx: &ReadCtx<'_>, register: &str) -> Result<Vec<StoredMovement>> {
        ctx.movements(
            &MovementQuery::new(register, self.org)
                .after(MomentBound::start_of_day(self.period.first_day()))
                .through(MomentBound::end_of_day(self.period.last_day())),
        )
    }
}

/// The division and the product of an act.
fn pair(act: &Document) -> Result<(Sub, Sub)> {
    let h = DefectActHeader::read_draft(&act.header).strict()?;
    Ok((text(h.division), text(h.product)))
}

fn text<T: std::fmt::Display>(id: Option<T>) -> Sub {
    id.map(|id| id.to_string())
}

/// The cost of a defect valued by the closing, by costing article (the id of the expense item). The
/// month's level step values the acts of a (division, product) together (Дт 24 Кт 23), and every act
/// takes its share by quantity. Empty for an act posted with its cost, and before the closing.
pub(crate) fn closing_valuation(
    ctx: &ReadCtx<'_>,
    act: &Document,
) -> Result<Vec<(String, Amount)>> {
    if !valued_by_closing(ctx, act)? {
        return Ok(Vec::new());
    }
    Valuation::of(ctx, act)?.share(&act.id)
}

/// What the closing added to the cost that the act posted, to bring it to the actual cost.
pub(crate) fn closing_correction(ctx: &ReadCtx<'_>, act: &Document) -> Result<Amount> {
    let Some(defect) = ShopDefect::read(ctx, act)? else {
        return Ok(Amount::ZERO);
    };
    let value = Valuation::of(ctx, act)?.value(&defect)?;
    Ok(value - defect.posted.values().copied().sum())
}

/// How much more than the actual cost of the defect the act took off its loss, when the closing
/// valued the act at what it took off: the actual cost of the defect and the excess. `losses` is the
/// article of the losses from defects.
pub(crate) fn over_compensated(
    ctx: &ReadCtx<'_>,
    act: &Document,
    losses: &Id,
) -> Result<Option<(Amount, Amount)>> {
    let Some(defect) = ShopDefect::read(ctx, act)? else {
        return Ok(None);
    };
    if defect.units.reduced.is_zero() {
        return Ok(None);
    }
    let valuation = Valuation::of(ctx, act)?;
    if valuation.value(&defect)? != defect.units.reduced {
        return Ok(None);
    }
    let units = Exact::from(defect.units.qty);
    Ok(valuation.unit(ctx, losses)?.and_then(|unit| {
        let actual = (unit * units).round(Rounding::Kopeck);
        let excess = defect.units.reduced - actual;
        excess.is_positive().then_some((actual, excess))
    }))
}
