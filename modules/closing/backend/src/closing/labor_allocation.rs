//! `closing.labor_allocation` (31): the direct labour costs of 23 go to the cost objects by the hours
//! of the posted «Облік часу за об'єктами витрат» (НП(С)БО 16 п. 11, 13, 14). It runs when the policy
//! says so (`closing.laborByCostObjects`), after the provision for vacations (27), whose monthly
//! accrual is a labour cost too, and before the allocation of 91 (40).
//!
//! * The hours of a cost object: Дт 23 [the object; the dimensions derived from it] Кт 23 [the row of
//!   the wages], an internal turnover of 23 (`EntryKind::Allocation`), so the turnover of the
//!   production costs does not double.
//! * The hours of a direction: Дт 91 / 92 / 93 / 941 [the analytics of the row] Кт 23. Idle time and
//!   research have the accounts of the standard (п. 15.9, п. 20), the others those of the policy.
//! * The other hours: their costs stay on 23 without an object, and the step 41 treats them by the
//!   policy.
//!
//! The formula is [`crate::domain::labor_allocation`]. With the production module at work the step
//! allocates nothing by the hours, as its steps cost 23 themselves, but gives them the costs of the
//! piece workers on the products of their orders ([`crate::closing::piece_work`]).

use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::analytics::object::{AnalyticObject, ClosingMode, cost_object_card};
use module_sdk_ledger::catalog::Names;
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::kinds::{Division, ExpenseItem};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{LaborDirection, LaborHours, LaborTarget};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyItemRef, Kind as _, Ref};

use crate::closing::overhead_allocation::overhead_distributed_elsewhere;
use crate::closing::piece_work::to_products;
use crate::closing::services_cost::ref_of;
use crate::domain::format::money;
use crate::domain::labor_allocation::{Allocated, LaborAllocation as Shares, allocate};
use crate::model::changed_rules::{COST_OBJECTS, by_cost_objects};
use crate::model::policy::{ClosingPolicy, LaborByCostObjects};
use crate::rules::notices::ClosingNotice;

