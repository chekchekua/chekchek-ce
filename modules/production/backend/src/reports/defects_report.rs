//! «Втрати від браку» (`production.defects_report`): every defect act of the period with the
//! product, the quantity, the cost of the defect (Дт 24), the returnable materials, the amounts
//! recovered from the culpable person and claimed from the supplier, and the net loss. By division
//! and product, the closing shows where the net losses went: to the cost of the product within the
//! norms (Дт 23) or to the cost of sales above them (Дт 901 / 903, НП(С)БО 16 п. 11). An act posted
//! without a planned cost shows its share of the valuation at the actual cost that the level step
//! of the closing made, and that step's write-off of 24. The costs of the repairs (a requisition on
//! 24) have their own rows, so the cost of the defects is the debit turnover of 24 without
//! the transfers within it.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::gl::StoredGlEntry;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::ColumnKey;
use module_sdk_ledger::typed::FieldSet;

use super::{RangeParams, name_of, org_range, read_params};
use crate::closing::step;
use crate::closing::{Articles, money};
use crate::documents::DEFECT_ACT;
use crate::documents::defect_act::{
    DefectActHeader, DefectKind, DefectSource, closing_correction, over_compensated, repaired_act,
};
use crate::domain::calc::Sub;
use crate::model::divisions;
use crate::queries::costs_by_element::{DefectCost, defect_costs, is_write_off};
use crate::rules::notices::ProductionNotice;
use module_sdk_ledger::acc;
use module_sdk_ledger::notice::Notice;

static NAME: ColumnKey<String> = ColumnKey::flow("name");
static KIND: ColumnKey<String> = ColumnKey::flow("kind");
static QTY: ColumnKey<Qty> = ColumnKey::flow("qty");
static COST: ColumnKey<Amount> = ColumnKey::flow("cost");
static WASTE: ColumnKey<Amount> = ColumnKey::flow("waste");
static RECOVERED: ColumnKey<Amount> = ColumnKey::flow("recovered");
static NET: ColumnKey<Amount> = ColumnKey::flow("net");
static TO23: ColumnKey<Amount> = ColumnKey::flow("to23");
static TO90: ColumnKey<Amount> = ColumnKey::flow("to90");

pub struct DefectsReport;

#[derive(Default, Clone, Copy)]
struct Sums {
    cost: Amount,
    waste: Amount,
    recovered: Amount,
    to23: Amount,
    to90: Amount,
}

impl Sums {
    fn add(&mut self, other: &Sums) {
        self.cost += other.cost;
        self.waste += other.waste;
        self.recovered += other.recovered;
        self.to23 += other.to23;
        self.to90 += other.to90;
    }

    fn net(&self) -> Amount {
        self.cost - self.waste - self.recovered
    }

    /// The loss of an act by its entries and by what the closing added to bring the defect to the
    /// actual cost.
    fn of_act(ctx: &ReadCtx<'_>, act: &Document) -> Result<Sums> {
        let defects = acc::PRODUCTION_DEFECTS.code();
        let mut sums = Sums::default();
        for entry in ctx.recorder_entries(&act.id)? {
            let g = &entry.entry;
            if g.dr.starts_with(defects) {
                sums.cost += g.amount;
            } else if g.cr.starts_with(defects) {
                if g.dr.starts_with(acc::DAMAGES_RECEIVABLE.code())
                    || g.dr.starts_with(acc::CLAIMS.code())
                {
                    sums.recovered += g.amount;
                } else {
                    sums.waste += g.amount;
                }
            }
        }
        sums.cost += closing_correction(ctx, act)?;
        Ok(sums)
    }
}

/// The acts of a division and a product with their sums.
#[derive(Default)]
struct Group {
    sums: Sums,
    acts: Vec<ReportRow>,
    has_fixable: bool,
    /// The costs on 24 by the other documents: the repairs.
    repairs: Vec<(Id, Amount)>,
}

impl Group {
    fn add_repair(&mut self, recorder: Id, amount: Amount) {
        self.sums.cost += amount;
        match self.repairs.iter_mut().find(|(id, _)| *id == recorder) {
            Some((_, sum)) => *sum += amount,
            None => self.repairs.push((recorder, amount)),
        }
    }
}

/// The acts of the period by division and product.
type Groups = BTreeMap<(Sub, Sub), Group>;

fn acts_of(ctx: &ReadCtx<'_>, org: Id, from: Date, to: Date) -> Result<Vec<Document>> {
    let mut acts = ctx.all_documents(&DocFilter {
        org: Some(org),
        types: Some(vec![DEFECT_ACT.into()]),
        from: Some(from),
        to: Some(to),
        status: Some(DocStatus::Posted),
        ascending: true,
        ..Default::default()
    })?;
    acts.retain(|act| !act.deletion_mark);
    Ok(acts)
}

