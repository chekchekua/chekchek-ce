//! The month's data that the closing steps work with: the ledger of 23, 24 and 91 by subconto, the
//! output, the services of auxiliary divisions, the manual bases, the WIP counts and the settings
//! of the divisions.
//!
//! Balances at the start of the month come from the ledger as they are (earlier months are final).
//! The entries of the month exclude the given sources: the steps of this closing that run later and
//! whose movements from a previous closing are still stored (on a re-close a step sees its own old
//! movements until the orchestrator replaces them).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::analytics::object::{AnalyticObject, ClosingMode, cost_object_card};
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::{Division, ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::typed::{FieldSet, Kind, Ref, RegisterRecord};

use crate::documents;
use crate::documents::allocation_base_input::BasePurpose;
use crate::documents::defect_act::{
    DefectActHeader, DefectKind, DefectSource, RepairedAct, repaired_act,
};
use crate::documents::material_issue::{MATERIAL_ISSUE, MaterialIssueHeader, MaterialIssueTables};
use crate::documents::wip_count::WipCountHeader;
use crate::documents::{DEFECT_ACT, WIP_COUNT};
use crate::domain::calc::Sub;
use crate::model::articles::Behavior;
use crate::model::changed_rules::DEVELOPMENT_APART;
use crate::model::divisions::{self, DivisionSettings};
use crate::model::policy::{ProductionPolicy, production_policy};
use crate::queries::beyond_basic::BeyondBasic;
use crate::queries::costs_by_element::{defect_costs, is_write_off};
use crate::registers::{
    AuxRecord, BaseRecord, DeliveredObject, OutputRecord, OverheadRecord, ReleaseKind, ServedShop,
};
use module_sdk_ledger::{acc, acc::ChartAccount};

/// Position on 23: (division, product, article).
pub type Key23 = (Sub, Sub, Sub);

/// A consumer of an auxiliary division's services: the account that the service is debited to, with
/// its subconto.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Consumer {
    pub account: String,
    pub division: Sub,
    pub product: Sub,
    pub article: Sub,
    /// The object of capital investments (151–153).
    pub asset: Sub,
}

impl Consumer {
    /// The consumer in a record of the register.
    pub fn of_record(record: &AuxRecord) -> Consumer {
        Consumer {
            // saturate: a record without an account forms its own consumer, shown blank
            account: record.consumer_account.clone().unwrap_or_default(),
            division: record.consumer_division.map(|x| x.to_string()),
            product: record.consumer_product.map(|x| x.to_string()),
            article: record.expense_item.map(|x| x.to_string()),
            asset: record.asset.map(|x| x.to_string()),
        }
    }

    /// The consumer by the debit of the entry of a service.
    pub fn of_debit(chart: &Chart, entry: &GlEntry) -> Consumer {
        let account = chart.get(&entry.dr);
        let at = |kind: &str| -> Sub {
            account
                .and_then(|account| account.subconto_index(kind))
                .and_then(|i| sub(&entry.dr_sub[i]))
        };
        Consumer {
            account: entry.dr.to_string(),
            division: at(Division::CODE),
            product: at(Item::CODE),
            article: at(ExpenseItem::CODE),
            asset: at(FixedAsset::CODE),
        }
    }
}

/// An output movement of the month.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputRec {
    pub doc: Id,
    pub moment: Moment,
    /// The recorder of the movement (the output document at the moment of the movement): the
    /// provisional rows of a trial pass of the closing are booked on it.
    pub recorder: Recorder,
    pub division: Sub,
    pub item: String,
    pub warehouse: Option<Id>,
    pub kind: ReleaseKind,
    pub qty: Qty,
    pub planned: Amount,
    /// The cost object whose work the document hands over.
    pub object: Option<Id>,
}

/// A movement of an auxiliary division's services.
#[derive(Debug, Clone, PartialEq)]
pub struct AuxRec {
    pub doc: Id,
    pub division: Sub,
    pub service: String,
    pub consumer: Consumer,
    pub qty: Qty,
    pub planned: Amount,
}

/// A part of the overhead of a division that serves a workshop, given to a product of the workshop.
#[derive(Debug, Clone, PartialEq)]
pub struct ServedShare {
    pub shop: Sub,
    /// The serving division.
    pub division: Sub,
    pub article: Sub,
    pub behavior: Behavior,
    pub product: Sub,
    pub allocated: Amount,
    /// The base of the product that the part was given by.
    pub base: Amount,
}

impl ServedShare {
    fn of(movement: &StoredMovement) -> Result<Option<ServedShare>> {
        let Some(ServedShop(shop)) = movement.attr::<ServedShop>()? else {
            return Ok(None);
        };
        let record = OverheadRecord::from_reg_row(&movement.row)?;
        let Some(behavior) = record.behavior else {
            return Ok(None);
        };
        Ok(Some(ServedShare {
            shop: Some(shop.to_string()),
            division: record.division.map(|x| x.to_string()),
            article: record.article.map(|x| x.to_string()),
            behavior,
            product: record.product.map(|x| x.to_string()),
            allocated: record.allocated,
            base: record.base,
        }))
    }
}

/// A count of WIP: the last posted `production.wip_count` of a division in the month.
#[derive(Debug, Clone, PartialEq)]
pub struct WipCountRec {
    pub doc: Document,
}

