//! What the norm of «Витрати матеріалів проти норм» is counted for: the products started in the
//! period, that is, the output plus the work in progress at the end of the period less the work in
//! progress at its start. The quantities in progress are those of the counts
//! (`production.wip_count`), whose last one of the month the closing takes too; a count holds until
//! the division works again ([`WipOn`]). The materials of a
//! product in progress are taken in full, as if they were issued when it was started: a count keeps
//! the quantity and the completion of a product, not its materials.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::{Division, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref, RegisterRecord};

use super::{Made, Norms};
use crate::documents::defect_act::{DefectActHeader, DefectSource};
use crate::documents::wip_count::{ITEMS, WIP_COUNT, WipCountHeader};
use crate::documents::{AUX_SERVICE_REPORT, DEFECT_ACT};
use crate::domain::calc::{Sub, sub_ref};
use crate::model::catalogs::prod_bom::{self, Spec, scale};
use crate::model::divisions::{self, WipMethod};
use crate::model::policy::production_policy;
use crate::registers::{IssueRecord, OutputRecord};

/// The work in progress of the divisions on a date.
pub(super) struct WipOn {
    pub(super) date: Date,
    /// The last count of each division that still holds on the date.
    counts: BTreeMap<Sub, Count>,
    /// The divisions that must count their work in progress, but have no count that holds.
    uncounted: BTreeSet<Sub>,
}

/// The quantities in progress of a count.
struct Count {
    date: Date,
    products: BTreeMap<String, Qty>,
}

impl WipOn {
    /// The work in progress at the end of `date`. A count holds until the first work of the
    /// division after it, however long that takes: without work the quantity in progress, and the
    /// balance of 23, stay as they were. The last count of the month of `date` holds at its end
    /// whatever follows it, as in the closing. `since` is the first day whose work asks for a count.
    pub(super) fn read(ctx: &ReadCtx<'_>, org: Id, (since, date): (Date, Date)) -> Result<Self> {
        let month = Period::of(date);
        let mut counts = Count::last_ones(ctx, org, date)?;
        let from = counts
            .values()
            .map(|count| count.date)
            .chain([month.first_day()])
            .fold(since, Date::min);

        let mut uncounted = BTreeSet::new();
        for (key, work) in work_of(ctx, org, (from, date))? {
            let of_month = counts
                .get(&key)
                .filter(|count| Period::of(count.date) == month);
            let holds = match counts.get(&key) {
                Some(count) => {
                    work.last <= count.date || (of_month.is_some() && date == month.last_day())
                }
                None => false,
            };
            if holds {
                continue;
            }
            let settings = divisions::settings(ctx, &org, work.division, date)?;
            let must_count = settings.wip_method != WipMethod::None && work.last >= since;
            if of_month.is_some() || must_count {
                uncounted.insert(key.clone());
            }
            counts.remove(&key);
        }
        Ok(WipOn {
            date,
            counts,
            uncounted,
        })
    }

    /// The products in progress of the counts.
    pub(super) fn products(&self) -> impl Iterator<Item = (Made, Part)> {
        self.counts.iter().flat_map(|(division, count)| {
            count.products.iter().map(|(product, qty)| {
                let made = Made {
                    division: division.clone(),
                    product: product.clone(),
                };
                (made, Part::new(count.date, *qty))
            })
        })
    }

    pub(super) fn is_counted(&self, division: &Sub) -> bool {
        self.counts.contains_key(division)
    }

    /// The division values its work in progress, but has no count to value it by.
    pub(super) fn is_missing(&self, division: &Sub) -> bool {
        self.uncounted.contains(division)
    }
}

impl Count {
    /// The last count of each division up to `date`.
    fn last_ones(ctx: &ReadCtx<'_>, org: Id, date: Date) -> Result<BTreeMap<Sub, Count>> {
        let mut counts = BTreeMap::new();
        for doc in posted(ctx, org, WIP_COUNT, (None, date))? {
            let header = WipCountHeader::read_draft(&doc.header).strict()?;
            // Ascending order: the last count of the division wins.
            counts.insert(header.division.map(|id| id.to_string()), Count::of(&doc)?);
        }
        Ok(counts)
    }

    fn of(doc: &Document) -> Result<Self> {
        let mut products: BTreeMap<String, Qty> = BTreeMap::new();
        for row in doc.table_draft(ITEMS).strict()? {
            if let (Some(product), Some(qty)) = (row.product, row.qty) {
                // one row per stage: the product in progress is their sum
                *products.entry(product.to_string()).or_default() += qty;
            }
        }
        Ok(Count {
            date: doc.date,
            products,
        })
    }
}