/// Adds the acts to their groups. Returns the acts.
fn add_acts(
    ctx: &ReadCtx<'_>,
    org: Id,
    from: Date,
    to: Date,
    groups: &mut Groups,
) -> Result<BTreeSet<Id>> {
    let mut ids = BTreeSet::new();
    for act in acts_of(ctx, org, from, to)? {
        ids.insert(act.id);
        let sums = Sums::of_act(ctx, &act)?;
        let header = DefectActHeader::read_draft(&act.header).strict()?;
        let title = ctx
            .document_title(&act.id)?
            .unwrap_or_else(|| act.number.clone());
        let row = ReportRow::new(1)
            .put(&NAME, &title)
            .put(&KIND, &kind_of(&header))
            // saturate: a blank quantity shows zero
            .put(&QTY, &header.qty.unwrap_or(Qty::ZERO))
            .put(&COST, &sums.cost)
            .put(&WASTE, &sums.waste)
            .put(&RECOVERED, &sums.recovered)
            .put(&NET, &sums.net())
            .drill(&NAME, Drill::document(act.id));
        let key = (
            header.division.map(|i| i.to_string()),
            header.product.map(|i| i.to_string()),
        );
        let group = groups.entry(key).or_default();
        group.sums.add(&sums);
        group.acts.push(row);
        group.has_fixable |= header.defect_kind == Some(DefectKind::Fixable);
    }
    Ok(ids)
}

/// The cost a debit of 24 brings to its product. A transfer within 24 (Дт 24 Кт 24) takes it from the
/// other one.
fn costs_of(entry: &StoredGlEntry) -> Vec<DefectCost> {
    let g = &entry.entry;
    let cost = |sub: &[Sub; 3], amount| DefectCost {
        recorder: entry.recorder_id,
        date: entry.moment.date,
        sub: sub.clone(),
        amount,
    };
    let mut costs = vec![cost(&g.dr_sub, g.amount)];
    if g.cr.starts_with(acc::PRODUCTION_DEFECTS.code()) {
        costs.push(cost(&g.cr_sub, -g.amount));
    }
    costs
}

/// The debits of 24 that no act made: the requisitions and the wages for the repairs, each on the
/// day of its document. The entry of the closing that brings a cost from the accounts of the
/// elements has the last day of the month, so the whole months of the period are read.
fn add_repairs(
    ctx: &ReadCtx<'_>,
    (org, from, to): (Id, Date, Date),
    acts: &BTreeSet<Id>,
    groups: &mut Groups,
) -> Result<()> {
    let debits = ctx.gl_entries(&EntryQuery {
        org: Some(org),
        from: Some(Period::of(from).first_day()),
        to: Some(Period::of(to).last_day()),
        dr: Some(acc::PRODUCTION_DEFECTS.to_string()),
        ..Default::default()
    })?;
    let mut costs = Vec::new();
    // The months whose closing brought costs from the accounts of the elements.
    let mut by_element = BTreeSet::new();
    for entry in debits {
        let g = &entry.entry;
        // The valuation of a defect by the closing (Дт 24 Кт 23 of one product) is in the cost of the
        // acts.
        let valuation = entry.source.starts_with("production.level_") && g.dr_sub[1] == g.cr_sub[2];
        if acts.contains(&entry.recorder_id) || valuation {
            continue;
        }
        if is_write_off(&entry) {
            by_element.insert(Period::of(entry.moment.date));
            continue;
        }
        costs.extend(costs_of(&entry));
    }
    for month in by_element {
        costs.extend(defect_costs(ctx, org, month)?);
    }
    costs.retain(|cost| (from..=to).contains(&cost.date));
    for cost in costs {
        let [division, product, _] = cost.sub;
        let group = groups.entry((division, product)).or_default();
        group.add_repair(cost.recorder, cost.amount);
    }
    Ok(())
}

/// The row of a document that debited 24 besides the acts.
fn repair_row(ctx: &ReadCtx<'_>, group: &Group, (id, amount): (Id, Amount)) -> Result<ReportRow> {
    let act = match ctx.document_opt(&id)? {
        Some(doc) => repaired_act(ctx, &doc)?,
        None => None,
    };
    let kind = match act {
        Some(act) => format!("витрати на виправлення за актом {}", act.number),
        None if group.has_fixable => "витрати на виправлення".to_string(),
        None => "витрати без акта про виправний брак".to_string(),
    };

    let title = match ctx.document_title(&id)? {
        Some(title) => title,
        None => "Документ".to_string(),
    };
    Ok(ReportRow::new(1)
        .put(&NAME, &title)
        .put(&KIND, &kind)
        .put(&COST, &amount)
        .put(&NET, &amount)
        .drill(&NAME, Drill::document(id)))
}