/// The ledger of the month by subconto.
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    /// Balance of 23 at the end of the month.
    pub bal23: BTreeMap<Key23, Amount>,
    /// Balance of 23 at the start of the month.
    pub open23: BTreeMap<Key23, Amount>,
    /// The balance rows of 23 behind a `bal23` key: the sides as the entries have them (the division,
    /// none when the policy's default division stands in for it, the cost object, the set). The
    /// credits of the closing go back to these rows, so every row of 23 closes, not only the key.
    pub raw23: BTreeMap<Key23, BTreeMap<CarriedSide, Amount>>,
    /// Debits of 23 in the month by the cost object.
    pub debit23_objects: BTreeMap<Key23, BTreeMap<Option<Id>, Amount>>,
    /// The side with a cost object that a document debited, by the document and the key.
    object_of: BTreeMap<(Id, Key23), CarriedSide>,
    /// Debit turnover of 23 in the month, without the moves between the cost objects of a position.
    pub debit23: BTreeMap<Key23, Amount>,
    /// Credit turnover of 23 in the month, without the moves between the cost objects of a position.
    pub credit23: BTreeMap<Key23, Amount>,
    /// Credits of 23 in the month written by the level steps (corrections to the actual cost,
    /// services to their consumers, transfers of direct costs).
    pub closing_credit23: BTreeMap<Key23, Amount>,
    /// The allocation to its products of a division's direct costs that have no product (the labour
    /// costs by the piece-work orders and step A of the level closing: Дт 23 «продукт» Кт 23 «без
    /// продукту» of the same division and article), signed: `+` on the receiving product, `−` on the line without a product. The calculation
    /// shows it in a separate column, so a division's costs are not counted twice.
    pub transfer23: BTreeMap<Key23, Amount>,
    /// The labour costs that the closing step before the levels moved from the costs without a product
    /// to the products of the piece-work orders.
    pub labour23: Vec<MovedLabour>,
    /// Planned credits of 23 by output documents (products and semis to stock).
    pub output_credits: BTreeMap<Key23, BTreeMap<Id, Amount>>,
    /// Planned credits of 23 by the defect acts (Дт 24 Кт 23), by act.
    pub defect_credits: BTreeMap<Key23, BTreeMap<Id, Amount>>,
    /// Planned credits of 23 by the consumers of auxiliary services.
    pub aux_credits: BTreeMap<Key23, BTreeMap<Consumer, Amount>>,
    /// Balance of 91 at the end of the month: (division, article).
    pub bal91: BTreeMap<(Sub, Sub), Amount>,
    /// The balance rows of 91 behind a `bal91` key: the division as the entries have it (none when
    /// the policy's default division stands in for it) → the balance. The distribution credits 91
    /// by these rows as read, so every row of 91 closes, not only the key.
    pub raw91: BTreeMap<(Sub, Sub), BTreeMap<Sub, Amount>>,
    /// Balance of 24 at the end of the month: (division, product).
    pub bal24: BTreeMap<(Sub, Sub), Amount>,
    /// Debits of 24 in the month by the document behind them.
    pub debit24: BTreeMap<(Sub, Sub), BTreeMap<Id, Amount>>,
    /// The month's credits of 24 by recorder: the amounts by which a defect act reduces its loss,
    /// namely the recovery from the culprit, the claim to the supplier and the waste taken into
    /// stock (Інструкція № 291, рахунок 24).
    pub credit24: BTreeMap<(Sub, Sub), BTreeMap<Id, Amount>>,
    /// Entries of the month on 23 / 91 without a division.
    pub without_division: usize,
}

/// The prefix of the entry sources of the level steps.
const LEVEL_SOURCE: &str = "production.level_";
/// The source of the entries that a document posts itself.
pub(super) const PRIMARY_SOURCE: &str = "primary";

/// A balance row of 23: the side as the entry has it, an empty subconto being none.
fn row23(side: &CarriedSide) -> CarriedSide {
    side.with_sub(side.sub.each_ref().map(sub))
}

/// What tells the entries of the month apart.
struct EntriesOfMonth {
    chart: Chart,
    /// The documents that put products to stock.
    output_docs: BTreeSet<Id>,
    /// The documents that hand over the services of auxiliary divisions.
    aux_docs: BTreeSet<Id>,
}

impl EntriesOfMonth {
    fn under<K>(&self, code: &str, root: ChartAccount<K>) -> bool {
        !code.is_empty() && self.chart.is_under(code, root.code())
    }
}

/// Everything a closing step of production needs for a month.
pub struct MonthData {
    pub org: Id,
    pub period: Period,
    pub policy: ProductionPolicy,
    pub default_division: Sub,
    pub ledger: Ledger,
    pub outputs: Vec<OutputRec>,
    pub aux: Vec<AuxRec>,
    /// Manual bases: (division, product, purpose) → value.
    pub bases: BTreeMap<(Sub, Sub, BasePurpose), Exact>,
    pub wip_counts: BTreeMap<Sub, WipCountRec>,
    /// The month's defect acts by (division, product), ordered by date.
    pub defect_acts: BTreeMap<(Sub, Sub), Vec<DefectActRec>>,
    /// The acts that the documents of the month on 24 name, by the document.
    repaired: BTreeMap<Id, RepairedAct>,
    /// The materials marked «понад норму» in the requisitions of the month: their cost by the
    /// entries of the requisitions, by the position on 23 they were issued to and by its side when
    /// the requisition names a cost object.
    above_norm: BTreeMap<Key23, BTreeMap<Option<CarriedSide>, Amount>>,
    /// The overhead that the serving divisions gave to the products of their workshops.
    pub served: Vec<ServedShare>,
    settings: BTreeMap<Sub, DivisionSettings>,
    /// The wages of the month that the base «Основна заробітна плата» does not take.
    pub beyond_basic: BeyondBasic,
    /// The objects of the mode «Капіталізується» with costs on 23: their costs become an asset, not
    /// the cost of products ([`DEVELOPMENT_APART`]).
    development: BTreeSet<Id>,
}