/// The posted documents of a type in the order of their moments.
fn posted(
    ctx: &ReadCtx<'_>,
    org: Id,
    doc_type: &str,
    (from, to): (Option<Date>, Date),
) -> Result<Vec<Document>> {
    let mut docs = ctx.all_documents(&DocFilter {
        org: Some(org),
        types: Some(vec![doc_type.into()]),
        from,
        to: Some(to),
        status: Some(DocStatus::Posted),
        ascending: true,
        ..Default::default()
    })?;
    docs.retain(|doc| !doc.deletion_mark);
    Ok(docs)
}

/// The work of a division in some days: what changes the quantity of its products in progress.
struct Work {
    division: Option<Ref<Division>>,
    /// The last day with such a change.
    last: Date,
}

/// The work of the divisions in the days `from`–`to`: the issues and the output, the defects found
/// in the workshop (an act without a planned cost has no entries until the closing), and the
/// entries of the documents that take from 23 or bring stock to it (a return, a transfer, a manual
/// operation). The wages and services of 23 do not change the quantity, nor do the entries of the
/// closing.
fn work_of(ctx: &ReadCtx<'_>, org: Id, (from, to): (Date, Date)) -> Result<BTreeMap<Sub, Work>> {
    let days = Norms { ctx, org, from, to };
    let mut divisions = BTreeMap::new();
    let mut add = |division: Option<Ref<Division>>, date: Date| {
        let key = division.map(|id| id.to_string());
        let work = divisions.entry(key).or_insert(Work {
            division,
            last: date,
        });
        work.last = work.last.max(date);
    };

    for movement in days.movements(IssueRecord::CODE)? {
        let record = IssueRecord::from_reg_row(&movement.row)?;
        add(record.division, movement.moment.date);
    }
    for movement in days.movements(OutputRecord::CODE)? {
        let record = OutputRecord::from_reg_row(&movement.row)?;
        add(record.division, movement.moment.date);
    }
    for doc in posted(ctx, org, DEFECT_ACT, (Some(from), to))? {
        let header = DefectActHeader::read_draft(&doc.header).strict()?;
        if header.source == Some(DefectSource::Production) {
            add(header.division, doc.date);
        }
    }
    for (division, date) in moved_on_23(&days)? {
        add(division, date);
    }
    Ok(divisions)
}

/// The divisions and the dates of the entries of the documents that move products or materials
/// on 23. A service of an auxiliary division is work of that division, not of its consumer.
fn moved_on_23(days: &Norms<'_, '_>) -> Result<Vec<(Option<Ref<Division>>, Date)>> {
    let default_division = default_division(days.ctx, days.org, days.to)?;
    let production = acc::PRODUCTION.code();
    let entries = days.ctx.gl_entries(&EntryQuery {
        org: Some(days.org),
        from: Some(days.from),
        to: Some(days.to),
        account: Some(production.to_string()),
        sources: vec![
            MovementSource::PRIMARY.to_string(),
            module_sdk_ledger::stock::COSTING.to_string(),
        ],
        ..Default::default()
    })?;

    let services: BTreeSet<Id> = posted(
        days.ctx,
        days.org,
        AUX_SERVICE_REPORT,
        (Some(days.from), days.to),
    )?
    .iter()
    .map(|doc| doc.id)
    .collect();

    let mut moved = Vec::new();
    for entry in &entries {
        let g = &entry.entry;
        // class 2 of the chart: stock, production and defects
        let brings_stock = g.dr.starts_with(production)
            && g.cr.starts_with('2')
            && !services.contains(&entry.recorder_id);
        let takes = g.cr.starts_with(production);
        for (is_work, sub) in [(brings_stock, &g.dr_sub), (takes, &g.cr_sub)] {
            if is_work {
                let division = sub[1].clone().or_else(|| default_division.clone());
                moved.push((sub_ref(&division)?, entry.moment.date));
            }
        }
    }
    Ok(moved)
}

/// The division that stands in for a blank one on 23.
fn default_division(ctx: &ReadCtx<'_>, org: Id, date: Date) -> Result<Sub> {
    let policy = production_policy(ctx, &org, date)?;
    Ok(policy.default_division.map(|d| d.id().to_string()))
}

/// The products with a balance on 23 at the start of a period. A balance without a count (one of
/// the opening balances has only a sum) says that there is work in progress, but not how much.
pub(super) struct OnProduction(BTreeSet<(Sub, Sub)>);