pub struct LaborAllocation;

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.labor_allocation` (31).
    pub LaborAllocationStep = "closing.labor_allocation"
);

const POSTS_TO: &[&str] = &[
    module_sdk_ledger::acc::PRODUCTION.code(),
    module_sdk_ledger::acc::OVERHEADS.code(),
    module_sdk_ledger::acc::ADMINISTRATIVE_EXPENSES.code(),
    module_sdk_ledger::acc::SELLING_EXPENSES.code(),
    module_sdk_ledger::acc::OTHER_OPERATING_EXPENSES.code(),
];

/// The hours of the month by cost object, without the objects that are capitalized: the base
/// «години праці» of the overheads and the actual use of the normal capacity.
pub fn object_hours(
    read: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Vec<(Ref<AnalyticObject>, Hours)>> {
    let Some(port) = read.app().port::<dyn LaborHours>() else {
        return Ok(Vec::new());
    };
    let mut out: Vec<(Ref<AnalyticObject>, Hours)> = Vec::new();
    for row in port.rows(read, Ref::new(*org), period)? {
        let LaborTarget::CostObject(object) = row.target else {
            continue;
        };
        match out.iter_mut().find(|(o, _)| *o == object) {
            Some((_, h)) => *h += row.hours,
            None => out.push((object, row.hours)),
        }
    }
    let mut kept = Vec::with_capacity(out.len());
    for (object, hours) in out {
        if !is_capitalized(read, object)? {
            kept.push((object, hours));
        }
    }
    Ok(kept)
}

/// Whether the costs of an object are capitalized into 15x.
pub fn is_capitalized(read: &ReadCtx<'_>, object: Ref<AnalyticObject>) -> Result<bool> {
    Ok(cost_object_card(read, object)?
        .is_some_and(|c| c.data.closing_mode == Some(ClosingMode::Capitalized)))
}

impl ClosingStep for LaborAllocation {
    fn version(&self) -> u32 {
        1
    }
    fn added_by_rule(&self) -> Option<&'static str> {
        Some(COST_OBJECTS.code)
    }
    fn code(&self) -> &str {
        LaborAllocationStep::CODE
    }

    fn label(&self) -> &str {
        "Розподіл оплати праці за об'єктами витрат"
    }

    fn order(&self) -> u32 {
        31
    }

    fn posts_to(&self) -> &[&str] {
        POSTS_TO
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let policy = ClosingPolicy::for_org(&read, org, period.last_day())?;
        let options = &policy.labor_by_cost_objects;
        let Some(port) = read.app().port::<dyn LaborHours>() else {
            return Ok(StepOutcome::skipped());
        };
        if !by_cost_objects(&read, org, period)? {
            return Ok(StepOutcome::skipped());
        }
        if overhead_distributed_elsewhere(&read, org, period.last_day())? {
            let mut out = StepOutcome::default();
            to_products(&read, port, org, period, &mut out)?;
            if options.is_on() {
                out.diagnostics.push(Diagnostic::from(Notice::new(
                    ClosingNotice::LaborByProduction,
                    "Оплату праці за об'єктами витрат не розподілено: собівартість рахує модуль Виробництво",
                )));
            }
            out.skipped = out.movements.is_empty();
            return Ok(out);
        }
        if !options.is_on() {
            return Ok(StepOutcome::skipped());
        }

        let org_ref = Ref::new(*org);
        let costs = port.costs(&read, org_ref, period)?;
        if costs.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        let rows = port.rows(&read, org_ref, period)?;
        let shares = allocate(&rows, &port.worked(&read, org_ref, period)?, &costs)?;

        let mut out = StepOutcome::default();
        let writer = Writer {
            chart: read.chart()?,
            names: read.names(),
            options,
        };
        for part in &shares.parts {
            out.movements.entry(writer.entry(part)?);
        }
        let bench = rows.iter().any(|r| {
            matches!(
                &r.target,
                LaborTarget::Direction {
                    direction: LaborDirection::Bench,
                    ..
                }
            )
        });
        if bench
            && policy.overhead.normal_hours.is_none()
            && options
                .account_of(LaborDirection::Bench)
                .starts_with(module_sdk_ledger::acc::OVERHEADS.code())
        {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::BenchWithoutCapacity,
                "Є години очікування нового проєкту, а нормальної потужності в обліковій політиці не вказано: вартість незайнятого часу повністю розподіляється на об'єкти витрат",
            )));
        }
        diagnose(&shares, &writer, &mut out);
        out.skipped = out.movements.is_empty() && out.diagnostics.is_empty();
        Ok(out)
    }
}

/// Builds the entries of the step.
struct Writer<'a> {
    chart: Chart,
    names: Names<'a>,
    options: &'a LaborByCostObjects,
}

impl Writer<'_> {
    fn entry(&self, part: &Allocated) -> Result<GlEntry> {
        let production = module_sdk_ledger::acc::PRODUCTION.account();
        let hours = part.hours.format_ua();
        match &part.target {
            LaborTarget::CostObject(object) => {
                Ok(
                    GlEntry::between(production.clone(), production, part.amount)
                        // П3: the set of the pool says nothing about the receiver.
                        .dr_carried(&part.side.regulated())
                        .cr_carried(&part.side)
                        .dr_cost_object(AnyItemRef(object.id()))
                        .internal_turnover()
                        .content(format!(
                            "Розподіл оплати праці за годинами: «{}», {hours}",
                            self.names.opt(Some(&object.id().to_string()))
                        )),
                )
            }
            LaborTarget::Direction {
                direction,
                analytics,
            } => {
                let values = analytics.over(&own_values(&part.side)?);
                Ok(
                    GlEntry::between(self.options.account_of(*direction), production, part.amount)
                        .dr_analytics(&self.chart, &values)
                        .cr_carried(&part.side)
                        .content(format!(
                            "Розподіл оплати праці за годинами: {}, {hours}",
                            direction.label().to_lowercase()
                        )),
                )
            }
            LaborTarget::Unallocated => {
                Err(Error::internal("година без об'єкта витрат не має проводки"))
            }
        }
    }
}

/// The expense item and the division of a side of 23, for the account of a direction.
fn own_values(side: &CarriedSide) -> Result<Analytics> {
    let item = ref_of::<ExpenseItem>(side.sub[0].as_deref())?;
    let division = ref_of::<Division>(side.sub[1].as_deref())?;
    Analytics::of([
        (ExpenseItem::CODE, item.map(|r| r.id())),
        (Division::CODE, division.map(|r| r.id())),
    ])
}

/// What the accountant is told about the step.
fn diagnose(shares: &Shares, writer: &Writer<'_>, out: &mut StepOutcome) {
    let total: Amount = shares.parts.iter().map(|p| p.amount).sum();
    if !total.is_zero() {
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ClosingNotice::LaborAllocated,
            format!(
                "Оплату праці з рахунку 23 розподілено за годинами обліку часу: {}",
                money(total)
            ),
        )));
    }
    for (employee, allocated, worked) in &shares.over {
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ClosingNotice::LaborHoursOverTimesheet,
            format!(
                "«{}»: в обліку часу {}, у табелі {} — перевірте табель (надурочні оплачуються в подвійному розмірі, ст. 106 КЗпП) або документ годин. Витрати розподілено за годинами обліку часу",
                writer.names.opt(Some(&employee.id().to_string())),
                allocated.format_ua(),
                worked.format_ua()
            ),
        )));
    }
    if shares.without_hours.is_positive() {
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ClosingNotice::LaborWithoutHours,
            format!(
                "Оплата праці на рахунку 23 без обліку часу — {}: лишилась без об'єкта витрат",
                money(shares.without_hours)
            ),
        )));
    }
}