/// Where the value of the defect of an act comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefectValue {
    /// A defect that is repaired: 24 collects the costs of the repair.
    Repair,
    /// A final defect found in the shop that the act posted without a valuation (the product had no
    /// planned cost): the closing values it at the month's actual unit cost (Інструкція № 291,
    /// рахунок 24).
    AtClosing,
    /// A final defect found in the shop that the act valued at the planned cost: the closing brings
    /// it to the actual cost together with the output.
    AtPlan,
    /// A final defect of finished goods found in the warehouse: the act took its cost from stock
    /// (Дт 24 Кт 26 / 25 by the costing), so a batch corrected by this closing revalues it only
    /// after the product's level step.
    FromWarehouse,
}

/// An entry of the labour costs between the positions of 23.
#[derive(Debug, Clone)]
pub struct MovedLabour {
    pub from: CarriedSide,
    pub to: CarriedSide,
    pub amount: Amount,
}

/// A posted defect act of the month as the closing sees it.
#[derive(Debug, Clone)]
pub struct DefectActRec {
    pub id: Id,
    pub number: String,
    /// «У межах норм»: the loss goes to the cost of the product, otherwise to the cost of sales.
    pub within: bool,
    pub qty: Qty,
    pub value: DefectValue,
    /// What the act withheld from the culprit.
    pub withheld: Amount,
    /// What the act claims from the supplier.
    pub claimed: Option<Amount>,
    /// The moment of the act.
    pub moment: Moment,
    /// The act as the recorder of the provisional rows of a trial pass of the closing.
    pub recorder: Recorder,
}

impl DefectActRec {
    /// What the act recovers from the culprit and from the supplier.
    pub fn recovered(&self) -> Amount {
        self.withheld + self.claimed.into_iter().sum()
    }

    pub fn at_closing(&self) -> bool {
        self.value == DefectValue::AtClosing
    }

    pub fn from_warehouse(&self) -> bool {
        self.value == DefectValue::FromWarehouse
    }
}

/// The costs of repairing the defects of a product in the month.
#[derive(Debug, Clone, Default)]
pub struct Repairs {
    /// The costs of the documents that name the act.
    pub named: Vec<(RepairedAct, Amount)>,
    /// The costs of the documents that name none.
    pub unnamed: Amount,
}

fn sub(v: &Option<String>) -> Sub {
    v.as_ref().filter(|s| !s.is_empty()).cloned()
}

impl MonthData {
    /// Loads the month, leaving the entries of `exclude_sources` of the month out.
    pub fn load(
        ctx: &ReadCtx<'_>,
        org: &Id,
        period: Period,
        exclude_sources: &[&str],
    ) -> Result<Self> {
        let policy = production_policy(ctx, org, period.last_day())?;
        let default_division = policy.default_division.map(|d| d.id().to_string());
        let mut data = MonthData {
            org: *org,
            period,
            policy,
            default_division,
            ledger: Ledger::default(),
            outputs: Vec::new(),
            aux: Vec::new(),
            bases: BTreeMap::new(),
            wip_counts: BTreeMap::new(),
            defect_acts: BTreeMap::new(),
            repaired: BTreeMap::new(),
            above_norm: BTreeMap::new(),
            served: Vec::new(),
            settings: BTreeMap::new(),
            beyond_basic: BeyondBasic::default(),
            development: BTreeSet::new(),
        };
        data.load_registers(ctx)?;
        data.load_served(ctx, exclude_sources)?;
        data.load_ledger(ctx, exclude_sources)?;
        data.load_development(ctx)?;
        data.load_documents(ctx)?;
        data.load_repaired(ctx)?;
        data.load_above_norm(ctx)?;

        let mut divisions: BTreeSet<Sub> = BTreeSet::new();
        divisions.extend(data.ledger.bal23.keys().map(|k| k.0.clone()));
        divisions.extend(data.ledger.debit23.keys().map(|k| k.0.clone()));
        divisions.extend(data.ledger.bal91.keys().map(|k| k.0.clone()));
        divisions.extend(data.ledger.bal24.keys().map(|k| k.0.clone()));
        divisions.extend(data.defect_acts.keys().map(|k| k.0.clone()));
        divisions.extend(data.outputs.iter().map(|o| o.division.clone()));
        divisions.extend(data.aux.iter().map(|a| a.division.clone()));
        divisions.extend(data.aux.iter().map(|a| a.consumer.division.clone()));
        for d in divisions {
            data.ensure_settings(ctx, &d)?;
        }
        // A workshop that stood idle has no entries, but bears its part of the fixed overhead of
        // the division that serves it.
        let served: BTreeSet<Sub> = data
            .settings
            .values()
            .flat_map(|s| s.serves.iter().map(|w| Some(w.division.id().to_string())))
            .collect();
        for d in served {
            data.ensure_settings(ctx, &d)?;
        }
        data.beyond_basic = BeyondBasic::load(ctx, &data)?;
        Ok(data)
    }

    /// The division of an entry: its subconto, or the default division of the policy.
    pub fn division(&self, v: &Option<String>) -> Sub {
        sub(v).or_else(|| self.default_division.clone())
    }