impl OnProduction {
    pub(super) fn read(ctx: &ReadCtx<'_>, org: Id, from: Date) -> Result<Self> {
        let default_division = default_division(ctx, org, from)?;
        let mut balances: BTreeMap<(Sub, Sub), Amount> = BTreeMap::new();
        for row in ctx.account_balance(
            &org,
            &AccountQuery::new(acc::PRODUCTION.code()).by_subconto(3),
            MomentBound::start_of_day(from),
        )? {
            let [_, division, product] = &row.sub;
            let division = division.clone().or_else(|| default_division.clone());
            *balances.entry((division, product.clone())).or_default() += row.net();
        }

        balances.retain(|_, amount| amount.is_positive());
        Ok(OnProduction(balances.into_keys().collect()))
    }

    /// A balance of the product, or of its division without a product.
    pub(super) fn has(&self, made: &Made) -> bool {
        let of = |product: Sub| self.0.contains(&(made.division.clone(), product));
        of(Some(made.product.clone())) || of(None)
    }
}

/// A quantity of a product and the date whose specification it was made by.
#[derive(Clone, Copy)]
pub(super) struct Part {
    date: Date,
    qty: Qty,
}

impl Part {
    pub(super) fn new(date: Date, qty: Qty) -> Self {
        Part { date, qty }
    }
}

/// A product of the period: its output and its work in progress at both ends.
#[derive(Default)]
pub(super) struct Started {
    output: Vec<Part>,
    open: Option<Part>,
    close: Option<Part>,
}

impl Started {
    pub(super) fn add_output(&mut self, part: Part) {
        self.output.push(part);
    }

    pub(super) fn set_open(&mut self, part: Part) {
        self.open = Some(part);
    }

    pub(super) fn set_close(&mut self, part: Part) {
        self.close = Some(part);
    }

    /// No output and nothing in progress: only materials were issued.
    pub(super) fn is_empty(&self) -> bool {
        self.output.is_empty() && self.open.is_none() && self.close.is_none()
    }

    pub(super) fn output(&self) -> Qty {
        self.output.iter().map(|part| part.qty).sum()
    }

    pub(super) fn open(&self) -> Qty {
        in_progress(self.open)
    }

    pub(super) fn close(&self) -> Qty {
        in_progress(self.close)
    }

    /// The norm of each material for the output only: the change of the work in progress is not
    /// known.
    pub(super) fn norm_of_output(&self, specs: &[Spec], product: Ref<Item>) -> Norm {
        Norm::of(self.output.iter().copied(), specs, product)
    }

    /// The norm of each material for the parts its issues of the period went to: the products in
    /// progress at the start had theirs before it.
    pub(super) fn norm(&self, specs: &[Spec], product: Ref<Item>) -> Norm {
        let before = self.open.map(|part| Part::new(part.date, -part.qty));
        let parts = self.output.iter().copied().chain(self.close).chain(before);
        Norm::of(parts, specs, product)
    }
}

impl Norm {
    /// Every part by the specification in force on its date.
    fn of(parts: impl Iterator<Item = Part>, specs: &[Spec], product: Ref<Item>) -> Norm {
        // The quantities of a specification are summed first, so they are rounded once.
        let mut by_spec: BTreeMap<Id, (&Spec, Qty)> = BTreeMap::new();
        let mut norm = Norm::default();
        for part in parts {
            match prod_bom::in_force(specs, product, part.date) {
                Some(spec) => by_spec.entry(spec.id).or_insert((spec, Qty::ZERO)).1 += part.qty,
                None => norm.without_spec = true,
            }
        }

        for (spec, qty) in by_spec.into_values() {
            for material in &spec.materials {
                *norm.materials.entry(material.item.to_string()).or_default() +=
                    scale(material.qty, qty, spec.qty_base);
            }
        }
        norm
    }
}

fn in_progress(part: Option<Part>) -> Qty {
    part.iter().map(|part| part.qty).sum()
}

/// The norm of the materials of a product.
#[derive(Default)]
pub(super) struct Norm {
    pub(super) materials: BTreeMap<String, Qty>,
    /// A part of the product has no specification on its date.
    pub(super) without_spec: bool,
}

impl Norm {
    /// What the name of the product says about its specification.
    pub(super) fn remark(&self) -> &'static str {
        match (self.without_spec, self.materials.is_empty()) {
            (false, _) => "",
            (true, true) => " (немає специфікації)",
            (true, false) => " (на частину кількості немає специфікації)",
        }
    }
}
