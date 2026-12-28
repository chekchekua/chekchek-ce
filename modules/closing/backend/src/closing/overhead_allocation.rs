//! `closing.overhead_allocation` (40): distribution of overhead (91, загальновиробничі витрати) at
//! the end of the month (П(С)БО 16).
//!
//! * When 91 has a balance and production (23) has direct costs in the month, every overhead
//!   expense item is allocated to the objects of costs of 23 (the division and the item (service,
//!   project, product) of the direct costs) in proportion to their debit turnover (П(С)БО 16 п. 16:
//!   «розподіляються на кожен об'єкт витрат з використанням бази розподілу (… прямих витрат …)»).
//!   On 23 the overhead keeps its own expense item, apart from the direct costs (п. 11: «змінні
//!   загальновиробничі та постійні розподілені загальновиробничі витрати» are a separate component
//!   of the cost): Дт 23 <overhead item, division and item of the object> Кт 91 <overhead item,
//!   division>.
//! * The base is an option of the policy (`closing.overhead.base`: the direct costs, the labour costs
//!   or the hours of work; п. 16). The costs without an object are no receiver when some object has a
//!   base («розподіляються на кожен об'єкт витрат»), and neither are the objects that are
//!   capitalized. When 23 has the costs without an object only, they take the overhead as before.
//! * With the normal capacity in the policy (`closing.overhead.normalHours`) the balance of 91 is
//!   fixed overheads: the objects take of it the share the hours of the month are of the normal
//!   ones, the rest is the cost of the period, Дт 903 Кт 91 without an object (п. 16 абз. 3).
//! * Without direct costs there is nothing to allocate to: the overhead is written off to the cost
//!   of sales (Дт 901 Кт 91) and a diagnostic explains why.
//!
//! **The credit of 91 goes by its balance rows (rule П2).** The amount of an expense item on each
//! target is computed by the item alone (П1), and only then split between the balance rows of the
//! item on 91 (expense item × division, the subconto as read) in proportion to what each row has
//! left. Every row is credited exactly its balance, so 91 closes to 0,00 by every item and
//! division, not only in total: Інструкція № 291, рах. 91 («Аналітичний облік ведеться за місцями
//! виникнення, центрами і статтями (видами) витрат»), Закон № 996-XIV ст. 9 ч. 3 (analytical
//! accounts equal the synthetic one at the end of every month). An accounting scenario covers this.
//! A row of 91 is a side as read: the slots, the cost object and the set
//! (`module_sdk_ledger::gl::CarriedSide`). The credit carries the set of the row. A share of a
//! target is split between the regulated rows (item × division) first and between their sets after
//! (`module_sdk_ledger::gl::allocate_table_regulated`, П1: to the kopeck, a target takes of a
//! division what it would take without the sets; an accounting scenario covers this). The debit of
//! 23 is the object of costs of the base by its key ([`module_sdk_ledger::ports::cost_object_key`]:
//! the cost object, else the item) with the division, never the set of 91 (П3): the dimensions of
//! the debit are those derived from its cost object at the date of the entry
//! (`GlEntry::dr_cost_object`, `analytics_derived`; an accounting scenario covers this). Without a
//! base, the debit of 901 keeps the set of the row of 91 unchanged.
//!
//! Without the normal capacity in the policy the step does not tell the unallocated fixed overhead (п. 16
//! абз. 3): it warns that all the overhead went to 23.
//!
//! The next step, `closing.services_cost` (42), handles what is left on 23 after the allocation:
//! the cost of the services provided and the work in progress. The warning about the balance of 23
//! belongs to that step.
//!
//! **With the production module.** When the production module works for the organization, it
//! distributes 91 itself (steps 34–38, fixed overhead with the normal capacity, П(С)БО 16 п. 16)
//! and the balance of 23 is a legitimate work in progress. The step then does nothing and says so.
//! To learn whether the module works, the step asks the port of the core
//! `module_sdk_ledger::ports::OverheadDistributor` (its provider decides by the profile flag
//! `hasProduction` of the organization or its posted production documents up to the end of the
//! month, `module_sdk_ledger::closing::applicability::module_runs`). Without a provider in the
//! application, nobody else distributes 91, and this step is the fallback.