    fn ensure_settings(&mut self, ctx: &ReadCtx<'_>, d: &Sub) -> Result<()> {
        if self.settings.contains_key(d) {
            return Ok(());
        }
        let s = divisions::settings(
            ctx,
            &self.org,
            crate::domain::calc::sub_ref(d)?,
            self.period.last_day(),
        )?;
        self.settings.insert(d.clone(), s);
        Ok(())
    }

    /// Settings of a division of the month (defaults for an unknown one).
    pub fn settings(&self, d: &Sub) -> Result<DivisionSettings> {
        if let Some(s) = self.settings.get(d) {
            return Ok(s.clone());
        }
        Ok(DivisionSettings::defaults(
            module_sdk_ledger::stored_id(d.as_deref(), "аналітика «Підрозділ» проводки")?,
            d.clone()
                .unwrap_or_else(|| divisions::NO_DIVISION.to_string()),
            divisions::DivisionKind::Main,
        ))
    }

    /// Divisions of a closing level, in the order of their names.
    pub fn divisions_of_level(&self, level: u8) -> Vec<Sub> {
        let mut v: Vec<(String, &Sub)> = self
            .settings
            .iter()
            .filter(|(_, s)| s.closing_level == level)
            .map(|(d, s)| (module_sdk_ledger::catalog::uk_sort_key(&s.name), d))
            .collect();
        v.sort();
        v.into_iter().map(|(_, d)| d.clone()).collect()
    }

    /// The materials above the norms by the position on 23 and its side ([`MonthData::above_norm`]).
    pub fn above_norm(&self) -> impl Iterator<Item = (&Key23, Option<&CarriedSide>, Amount)> {
        (self.above_norm.iter()).flat_map(|(key, by_side)| {
            (by_side.iter()).map(move |(side, amount)| (key, side.as_ref(), *amount))
        })
    }

    /// Every division of the month with its settings.
    pub fn all_settings(&self) -> impl Iterator<Item = (&Sub, &DivisionSettings)> {
        self.settings.iter()
    }

    fn movements(&self, ctx: &ReadCtx<'_>, register: &str) -> Result<Vec<StoredMovement>> {
        ctx.movements(
            &MovementQuery::new(register, self.org)
                .after(MomentBound::start_of_day(self.period.first_day()))
                .through(MomentBound::end_of_day(self.period.last_day())),
        )
    }

    fn load_registers(&mut self, ctx: &ReadCtx<'_>) -> Result<()> {
        let text = |r: Option<String>| -> Sub { sub(&r) };
        for m in self.movements(ctx, OutputRecord::CODE)? {
            let r = OutputRecord::from_reg_row(&m.row)?;
            let Some(item) = r.item.map(|i| i.to_string()) else {
                continue;
            };
            let negative = m.sign < 0;
            self.outputs.push(OutputRec {
                doc: m.recorder_id,
                moment: m.moment,
                recorder: m.recorder(),
                division: self.division(&r.division.map(|d| d.to_string())),
                item,
                warehouse: r.warehouse.map(|w| w.id()),
                // saturate: a blank kind of a release is a product (the default of the field)
                kind: r.kind.unwrap_or(ReleaseKind::Product),
                qty: if negative { -r.qty } else { r.qty },
                planned: if negative {
                    -r.planned_amount
                } else {
                    r.planned_amount
                },
                object: m
                    .attr::<DeliveredObject>()?
                    .map(|DeliveredObject(object)| object.id()),
            });
        }
        for m in self.movements(ctx, AuxRecord::CODE)? {
            let r = AuxRecord::from_movement(&m)?;
            let Some(service) = r.service.map(|s| s.to_string()) else {
                continue;
            };
            self.aux.push(AuxRec {
                doc: m.recorder_id,
                division: self.division(&r.aux_division.map(|d| d.to_string())),
                service,
                consumer: Consumer::of_record(&r),
                qty: r.qty,
                planned: r.planned_amount,
            });
        }
        for m in self.movements(ctx, BaseRecord::CODE)? {
            let r = BaseRecord::from_reg_row(&m.row)?;
            // A base without a purpose belongs to no step.
            let Some(purpose) = r.purpose else {
                continue;
            };
            let key = (
                self.division(&r.division.map(|d| d.to_string())),
                text(r.product.map(|p| p.to_string())),
                purpose,
            );
            let value = Exact::from(r.value);
            *self.bases.entry(key).or_default() += if m.sign < 0 { -value } else { value };
        }
        Ok(())
    }

    fn load_served(&mut self, ctx: &ReadCtx<'_>, exclude: &[&str]) -> Result<()> {
        for movement in self.movements(ctx, OverheadRecord::CODE)? {
            if !exclude.iter().any(|source| movement.source == **source) {
                self.served.extend(ServedShare::of(&movement)?);
            }
        }
        Ok(())
    }

    fn load_ledger(&mut self, ctx: &ReadCtx<'_>, exclude: &[&str]) -> Result<()> {
        self.load_opening_balances(ctx)?;

        let reading = EntriesOfMonth {
            chart: ctx.chart()?,
            output_docs: self.outputs.iter().map(|output| output.doc).collect(),
            aux_docs: self.aux.iter().map(|aux| aux.doc).collect(),
        };
        // An entry between two of the accounts is read by each of them.
        let mut seen: BTreeSet<i64> = BTreeSet::new();
        let mut by_element = false;
        for account in [
            acc::PRODUCTION.code(),
            acc::OVERHEADS.code(),
            acc::PRODUCTION_DEFECTS.code(),
        ] {
            let entries = ctx.gl_entries(&EntryQuery {
                org: Some(self.org),
                from: Some(self.period.first_day()),
                to: Some(self.period.last_day()),
                account: Some(account.to_string()),
                exclude_sources: exclude.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            })?;
            for e in entries {
                if seen.insert(e.id) {
                    by_element |=
                        reading.under(&e.entry.dr, acc::PRODUCTION_DEFECTS) && is_write_off(&e);
                    self.add_entry(&e, &reading);
                }
            }
        }
        if by_element {
            for cost in defect_costs(ctx, self.org, self.period)? {
                let by_recorder = self
                    .ledger
                    .debit24
                    .entry(self.key24(&cost.sub))
                    .or_default();
                *by_recorder.entry(cost.recorder).or_default() += cost.amount;
            }
        }
        Ok(())
    }