/// «невиправний, понад норми»; the defect that the buyer found is external (Інструкція № 291,
/// рахунок 24).
fn kind_of(header: &<DefectActHeader as FieldSet>::Draft) -> String {
    let kind = match header.defect_kind {
        Some(DefectKind::Final) => "невиправний",
        Some(DefectKind::Fixable) | None => "виправний",
    };
    let norm = if header.within_norm == Some(true) {
        "у межах норм"
    } else {
        "понад норми"
    };
    match header.source {
        Some(DefectSource::Customer) => format!("{kind}, {norm}, зовнішній (виявлено покупцем)"),
        Some(DefectSource::Production | DefectSource::Warehouse) | None => {
            format!("{kind}, {norm}")
        }
    }
}

/// The acts that withheld more than the damage at the actual cost: the report shows their defect at
/// what they took off, so the notice names the damage.
fn over_compensated_acts(ctx: &ReadCtx<'_>, org: Id, from: Date, to: Date) -> Result<Vec<Notice>> {
    let losses = Articles::load(ctx)?.defects;
    let mut notices = Vec::new();
    for act in acts_of(ctx, org, from, to)? {
        let Some((actual, excess)) = over_compensated(ctx, &act, &losses)? else {
            continue;
        };
        notices.push(
            Notice::new(
                ProductionNotice::DefectOverCompensated,
                format!(
                    "Акт про брак {}: за фактичною собівартістю брак коштує {}, а відходи, утримання й претензії за актом більші на {}. У звіті брак показано на рівні цих сум",
                    act.number,
                    money(actual),
                    money(excess)
                ),
            )
            .link(Link::Document { id: act.id }),
        );
    }
    Ok(notices)
}

/// Where the closing wrote the losses off to: step 33, or a level step for the defects valued at
/// the actual cost.
fn add_write_offs(
    ctx: &ReadCtx<'_>,
    org: Id,
    from: Date,
    to: Date,
    groups: &mut Groups,
) -> Result<()> {
    let credits = ctx.gl_entries(&EntryQuery {
        org: Some(org),
        from: Some(from),
        to: Some(to),
        cr: Some(acc::PRODUCTION_DEFECTS.to_string()),
        ..Default::default()
    })?;
    for entry in credits {
        if entry.source != step::DEFECTS && !entry.source.starts_with("production.level_") {
            continue;
        }
        let g = &entry.entry;
        let key = (g.cr_sub[0].clone(), g.cr_sub[1].clone());
        let sums = &mut groups.entry(key).or_default().sums;
        if g.dr.starts_with(acc::PRODUCTION.code()) {
            sums.to23 += g.amount;
        } else {
            sums.to90 += g.amount;
        }
    }
    Ok(())
}

impl Report for DefectsReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of("production.defects_report", "Втрати від браку")
            .params(RangeParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let (org, from, to) = org_range(&read_params(params)?)?;
        let mut groups = Groups::new();
        let acts = add_acts(ctx, org, from, to, &mut groups)?;
        add_repairs(ctx, (org, from, to), &acts, &mut groups)?;
        add_write_offs(ctx, org, from, to, &mut groups)?;
        let notices = over_compensated_acts(ctx, org, from, to)?;

        let names = ctx.names();
        let mut r = ReportResult::new(
            "Втрати від браку",
            module_sdk_ledger::report::period_subtitle(from, to),
            vec![
                NAME.column("Підрозділ · продукт / акт"),
                KIND.column("Вид браку"),
                QTY.column("Кількість"),
                COST.column("Вартість браку"),
                WASTE.column("Відходи"),
                RECOVERED.column("Утримання і претензії"),
                NET.column("Чисті втрати"),
                TO23.column("Віднесено на собівартість продукту (23)"),
                TO90.column("Віднесено на собівартість реалізації (901/903)"),
            ],
        );
        r.notices(notices);
        let mut total = Sums::default();
        for ((division, product), group) in groups {
            let sums = &group.sums;
            let title = format!(
                "{} · {}",
                name_of(&names, &division, divisions::NO_DIVISION),
                name_of(&names, &product, "")
            );
            let mut row = ReportRow::new(0)
                .style(RowStyle::Group)
                .put(&NAME, &title)
                .put(&COST, &sums.cost)
                .put(&WASTE, &sums.waste)
                .put(&RECOVERED, &sums.recovered)
                .put(&NET, &sums.net())
                .put(&TO23, &sums.to23)
                .put(&TO90, &sums.to90);
            total.add(sums);
            for repair in &group.repairs {
                row = row.child(repair_row(ctx, &group, *repair)?);
            }
            for act in group.acts {
                row = row.child(act);
            }
            r.rows.push(row);
        }
        r.totals.put(COST.key(), total.cost);
        r.totals.put(WASTE.key(), total.waste);
        r.totals.put(RECOVERED.key(), total.recovered);
        r.totals.put(NET.key(), total.net());
        r.totals.put(TO23.key(), total.to23);
        r.totals.put(TO90.key(), total.to90);
        Ok(r)
    }
}