use std::collections::BTreeMap;

use crate::model::changed_rules::by_cost_objects;
use crate::rules::notices::ClosingNotice;
use module_sdk_ledger::analytics::object::AnalyticObject;
use module_sdk_ledger::catalog::Names;
use module_sdk_ledger::gl::{CarriedSide, EntryKind, SideRead, allocate_table_regulated};
use module_sdk_ledger::kernel::{Exact, Hours};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{CostObjectKey, KeyRef, OverheadDistributor, cost_object_key};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyItemRef, Ref};

use crate::closing::labor_allocation::{is_capitalized, object_hours};
use crate::domain::format::{money, period_title};
use crate::domain::labor_allocation::share_by;
use crate::model::policy::{ClosingPolicy, OverheadAllocationOptions, OverheadBase};
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::closing::gl::{acc, end_of};

pub struct OverheadAllocation;

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.overhead_allocation` (40).
    pub OverheadAllocationStep = "closing.overhead_allocation"
);

/// Whether another module distributes the overhead of the organization itself: the
/// provider of `OverheadDistributor`, when the application has one.
pub fn overhead_distributed_elsewhere(ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<bool> {
    match ctx.app().port::<dyn OverheadDistributor>() {
        Some(distributor) => distributor.distributes_overhead(ctx, org, at),
        None => Ok(false),
    }
}

impl ClosingStep for OverheadAllocation {
    // 2: the overhead follows the full analytics of the direct costs; the balance of 23 belongs to
    // step 42. 3: 91 is credited by its balance rows (item × division). 4: the debit of 23 takes
    // the dimensions derived from its cost object (П3). The rules of the cost objects did not raise
    // it: a month closed before them keeps the former base (`changed_rules::COST_OBJECTS`)
    fn version(&self) -> u32 {
        4
    }
    fn code(&self) -> &str {
        OverheadAllocationStep::CODE
    }

    fn label(&self) -> &str {
        "Розподіл загальновиробничих витрат"
    }

    fn order(&self) -> u32 {
        40
    }

    fn posts_to(&self) -> &[&str] {
        const {
            &[
                acc::PRODUCTION,
                acc::OVERHEAD,
                acc::UNALLOCATED_OVERHEAD,
                module_sdk_ledger::acc::COST_OF_SERVICES.code(),
            ]
        }
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        if overhead_distributed_elsewhere(&read, org, period.last_day())? {
            let mut out = StepOutcome::skipped();
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::OverheadByProduction,
                "Розподіл ЗВВ виконав модуль Виробництво",
            )));
            return Ok(out);
        }

        let overhead = Overhead::read(&read, org, period)?;
        let mut out = StepOutcome::default();
        if !overhead.by_item.is_empty() {
            let options = ClosingPolicy::for_org(&read, org, period.last_day())?.overhead;
            let by_objects = by_cost_objects(&read, org, period)?;
            // Only the rules of the cost objects read the normal capacity.
            let tells_fixed = by_objects && options.normal_hours.is_some();
            let base = if by_objects {
                Base::read(&read, org, period, &options)?
            } else {
                Base::former(&read, org, period)?
            };
            if base.total() > Exact::ZERO {
                let unallocated = overhead.allocate(&base, &mut out)?;
                out.diagnostics.push(Diagnostic::from(Notice::new(
                    ClosingNotice::OverheadAllocated,
                    base.allocated_text(overhead.total() - unallocated),
                )));
                if !unallocated.is_zero() {
                    out.diagnostics.push(Diagnostic::from(Notice::new(
                        ClosingNotice::OverheadUnallocated,
                        format!(
                            "Нерозподілені постійні загальновиробничі витрати {}: {}. Їх віднесено на собівартість періоду (Дт 903 Кт 91)",
                            money(unallocated),
                            base.capacity_text()
                        ),
                    )));
                }
                if !tells_fixed {
                    out.diagnostics
                        .push(fixed_not_separated(org, period, overhead.total()));
                }
            } else {
                overhead.write_off(&mut out);
                out.diagnostics
                    .push(zero_base(org, period, overhead.total(), options.base));
            }
        }

        if out.movements.is_empty() && out.diagnostics.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        out.skipped = out.movements.is_empty();
        Ok(out)
    }
}

/// A balance row of 91 as read: its side (expense item, division, the set) and its net balance.
struct Row {
    side: CarriedSide,
    net: Amount,
}

/// The overhead to distribute: the balance rows of 91 (the subconto as read — expense item,
/// division), grouped by expense item. A row is kept even when its item nets to zero in total (a
/// correction moved it between divisions): the row still has to close.
struct Overhead<'a> {
    by_item: BTreeMap<Option<String>, Vec<Row>>,
    names: Names<'a>,
}

/// An object of costs of 23: the division and the key.
type Receiver = (Option<String>, CostObjectKey);

/// The base of the allocation: the weight of every object of costs (hryvnias or hours).
struct Base {
    of: OverheadBase,
    weights: BTreeMap<Receiver, Exact>,
    /// The hours of the month and the normal ones, when the policy names the normal capacity and
    /// the month is below it.
    under_capacity: Option<(Hours, Hours)>,
}

impl Base {
    fn read(
        read: &ReadCtx<'_>,
        org: &Id,
        period: Period,
        options: &OverheadAllocationOptions,
    ) -> Result<Self> {
        let hours = match (options.base, options.normal_hours) {
            (OverheadBase::LaborHours, _) | (_, Some(_)) => object_hours(read, org, period)?,
            _ => Vec::new(),
        };
        let costs = month_costs(read, org, period, options.base)?;
        let weights = match options.base {
            OverheadBase::DirectCosts | OverheadBase::LaborCosts => receivers(read, costs)?,
            OverheadBase::LaborHours => by_hours(&costs, &hours),
        };
        let worked: Hours = hours.iter().map(|(_, h)| *h).sum();
        let under_capacity = options
            .normal_hours
            .map(Hours::from_int)
            .filter(|normal| worked < *normal)
            .map(|normal| (worked, normal));
        Ok(Base {
            of: options.base,
            weights,
            under_capacity,
        })
    }

    /// The base of a month closed before the rules of the cost objects: the direct costs of
    /// everything on 23, also of the costs without an object.
    fn former(read: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Self> {
        let of = OverheadBase::DirectCosts;
        let weights = month_costs(read, org, period, of)?
            .into_iter()
            .map(|(receiver, amount)| (receiver, amount.into()))
            .collect();
        Ok(Base {
            of,
            weights,
            under_capacity: None,
        })
    }

    fn total(&self) -> Exact {
        self.weights.values().copied().sum()
    }

    /// The weights of the receivers, then that of the fixed overheads not allocated (zero at the
    /// normal capacity): a receiver takes weight ÷ total × hours ÷ normal hours.
    fn shares(&self) -> Vec<Exact> {
        // Without a normal capacity everything is allocated.
        let (worked, normal) = match self.under_capacity {
            Some(hours) => hours,
            None => (Hours::from_int(1), Hours::from_int(1)),
        };
        self.weights
            .values()
            .map(|w| *w * Exact::new(worked.value()))
            .chain(std::iter::once(
                self.total() * Exact::new((normal - worked).value()),
            ))
            .collect()
    }

    fn allocated_text(&self, amount: Amount) -> String {
        let base = match self.of {
            OverheadBase::DirectCosts | OverheadBase::LaborCosts => {
                money(Amount::new(self.total().decimal()))
            }
            OverheadBase::LaborHours => Hours::new(self.total().decimal()).format_ua(),
        };
        format!(
            "Розподілено загальновиробничі витрати {} на рахунок 23 пропорційно {} {base}",
            money(amount),
            proportionally_to(self.of)
        )
    }

    fn capacity_text(&self) -> String {
        match self.under_capacity {
            Some((worked, normal)) => format!(
                "за об'єктами витрат відпрацьовано {} за нормальної потужності {}",
                worked.format_ua(),
                normal.format_ua()
            ),
            None => String::new(),
        }
    }
}

/// The base in the dative case: «пропорційно …».
fn proportionally_to(base: OverheadBase) -> &'static str {
    match base {
        OverheadBase::DirectCosts => "прямим витратам",
        OverheadBase::LaborCosts => "оплаті праці",
        OverheadBase::LaborHours => "годинам праці",
    }
}

/// The costs of the month on 23 by object of costs (division and item of 23, not the expense item,
/// because the base is the object, П(С)БО 16 п. 16), except allocations from 91. The labour costs
/// that the step 31 allocated to an object count for it and no longer for the costs without an
/// object. With the base «оплата праці», only the labour costs.
fn month_costs(
    read: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    base: OverheadBase,
) -> Result<BTreeMap<Receiver, Amount>> {
    let mut costs: BTreeMap<Receiver, Amount> = BTreeMap::new();
    for e in read.gl_entries(&EntryQuery {
        org: Some(*org),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        account: Some(acc::PRODUCTION.to_string()),
        ..Default::default()
    })? {
        let e = &e.entry;
        let labor = e.kind == Some(EntryKind::Allocation)
            || LABOR_CREDITS.iter().any(|a| e.cr.starts_with(a));
        let counts = base != OverheadBase::LaborCosts || labor;
        if e.dr.starts_with(acc::PRODUCTION) && !e.cr.starts_with(acc::OVERHEAD) && counts {
            *costs
                .entry(receiver(&e.dr_sub, e.dr_carrier.as_ref()))
                .or_default() += e.amount;
        }
        if e.cr.starts_with(acc::PRODUCTION) && e.kind == Some(EntryKind::Allocation) {
            *costs
                .entry(receiver(&e.cr_sub, e.cr_carrier.as_ref()))
                .or_default() -= e.amount;
        }
    }
    costs.retain(|_, v| v.is_positive());
    Ok(costs)
}

/// The credits of a labour cost: the settlements with the employees and by insurance, the provision
/// for vacations and, with class 8, its elements.
const LABOR_CREDITS: [&str; 5] = [
    "65",
    "66",
    module_sdk_ledger::acc::VACATION_PROVISION.code(),
    module_sdk_ledger::acc::LABOR_COSTS.code(),
    module_sdk_ledger::acc::SOCIAL_CONTRIBUTIONS.code(),
];

fn receiver(sub: &[Option<String>; 3], carrier: Option<&Id>) -> Receiver {
    (sub[1].clone(), cost_object_key(&SideRead { sub, carrier }))
}

/// The receivers of the overhead with their costs: the costs without an object only when nothing
/// else has a base, and never the capitalized objects.
fn receivers(
    read: &ReadCtx<'_>,
    costs: BTreeMap<Receiver, Amount>,
) -> Result<BTreeMap<Receiver, Exact>> {
    let mut out = BTreeMap::new();
    for ((division, key), amount) in costs {
        let capitalized = match key.of() {
            KeyRef::CostObject(id) => is_capitalized(read, Ref::new(*id))?,
            KeyRef::Item(_) | KeyRef::Pool => false,
        };
        if !capitalized {
            out.insert((division, key), amount.into());
        }
    }
    if out.keys().any(|(_, key)| key.is_assigned()) {
        out.retain(|(_, key), _| key.is_assigned());
    }
    Ok(out)
}

/// The hours of every cost object, split between its divisions by their costs of the month.
fn by_hours(
    costs: &BTreeMap<Receiver, Amount>,
    hours: &[(Ref<AnalyticObject>, Hours)],
) -> BTreeMap<Receiver, Exact> {
    let mut out = BTreeMap::new();
    for (object, h) in hours {
        let id = object.id();
        let of_object: Vec<(&Receiver, Amount)> = costs
            .iter()
            .filter(|((_, key), _)| matches!(key.of(), KeyRef::CostObject(o) if *o == id))
            .map(|(r, a)| (r, *a))
            .collect();
        let total: Amount = of_object.iter().map(|(_, a)| *a).sum();
        if of_object.is_empty() {
            out.insert(
                receiver(&Default::default(), Some(&id)),
                Exact::new(h.value()),
            );
        }
        for (r, a) in of_object {
            out.insert(
                r.clone(),
                Exact::new(h.value() * a.decimal() / total.decimal()),
            );
        }
    }
    out
}

impl<'a> Overhead<'a> {
    fn read(read: &'a ReadCtx<'_>, org: &Id, period: Period) -> Result<Self> {
        let mut by_item: BTreeMap<Option<String>, Vec<Row>> = BTreeMap::new();
        let query = AccountQuery::new(acc::OVERHEAD);
        for row in read.account_balance_by_side(org, &query, end_of(period))? {
            by_item
                .entry(row.side.sub[0].clone())
                .or_default()
                .push(Row {
                    side: row.side,
                    net: row.net,
                });
        }
        Ok(Overhead {
            by_item,
            names: read.names(),
        })
    }

    fn total(&self) -> Amount {
        self.by_item.values().flatten().map(|r| r.net).sum()
    }

    /// Allocates every expense item to the objects of costs in proportion to the base. Returns the
    /// fixed overheads left unallocated below the normal capacity.
    fn allocate(&self, base: &Base, out: &mut StepOutcome) -> Result<Amount> {
        let weights = base.shares();
        let mut unallocated = Amount::ZERO;
        for (item, rows) in &self.by_item {
            let amount: Amount = rows.iter().map(|r| r.net).sum();
            // П1: the amount of the item on every target is computed by the item alone.
            let shares = share_by(amount, &weights)?;
            // П2: every share credits the balance rows of the item, each row exactly its balance.
            // П1: the regulated rows (item × division) are split first and their sets after, so a
            // target takes of a division what it would take without the sets.
            let nets: Vec<(CarriedSide, Amount)> =
                rows.iter().map(|r| (r.side.regulated(), r.net)).collect();
            let cells = allocate_table_regulated(&shares, &nets)?;

            for ((division, key), by_row) in base.weights.keys().zip(&cells) {
                let target = self.target(item, division, key, base.of);
                for (row, part) in rows.iter().zip(by_row) {
                    if !part.is_zero() {
                        out.movements.entry(target.entry(row, *part));
                    }
                }
            }
            for (row, part) in rows.iter().zip(cells.last().into_iter().flatten()) {
                if !part.is_zero() {
                    out.movements.entry(self.of_period(item, row, *part));
                    unallocated += *part;
                }
            }
        }
        Ok(unallocated)
    }

    /// Дт 903 Кт 91: the fixed overheads below the normal capacity, a cost of the period without an
    /// object (П(С)БО 16 п. 16 абз. 3).
    fn of_period(&self, item: &Option<String>, row: &Row, part: Amount) -> GlEntry {
        GlEntry::between(
            module_sdk_ledger::acc::COST_OF_SERVICES.account(),
            module_sdk_ledger::acc::OVERHEADS.account(),
            part,
        )
        .dr_carried(&row.side.without_sub().without_carrier())
        .cr_carried(&row.side)
        .content(format!(
            "Нерозподілені постійні ЗВВ «{}» — собівартість періоду",
            self.names.opt(item.as_deref())
        ))
    }

    /// П3: the object of costs of the target is its cost object, else its item in the slot
    /// «Номенклатура»; the set of 91 does not go to 23.
    fn target(
        &self,
        item: &Option<String>,
        division: &Option<String>,
        key: &CostObjectKey,
        base: OverheadBase,
    ) -> Target {
        let (object, cost_object, on) = match key.of() {
            KeyRef::CostObject(id) => (
                None,
                Some(AnyItemRef(*id)),
                format!("«{}»", self.names.opt(Some(&id.to_string()))),
            ),
            KeyRef::Item(object) => (
                Some(object.to_string()),
                None,
                format!("«{}»", self.names.opt(Some(object))),
            ),
            KeyRef::Pool => (None, None, "витрати без об'єкта витрат".to_string()),
        };
        Target {
            debit: CarriedSide::plain([item.clone(), division.clone(), object]),
            cost_object,
            content: format!(
                "Розподіл ЗВВ «{}» на {on} пропорційно {}",
                self.names.opt(item.as_deref()),
                proportionally_to(base)
            ),
        }
    }

    /// Without direct costs, every balance row of 91 is written off by itself (П2; a negative one
    /// as a red storno).
    fn write_off(&self, out: &mut StepOutcome) {
        for (item, rows) in &self.by_item {
            for row in rows {
                out.movements.entry(
                    GlEntry::between(
                        module_sdk_ledger::acc::COST_OF_FINISHED_GOODS_SOLD.account(),
                        module_sdk_ledger::acc::OVERHEADS.account(),
                        row.net,
                    )
                    // The set of the row of 91 goes unchanged, without a cost object.
                    .dr_carried(&row.side.without_sub().without_carrier())
                    .cr_carried(&row.side)
                    .content(format!(
                        "Нерозподілені ЗВВ «{}» списано на собівартість реалізації",
                        self.names.opt(item.as_deref())
                    )),
                );
            }
        }
    }
}

/// An object of costs of 23 that takes a share of an expense item of 91.
struct Target {
    debit: CarriedSide,
    cost_object: Option<AnyItemRef>,
    content: String,
}

impl Target {
    /// The entry for the part of a balance row of 91. П3: the cost object of the receiver comes with
    /// the dimensions derived from it at the date of the entry.
    fn entry(&self, row: &Row, part: Amount) -> GlEntry {
        let entry = GlEntry::between(
            module_sdk_ledger::acc::PRODUCTION.account(),
            module_sdk_ledger::acc::OVERHEADS.account(),
            part,
        )
        .dr_carried(&self.debit)
        .cr_carried(&row.side)
        .content(self.content.clone());
        match self.cost_object {
            Some(object) => entry.dr_cost_object(object),
            None => entry,
        }
    }
}

/// The warning that all the overhead went to 23: without the normal capacity the step does not tell
/// the unallocated fixed overhead, which belongs to the cost of sales (НП(С)БО 16 п. 16 абз. 3).
fn fixed_not_separated(org: &Id, period: Period, total: Amount) -> Diagnostic {
    Diagnostic::from(Notice::new(
        ClosingNotice::OverheadFixedNotSeparated,
        format!(
            "ЗВВ {} розподілено резервним способом без нормальної потужності — нерозподілені постійні ЗВВ не виділено (НП(С)БО 16 п. 16 абз. 3)",
            money(total)
        ),
    ))
    .link(super::links::account_card(
        org,
        period.first_day(),
        period.last_day(),
        acc::OVERHEAD,
    ))
}

/// The warning about the overhead without a base.
fn zero_base(org: &Id, period: Period, total: Amount, base: OverheadBase) -> Diagnostic {
    Diagnostic::from(Notice::new(ClosingNotice::OverheadBaseZero,
        format!(
            "Розподіл ЗВВ, {}: база «{}» дорівнює нулю, а на рахунку 91 — {}",
            period_title(period).to_lowercase(),
            match base {
                OverheadBase::DirectCosts => "прямі витрати на рахунку 23",
                OverheadBase::LaborCosts => "оплата праці на рахунку 23",
                OverheadBase::LaborHours => "години праці",
            },
            money(total)
        )))
    .cause("У місяці немає прямих витрат виробництва (дебетових оборотів рахунку 23), тож загальновиробничі витрати нема на що розподілити. Їх списано на собівартість реалізації (Дт 901 Кт 91).")
    .link(super::links::account_card(
        org,
        period.first_day(),
        period.last_day(),
        acc::OVERHEAD,
    ))
}