    /// Finds the objects of the mode «Капіталізується» among the objects with costs on 23.
    fn load_development(&mut self, ctx: &ReadCtx<'_>) -> Result<()> {
        if !acts_on(ctx, &self.org, &DEVELOPMENT_APART, self.period.last_day())? {
            return Ok(());
        }
        let rows = self.ledger.raw23.values().flat_map(BTreeMap::keys);
        let objects: BTreeSet<Id> = rows.filter_map(|side| side.carrier).collect();
        for object in objects {
            let card = cost_object_card(ctx, Ref::<AnalyticObject>::new(object))?;
            if card.is_some_and(|c| c.data.closing_mode == Some(ClosingMode::Capitalized)) {
                self.development.insert(object);
            }
        }
        Ok(())
    }

    /// Whether a side of 23 has the costs of an asset being developed: an object of the mode
    /// «Капіталізується», without a product.
    pub fn is_development(&self, side: &CarriedSide) -> bool {
        sub(&side.sub[2]).is_none() && side.carrier.is_some_and(|o| self.development.contains(&o))
    }

    /// The balances of 23, 91 and 24 at the start of the month.
    fn load_opening_balances(&mut self, ctx: &ReadCtx<'_>) -> Result<()> {
        let start = MomentBound::start_of_day(self.period.first_day());
        for row in ctx.account_balance_by_side(
            &self.org,
            &AccountQuery::new(acc::PRODUCTION.code()),
            start,
        )? {
            let key = self.key23(&row.side.sub);
            *self.ledger.open23.entry(key.clone()).or_default() += row.net;
            *self.ledger.bal23.entry(key.clone()).or_default() += row.net;
            let as_read = self.ledger.raw23.entry(key).or_default();
            *as_read.entry(row23(&row.side)).or_default() += row.net;
        }
        for row in ctx.account_balance(
            &self.org,
            &AccountQuery::new(acc::OVERHEADS.code()).by_subconto(2),
            start,
        )? {
            let net = row.net();
            if !net.is_zero() {
                self.move_overhead(&row.sub, net);
            }
        }
        for row in ctx.account_balance(
            &self.org,
            &AccountQuery::new(acc::PRODUCTION_DEFECTS.code()).by_subconto(2),
            start,
        )? {
            let net = row.net();
            if !net.is_zero() {
                let key = self.key24(&row.sub);
                *self.ledger.bal24.entry(key).or_default() += net;
            }
        }
        Ok(())
    }

    /// Adds an entry of the month to the ledger by the accounts it debits and credits.
    fn add_entry(&mut self, e: &StoredGlEntry, reading: &EntriesOfMonth) {
        let (g, amount) = (&e.entry, e.entry.amount);
        if self.is_between_objects(e, reading) {
            self.move_between_objects(e);
            return;
        }
        if reading.under(&g.dr, acc::PRODUCTION) {
            self.debit_production(e);
        }
        if reading.under(&g.cr, acc::PRODUCTION) {
            self.credit_production(e, reading);
        }
        if reading.under(&g.dr, acc::OVERHEADS) {
            if sub(&g.dr_sub[1]).is_none() {
                self.ledger.without_division += 1;
            }
            self.move_overhead(&g.dr_sub, amount);
        }
        if reading.under(&g.cr, acc::OVERHEADS) {
            self.move_overhead(&g.cr_sub, -amount);
        }
        if reading.under(&g.dr, acc::PRODUCTION_DEFECTS) {
            let key = self.key24(&g.dr_sub);
            *self.ledger.bal24.entry(key.clone()).or_default() += amount;
            // The valuation of a defect by a level step (Дт 24 Кт 23 of one product) belongs to the
            // acts it values, not to a document.
            let valuation = e.source.starts_with(LEVEL_SOURCE) && g.dr_sub[1] == g.cr_sub[2];
            if !valuation && !is_write_off(e) {
                let by_recorder = self.ledger.debit24.entry(key).or_default();
                *by_recorder.entry(e.recorder_id).or_default() += amount;
            }
        }
        if reading.under(&g.cr, acc::PRODUCTION_DEFECTS) {
            let key = self.key24(&g.cr_sub);
            *self.ledger.bal24.entry(key.clone()).or_default() -= amount;
            let by_recorder = self.ledger.credit24.entry(key).or_default();
            *by_recorder.entry(e.recorder_id).or_default() += amount;
        }
    }

    /// Whether the entry of a level step moves costs between the cost objects of one position on 23.
    fn is_between_objects(&self, e: &StoredGlEntry, reading: &EntriesOfMonth) -> bool {
        let g = &e.entry;
        e.source.starts_with(LEVEL_SOURCE)
            && reading.under(&g.dr, acc::PRODUCTION)
            && reading.under(&g.cr, acc::PRODUCTION)
            && self.key23(&g.dr_sub) == self.key23(&g.cr_sub)
    }

    /// Moves the costs from one cost object to another. The position has neither new costs nor an
    /// output, so the entry is in none of its turnovers.
    fn move_between_objects(&mut self, e: &StoredGlEntry) {
        let (debit, credit) = (e.entry.debit_side(), e.entry.credit_side());
        self.move_production(&debit, e.entry.amount);
        self.move_production(&credit, -e.entry.amount);
        self.debit_object(e, debit);
    }

    /// Adds a debit of 23 to the costs of its cost object.
    fn debit_object(&mut self, e: &StoredGlEntry, side: CarriedSide) {
        let key = self.key23(&side.sub);
        let by_object = self.ledger.debit23_objects.entry(key.clone()).or_default();
        *by_object.entry(side.carrier).or_default() += e.entry.amount;
        if side.carrier.is_some() {
            self.ledger.object_of.insert((e.recorder_id, key), side);
        }
    }

    fn debit_production(&mut self, e: &StoredGlEntry) {
        let (side, amount) = (e.entry.debit_side(), e.entry.amount);
        self.move_production(&side, amount);
        let key = self.key23(&side.sub);
        *self.ledger.debit23.entry(key).or_default() += amount;
        self.debit_object(e, side);
    }

    /// A credit of 23, with what it is: a correction of the closing, the output of a document, or a
    /// service handed to its consumer.
    fn credit_production(&mut self, e: &StoredGlEntry, reading: &EntriesOfMonth) {
        let (g, amount) = (&e.entry, e.entry.amount);
        self.move_production(&g.credit_side(), -amount);
        let key = self.key23(&g.cr_sub);
        *self.ledger.credit23.entry(key.clone()).or_default() += amount;

        let to_defects = reading.under(&g.dr, acc::PRODUCTION_DEFECTS);
        if e.source.starts_with(LEVEL_SOURCE) {
            // The valuation of a defect at the actual cost (Дт 24 Кт 23) is a reduction of the
            // costs, not the actual cost of the output.
            if !to_defects {
                *self.ledger.closing_credit23.entry(key.clone()).or_default() += amount;
            }
        }
        if e.source != PRIMARY_SOURCE {
            // The steps of the closing move the costs without a product to the products: the level
            // steps, and the step of the labour costs before them.
            if reading.under(&g.dr, acc::PRODUCTION) {
                self.transfer_to_product(&key, &g.dr_sub, amount);
                if !e.source.starts_with(LEVEL_SOURCE) {
                    self.ledger.labour23.push(MovedLabour {
                        from: g.credit_side(),
                        to: g.debit_side(),
                        amount,
                    });
                }
            }
            return;
        }
        let (_, product, _) = &key;
        if reading.output_docs.contains(&e.recorder_id)
            && product.is_some()
            && sub(&g.dr_sub[0]) == *product
            && !to_defects
        {
            let by_recorder = self.ledger.output_credits.entry(key.clone()).or_default();
            *by_recorder.entry(e.recorder_id).or_default() += amount;
        }
        if to_defects {
            let by_recorder = self.ledger.defect_credits.entry(key.clone()).or_default();
            *by_recorder.entry(e.recorder_id).or_default() += amount;
        }
        if reading.aux_docs.contains(&e.recorder_id) {
            let by_consumer = self.ledger.aux_credits.entry(key).or_default();
            *by_consumer
                .entry(Consumer::of_debit(&reading.chart, g))
                .or_default() += amount;
        }
    }

    /// The transfer of the direct costs of a division without a product to its product
    /// ([`Ledger::transfer23`]).
    fn transfer_to_product(&mut self, from: &Key23, to: &[Sub; 3], amount: Amount) {
        let to = self.key23(to);
        let without_product = from.1.is_none() && to.1.is_some();
        if without_product && to.0 == from.0 && to.2 == from.2 {
            *self.ledger.transfer23.entry(from.clone()).or_default() -= amount;
            *self.ledger.transfer23.entry(to).or_default() += amount;
        }
    }

    /// The balance of 23, by the key and by the side as the entries have it.
    fn move_production(&mut self, side: &CarriedSide, amount: Amount) {
        if sub(&side.sub[1]).is_none() {
            self.ledger.without_division += 1;
        }
        let key = self.key23(&side.sub);
        *self.ledger.bal23.entry(key.clone()).or_default() += amount;
        let as_read = self.ledger.raw23.entry(key).or_default();
        *as_read.entry(row23(side)).or_default() += amount;
    }

    /// The balance of 91, by the key and by the division as the entries have it.
    fn move_overhead(&mut self, subs: &[Sub; 3], amount: Amount) {
        let key = (self.division(&subs[1]), sub(&subs[0]));
        *self.ledger.bal91.entry(key.clone()).or_default() += amount;
        let as_read = self.ledger.raw91.entry(key).or_default();
        *as_read.entry(sub(&subs[1])).or_default() += amount;
    }

    /// The position of an entry on 23 by its subconto [article, division, product].
    pub fn key23(&self, subs: &[Sub; 3]) -> Key23 {
        (self.division(&subs[1]), sub(&subs[2]), sub(&subs[0]))
    }

    /// The position of an entry on 24 by its subconto [division, product].
    fn key24(&self, subs: &[Sub; 3]) -> (Sub, Sub) {
        (self.division(&subs[0]), sub(&subs[1]))
    }

    /// The rows «понад норму» of the requisitions ([`MonthData::above_norm`]). A posted requisition
    /// is read with the cost of its entries in the rows, whatever the scheme of the cost accounts
    /// debits (23 or 801), and the article of the row is written when the document is filled.
    fn load_above_norm(&mut self, ctx: &ReadCtx<'_>) -> Result<()> {
        for d in ctx.all_documents(&DocFilter {
            org: Some(self.org),
            types: Some(vec![MATERIAL_ISSUE.into()]),
            from: Some(self.period.first_day()),
            to: Some(self.period.last_day()),
            status: Some(DocStatus::Posted),
            ascending: true,
            ..Default::default()
        })? {
            if d.deletion_mark {
                continue;
            }
            let h = MaterialIssueHeader::read_draft(&d.header).strict()?;
            let division = self.division(&h.division.map(|i| i.to_string()));
            for row in d.table_draft(MaterialIssueTables::F.materials).strict()? {
                let Some(amount) = row.amount_estimate else {
                    continue;
                };
                if row.above_norm_reason.is_none() || amount.is_zero() {
                    continue;
                }
                let key = (
                    division.clone(),
                    row.product.or(h.product).map(|i| i.to_string()),
                    row.expense_item.map(|i| i.to_string()),
                );
                let side = self.ledger.object_of.get(&(d.id, key.clone())).map(row23);
                let by_side = self.above_norm.entry(key).or_default();
                *by_side.entry(side).or_default() += amount;
            }
        }
        // The level step credits 23 with them to the cost of sales: a reduction of the costs, not
        // the actual cost of the output. The credit is there once the step has run, with the key.
        for (key, by_side) in &self.above_norm {
            if let Some(closing) = self.ledger.closing_credit23.get_mut(key) {
                *closing -= by_side.values().copied().sum();
            }
        }
        Ok(())
    }

    fn load_documents(&mut self, ctx: &ReadCtx<'_>) -> Result<()> {
        let docs = ctx.all_documents(&DocFilter {
            org: Some(self.org),
            types: Some(vec![WIP_COUNT.into(), DEFECT_ACT.into()]),
            from: Some(self.period.first_day()),
            to: Some(self.period.last_day()),
            status: Some(DocStatus::Posted),
            ascending: true,
            ..Default::default()
        })?;
        for d in docs {
            if d.deletion_mark {
                continue;
            }
            if d.doc_type == WIP_COUNT {
                let h = WipCountHeader::read_draft(&d.header).strict()?;
                let division = self.division(&h.division.map(|i| i.to_string()));
                // Ascending order: the last count of the division wins.
                self.wip_counts.insert(division, WipCountRec { doc: d });
            } else {
                let h = DefectActHeader::read_draft(&d.header).strict()?;
                let division = self.division(&h.division.map(|i| i.to_string()));
                let product = h.product.map(|i| i.to_string());
                let key = (division, product);
                // The act valued the defect (Дт 24 Кт 23 at the planned cost) when it has debits of
                // 24; a final defect of the shop without them waits for the actual cost.
                let valued = self
                    .ledger
                    .debit24
                    .get(&key)
                    .and_then(|m| m.get(&d.id))
                    .is_some_and(|a| !a.is_zero());
                let fin = h.defect_kind == Some(DefectKind::Final);
                let value = if !fin {
                    DefectValue::Repair
                } else if h.source.is_some_and(DefectSource::from_stock) {
                    // The defect of the warehouse and the external one are written off from the
                    // stock at cost.
                    DefectValue::FromWarehouse
                } else if valued {
                    DefectValue::AtPlan
                } else {
                    DefectValue::AtClosing
                };
                self.defect_acts.entry(key).or_default().push(DefectActRec {
                    id: d.id,
                    number: d.number.clone(),
                    within: h.within_norm == Some(true),
                    // saturate: a blank quantity of a defect act is none
                    qty: h.qty.unwrap_or(Qty::ZERO),
                    value,
                    // saturate: an act without a recovery withheld nothing
                    withheld: h.recovery_amount.unwrap_or(Amount::ZERO),
                    claimed: h.claim_amount,
                    moment: d.moment(),
                    recorder: Recorder::of(&d),
                });
            }
        }
        Ok(())
    }

    /// The defect acts of a product of a division that the closing values at the actual cost: those
    /// posted without a planned cost, and, when the division released the product in the month, those
    /// valued at the planned cost.
    pub fn defects_to_value(&self, key: &(Sub, Sub)) -> Vec<&DefectActRec> {
        let Some(acts) = self.defect_acts.get(key) else {
            return Vec::new();
        };
        // Without an output there is no actual cost to bring the planned one to.
        let released = (key.1.as_deref())
            .is_some_and(|product| self.output_qty(&key.0, product).is_positive());
        (acts.iter())
            .filter(|a| a.at_closing() || (released && a.value == DefectValue::AtPlan))
            .collect()
    }

    /// The costs of repairing the defects of a product: what documents other than the acts debit to
    /// 24 in the month (Інструкція № 291, рахунок 24).
    pub fn repairs(&self, key: &(Sub, Sub)) -> Repairs {
        let mut repairs = Repairs::default();
        for (recorder, amount) in self.ledger.debit24.get(key).into_iter().flatten() {
            if self.is_act_of(key, recorder) {
                continue;
            }
            // An act on another product or of another division says nothing about these costs.
            let act = (self.repaired.get(recorder))
                .filter(|act| self.division(&act.division) == key.0 && act.product == key.1);
            match act {
                Some(act) => repairs.named.push((act.clone(), *amount)),
                None => repairs.unnamed += *amount,
            }
        }
        repairs
    }

    fn is_act_of(&self, key: &(Sub, Sub), document: &Id) -> bool {
        (self.defect_acts.get(key)).is_some_and(|acts| acts.iter().any(|act| act.id == *document))
    }

    /// Reads the acts that the documents on 24 name.
    fn load_repaired(&mut self, ctx: &ReadCtx<'_>) -> Result<()> {
        let mut documents: BTreeSet<Id> = BTreeSet::new();
        for (key, debits) in &self.ledger.debit24 {
            documents.extend(debits.keys().filter(|id| !self.is_act_of(key, id)));
        }
        for id in documents {
            let Some(doc) = ctx.document_opt(&id)? else {
                continue;
            };
            if let Some(act) = repaired_act(ctx, &doc)? {
                self.repaired.insert(id, act);
            }
        }
        Ok(())
    }

    /// Whether the balance of 24 of (division, product) is closed by the level step (it values some
    /// act of the month at the actual cost) rather than by step 33.
    pub fn defects_closed_by_level(&self, key: &(Sub, Sub)) -> bool {
        !self.defects_to_value(key).is_empty()
    }

    /// Whether an act of the month took a defect of the pair from the warehouse at stock cost: a
    /// level step writes that part of 24 off after the batch corrections, with the costs of the
    /// repairs. The defects of the shop are written off by the level step of their division.
    pub fn defects_from_warehouse(&self, key: &(Sub, Sub)) -> bool {
        (self.defect_acts.get(key))
            .is_some_and(|acts| acts.iter().any(DefectActRec::from_warehouse))
    }

    /// The closing level that writes off 24 for a (division, product) pair with a defect from the
    /// warehouse: the later of its division's level and the levels of the divisions that output the
    /// product in the month, because the product's batches are final only after that level.
    pub fn defect_level(&self, key: &(Sub, Sub)) -> Result<u8> {
        let mut level = self.settings(&key.0)?.closing_level;
        if let Some(p) = &key.1 {
            for o in &self.outputs {
                if &o.item == p {
                    level = level.max(self.settings(&o.division)?.closing_level);
                }
            }
        }
        Ok(level)
    }

    /// Output movements of a division (all kinds).
    pub fn outputs_of<'s>(&'s self, d: &'s Sub) -> impl Iterator<Item = &'s OutputRec> + 's {
        self.outputs.iter().filter(move |o| o.division == *d)
    }

    /// Services of an auxiliary division to its consumers.
    pub fn aux_of<'s>(&'s self, d: &'s Sub) -> impl Iterator<Item = &'s AuxRec> + 's {
        self.aux.iter().filter(move |a| a.division == *d)
    }

    /// Products of a division with output (not by-products) or services to consumers, in a
    /// stable order.
    pub fn output_products(&self, d: &Sub) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for o in self.outputs_of(d) {
            if o.kind != ReleaseKind::ByProduct && !out.contains(&o.item) {
                out.push(o.item.clone());
            }
        }
        for a in self.aux_of(d) {
            if !out.contains(&a.service) {
                out.push(a.service.clone());
            }
        }
        out
    }

    /// Products of a division whose costs of the month are kept by cost objects.
    pub fn products_by_objects(&self, d: &Sub) -> BTreeSet<String> {
        let debits = self.ledger.debit23_objects.iter();
        debits
            .filter(|((division, _, _), _)| division == d)
            .filter(|(_, objects)| objects.iter().any(|(o, a)| o.is_some() && !a.is_zero()))
            .filter_map(|((_, product, _), _)| product.clone())
            .collect()
    }

    /// Products of a division with debits on 23 in the month.
    pub fn costed_products(&self, d: &Sub) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for ((div, p, _), a) in &self.ledger.debit23 {
            if div == d
                && let Some(p) = p
                && !a.is_zero()
                && !out.contains(p)
            {
                out.push(p.clone());
            }
        }
        out
    }

    /// Output quantity of a product in a division (stock, services and auxiliary services).
    pub fn output_qty(&self, d: &Sub, product: &str) -> Qty {
        let mut q = Qty::ZERO;
        for o in self.outputs_of(d) {
            if o.item == product && o.kind != ReleaseKind::ByProduct {
                q += o.qty;
            }
        }
        for a in self.aux_of(d) {
            if a.service == product {
                q += a.qty;
            }
        }
        q
    }

    /// The planned amount of a product's output.
    pub fn output_planned(&self, d: &Sub, product: &str) -> Amount {
        let mut a = Amount::ZERO;
        for o in self.outputs_of(d) {
            if o.item == product && o.kind != ReleaseKind::ByProduct {
                a += o.planned;
            }
        }
        for x in self.aux_of(d) {
            if x.service == product {
                a += x.planned;
            }
        }
        a
    }

    /// Manual base value.
    pub fn base(&self, d: &Sub, product: &Sub, purpose: BasePurpose) -> Exact {
        self.bases
            .get(&(d.clone(), product.clone(), purpose))
            .copied()
            // saturate: a product without an allocation base has none
            .unwrap_or(Exact::ZERO)
    }

    /// Whether the month has posted documents of the module (any type).
    pub fn has_documents(&self) -> bool {
        !self.outputs.is_empty()
            || !self.aux.is_empty()
            || !self.wip_counts.is_empty()
            || !self.defect_acts.is_empty()
    }
}

/// The module's documents of a month with the given status: posted documents and drafts are queried
/// separately.
pub fn module_documents(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    status: DocStatus,
) -> Result<Vec<Document>> {
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(documents::TYPES.iter().map(|t| t.to_string()).collect()),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        status: Some(status),
        ascending: true,
        ..Default::default()
    })?;
    Ok(docs.into_iter().filter(|d| !d.deletion_mark).collect())
}
