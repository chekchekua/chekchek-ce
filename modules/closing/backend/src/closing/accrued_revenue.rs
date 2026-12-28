//! `closing.accrued_revenue` (41): the revenue of the services provided and not closed by an act yet
//! (НП(С)БО 15 «Дохід» п. 10–14), for the cost objects whose way of recognizing the revenue is not «За
//! актами» (`module_sdk_ledger::analytics::revenue_methods`). It runs after the allocation of the
//! overheads (40), because the stage of completion goes by all the costs of the object, and before the
//! cost of services (42), which takes the revenue it posts.
//!
//! The formula is [`crate::domain::earned_revenue`]: two cumulative corrections, of which the step
//! posts the change of the month.
//!
//! * Earned over the billed: Дт 361 (a nonresident: 362) Кт 703 [the object; the service of the
//!   accrued revenue] (НП(С)БО 10 п. 6: the receivable is recognized with the revenue; the account is a
//!   reading of it). The side of the customer has no contract: that is the mark
//!   «нараховано без акта». Settlements by a contract, payments and advances never touch it, and an act
//!   or a statement of reconciliation does not show it.
//! * Billed over the earned: Дт 703 Кт 681 (a provisional decision), with a warning.
//!
//! At the end of a quarter the step also names the works in progress whose revenue nobody has
//! recognized ([`super::revenue_in_progress`]), with any way of costing.
//!
//! Neither has VAT or a VAT event: the liability arises by the payment or by the document of the
//! supply (ПКУ п. 187.1), not by an entry of the closing.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::analytics::object::{
    AnalyticObject, AnalyticObjectData, ObjectState, cost_object_card,
};
use module_sdk_ledger::analytics::prices::price_at;
use module_sdk_ledger::analytics::revenue_methods::{
    Dated, MethodRecord, RevenueMethod, estimates, in_force, methods, objects,
};
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::closing::gl::end_of;
use module_sdk_ledger::kernel::{Hours, Valued};
use module_sdk_ledger::kinds::{Counterparty, Item, Organization};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{CostObjectKey, LaborHours, LaborTarget, counted_object_key};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{SettlementAccounts, SettlementMove, Side, foreign_accounts};
use module_sdk_ledger::typed::{Account, AnyItemRef, Kind, Ref};

use super::overhead_allocation::overhead_distributed_elsewhere;
use super::revenue_in_progress::revenue_in_progress;
use crate::domain::earned_revenue::{
    Corrections, billed_over_earned, by_stage, hourly_since, of_hours, recoverable,
};
use crate::domain::format::money;
use crate::model::changed_rules::{COST_OBJECTS, by_cost_objects};
use crate::queries::services_cost::{
    Movements23, ObjectRevenue, OwnCorrections, balances, corrections, movements, net_of, revenue,
};
use crate::rules::notices::ClosingNotice;

pub struct AccruedRevenue;

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.accrued_revenue` (41).
    pub AccruedRevenueStep = "closing.accrued_revenue"
);

const POSTS_TO: &[&str] = &[
    acc::DOMESTIC_CUSTOMERS.code(),
    acc::FOREIGN_CUSTOMERS.code(),
    acc::ADVANCES_RECEIVED.code(),
    acc::REVENUE_SERVICES.code(),
];

/// The way the revenue of `object` is recognized on `date`; without a record, by the acts.
pub fn method_on(
    ctx: &dyn PostingReads,
    org: Ref<Organization>,
    object: Ref<AnalyticObject>,
    date: NaiveDate,
) -> Result<RevenueMethod> {
    let methods = methods(ctx, &org.id(), AnyItemRef(object.id()))?;
    Ok(method_of(&methods, date))
}

/// The method in force on `date`: by the acts until another one is chosen.
fn method_of(history: &[Dated<MethodRecord>], date: NaiveDate) -> RevenueMethod {
    match in_force(history, date) {
        Some(m) => m.value.revenue_method,
        None => RevenueMethod::ByActs,
    }
}

impl ClosingStep for AccruedRevenue {
    fn version(&self) -> u32 {
        1
    }
    fn added_by_rule(&self) -> Option<&'static str> {
        Some(COST_OBJECTS.code)
    }
    fn code(&self) -> &str {
        AccruedRevenueStep::CODE
    }

    fn label(&self) -> &str {
        "Нарахування доходу без акта"
    }

    fn order(&self) -> u32 {
        41
    }

    fn posts_to(&self) -> &[&str] {
        POSTS_TO
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let mut out = StepOutcome::default();
        out.diagnostics
            .extend(revenue_in_progress(&read, org, period)?.map(Diagnostic::from));
        let with_method = objects(&read, org)?;
        let not_chosen = without_method(&read, org, period, &with_method)?;
        if (with_method.is_empty() && not_chosen.is_empty())
            || !by_cost_objects(&read, org, period)?
        {
            out.skipped = out.diagnostics.is_empty();
            return Ok(out);
        }

        let month = Month::load(&read, org, period)?;
        if overhead_distributed_elsewhere(&read, org, period.last_day())? {
            for id in with_method {
                month.name_not_accrued(&id, &mut out)?;
            }
            out.skipped = out.diagnostics.is_empty();
            return Ok(out);
        }
        for object in &not_chosen {
            month.remind_of_method(object, &mut out);
        }
        for id in with_method {
            month.accrue(&id, &mut out)?;
        }
        out.skipped = out.movements.is_empty() && out.diagnostics.is_empty();
        Ok(out)
    }
}

/// The cost objects with hours in the month and a customer in the card for which nobody has chosen
/// how the revenue is recognized: a contract entered before the step existed, or a new one.
fn without_method(
    read: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    with_method: &[Id],
) -> Result<Vec<Object>> {
    let Some(port) = read.app().port::<dyn LaborHours>() else {
        return Ok(Vec::new());
    };
    let ids: BTreeSet<Id> = port
        .rows(read, Ref::new(*org), period)?
        .iter()
        .filter_map(|r| match r.target {
            LaborTarget::CostObject(object) => Some(object.id()),
            LaborTarget::Direction { .. } | LaborTarget::Unallocated => None,
        })
        .filter(|id| !with_method.contains(id))
        .collect();
    let mut out = Vec::new();
    for id in ids {
        if let Some(object) = Object::read(read, id)?
            && object.data.customer.is_some()
        {
            out.push(object);
        }
    }
    Ok(out)
}

/// What the step reads once for all the objects.
struct Month<'a, 'c> {
    read: &'a ReadCtx<'c>,
    org: &'a Id,
    period: Period,
    chart: Chart,
    accounts: SettlementAccounts,
    moves: Movements23,
    balance: BTreeMap<CostObjectKey, Amount>,
    revenues: BTreeMap<CostObjectKey, ObjectRevenue>,
    /// What the step posted in the earlier months.
    own: BTreeMap<CostObjectKey, OwnCorrections>,
}

/// An object of the step with its card.
struct Object {
    id: Id,
    name: String,
    data: AnalyticObjectData,
    key: CostObjectKey,
}

impl Object {
    fn read(read: &ReadCtx<'_>, id: Id) -> Result<Option<Self>> {
        Ok(cost_object_card(read, Ref::new(id))?.map(|card| Object {
            id,
            name: card.name,
            data: card.data,
            key: counted_object_key(Some(Ref::new(id)), None),
        }))
    }
}

/// The customer and the service the revenue of an object is accrued to.
struct Sides {
    customer: Ref<Counterparty>,
    debt: Account,
    service: Ref<Item>,
}

impl<'a, 'c> Month<'a, 'c> {
    fn load(read: &'a ReadCtx<'c>, org: &'a Id, period: Period) -> Result<Self> {
        let to = period.last_day();
        let (revenues, _) = revenue(read, org, period)?;
        Ok(Month {
            read,
            org,
            period,
            chart: read.chart()?,
            accounts: SettlementAccounts::for_org(read, org, to)?,
            moves: movements(read, org, to)?,
            balance: balances(read, org, end_of(period))?
                .into_iter()
                .map(|(key, rows)| (key, net_of(&rows)))
                .collect(),
            revenues,
            own: corrections(read, org, to, AccruedRevenueStep::CODE)?,
        })
    }

    /// The acts of the month do not show whether the hours are billed: only an object without a
    /// revenue in the month is named.
    fn remind_of_method(&self, object: &Object, out: &mut StepOutcome) {
        if self
            .revenues
            .get(&object.key)
            .is_some_and(|r| r.month.is_positive())
        {
            return;
        }
        out.diagnostics.push(
            Diagnostic::from(Notice::new(
                ClosingNotice::RevenueMethodNotChosen,
                format!(
                    "«{}»: за місяць є години, а доходу немає і спосіб визнання доходу не обрано",
                    object.name
                ),
            ))
            .cause("Дохід за надані послуги визнають на дату балансу, навіть якщо акт підпишуть наступного місяця, коли договір дає право на оплату наданого (НП(С)БО 15 п. 10)")
            .link(card_of(object)),
        );
    }

    /// Posts the change of the corrections of an object.
    fn accrue(&self, id: &Id, out: &mut StepOutcome) -> Result<()> {
        let Some(object) = Object::read(self.read, *id)? else {
            return Ok(());
        };
        let Some(change) = self.change(&object, out)? else {
            return Ok(());
        };
        if change.is_zero() {
            return Ok(());
        }
        let Some(sides) = self.sides(&object, out)? else {
            return Ok(());
        };
        self.post(&object, &sides, change, out)
    }

    /// With the production module at work the step posts nothing: it names the revenue of an object
    /// that the accountant has to accrue.
    fn name_not_accrued(&self, id: &Id, out: &mut StepOutcome) -> Result<()> {
        let Some(object) = Object::read(self.read, *id)? else {
            return Ok(());
        };
        // The errors about the card would stop a month that the step does not work in.
        let mut unposted = StepOutcome::default();
        let why = match self.change(&object, &mut unposted)? {
            Some(change) if change.is_zero() => return Ok(()),
            Some(_) if self.in_currency(&object)? => {
                "договір у валюті, суму порахуйте за курсом".to_string()
            }
            Some(change) => {
                let settled = change.accrued - change.deferred;
                if settled.is_negative() {
                    format!("акти перевищили зароблений дохід на {}", money(-settled))
                } else {
                    format!("зароблено понад акти {}", money(settled))
                }
            }
            None => {
                "суму не пораховано, бо немає ціни об'єкта витрат чи очікуваних загальних витрат"
                    .to_string()
            }
        };

        out.diagnostics.push(
            Diagnostic::from(Notice::new(
                ClosingNotice::RevenueNotAccruedByProduction,
                format!(
                    "«{}»: дохід без акта не скориговано, собівартість рахує модуль «Виробництво» — {why}",
                    object.name
                ),
            ))
            .link(card_of(&object)),
        );
        Ok(())
    }

    /// The change of the corrections of an object in the month; `None` when its data is not enough.
    fn change(&self, object: &Object, out: &mut StepOutcome) -> Result<Option<Corrections>> {
        let to = self.period.last_day();
        let history = methods(self.read, self.org, AnyItemRef(object.id))?;
        let method = method_of(&history, to);
        let before = self
            .own
            .get(&object.key)
            .map_or_else(Corrections::default, |own| own.total());
        if method == RevenueMethod::ByActs && before.is_zero() {
            return Ok(Some(Corrections::default()));
        }

        let target = self.target(object, method, &history, out)?;
        Ok(target.map(|now| Corrections {
            accrued: now.accrued - before.accrued,
            deferred: now.deferred - before.deferred,
        }))
    }

    /// Whether the contract of the object is in a foreign currency.
    fn in_currency(&self, object: &Object) -> Result<bool> {
        let Some(contract) = object.data.contract else {
            return Ok(false);
        };
        let currency = module_sdk_ledger::fx::contract_currency_of(self.read, &contract.id())?;
        Ok(!currency.is_uah())
    }

    /// The corrections at the end of the month; `None` when the data of the object is not enough
    /// (the step has named what is missing).
    fn target(
        &self,
        object: &Object,
        method: RevenueMethod,
        history: &[Dated<MethodRecord>],
        out: &mut StepOutcome,
    ) -> Result<Option<Corrections>> {
        let to = self.period.last_day();
        let any = AnyItemRef(object.id);
        let price = price_at(self.read, self.org, any, to)?;
        let (earned, billed) = match method {
            RevenueMethod::ByActs => return Ok(Some(Corrections::default())),
            RevenueMethod::StageOfCompletion => {
                let expected = estimates(self.read, self.org, any)?;
                let expected = in_force(&expected, to).map(|e| e.value.expected_costs);
                let (Some(price), Some(expected)) = (price, expected) else {
                    out.diagnostics.push(incomplete(
                        object,
                        "для доходу за ступенем завершеності потрібні ціна об'єкта витрат і очікувані загальні витрати (НП(С)БО 15 п. 10, 11)",
                    ));
                    return Ok(None);
                };
                let completed = object.data.state == ObjectState::Finished
                    && object.data.completed_on.is_none_or(|d| d <= to);
                let earned = by_stage(price, self.incurred(object), expected, completed);
                (earned, self.billed(object, None))
            }
            RevenueMethod::RecoverableCosts => (
                recoverable(price, self.incurred(object)),
                self.billed(object, None),
            ),
            RevenueMethod::Hourly => {
                let Some(since) = hourly_since(history, to) else {
                    return Ok(Some(Corrections::default()));
                };
                (
                    self.by_hours(object, since, history)?,
                    self.billed(object, Some(since.from)),
                )
            }
        };

        let mut now = Corrections::of(earned, billed);
        if now.deferred.is_positive() {
            out.diagnostics
                .push(billed_ahead(object, method, now.deferred));
            // The customer accepted the act of an hourly contract: the hours or the price differ,
            // and there is no work ahead to defer the revenue to.
            if method == RevenueMethod::Hourly {
                now.deferred = Amount::ZERO;
            }
        }
        Ok(Some(now))
    }

    /// The costs of the object from the start: what is on 23 and what went to 90.
    fn incurred(&self, object: &Object) -> Amount {
        let moves = self.moves.by_key.get(&object.key);
        let written = moves.into_iter().flat_map(|m| m.written.values());
        let left = self.balance.get(&object.key);
        left.into_iter().chain(written).copied().sum()
    }

    /// The revenue by the documents, without the own corrections of the step, from the month of
    /// `since` or from the start.
    fn billed(&self, object: &Object, since: Option<NaiveDate>) -> Amount {
        let from = |by_month: &BTreeMap<NaiveDate, Amount>| -> Amount {
            by_month
                .iter()
                .filter(|(month, _)| since.is_none_or(|s| **month >= s))
                .map(|(_, a)| *a)
                .sum()
        };
        let all = match self.revenues.get(&object.key) {
            Some(r) => from(&r.by_month),
            None => Amount::ZERO,
        };
        match self.own.get(&object.key) {
            Some(own) => all - from(&own.accrued) + from(&own.deferred),
            None => all,
        }
    }

    /// The hours of every month from `since` × the price of an hour in force in it, with what was
    /// provided and not billed before.
    fn by_hours(
        &self,
        object: &Object,
        since: &Dated<MethodRecord>,
        history: &[Dated<MethodRecord>],
    ) -> Result<Amount> {
        let mut earned = match since.value.unbilled_before {
            Some(before) => before,
            None => Amount::ZERO,
        };
        let Some(port) = self.read.app().port::<dyn LaborHours>() else {
            return Ok(earned);
        };
        let mut period = Period::of(since.from);
        while period <= self.period {
            let price = in_force(history, period.last_day()).and_then(|m| m.value.hour_price);
            if let Some(price) = price {
                let hours: Hours = port
                    .rows(self.read, Ref::new(*self.org), period)?
                    .iter()
                    .filter(|r| r.target == LaborTarget::CostObject(Ref::new(object.id)))
                    .map(|r| r.hours)
                    .sum();
                earned += of_hours(hours, price);
            }
            period = period.next();
        }
        Ok(earned)
    }

    /// The analytics of the entries; `None` when the card lacks it or the contract is in a foreign
    /// currency (the step has said so).
    fn sides(&self, object: &Object, out: &mut StepOutcome) -> Result<Option<Sides>> {
        let (Some(customer), Some(service)) =
            (object.data.customer, object.data.accrued_revenue_item)
        else {
            out.diagnostics.push(incomplete(
                object,
                "вкажіть у картці замовника і послугу нарахованого доходу",
            ));
            return Ok(None);
        };
        if self.in_currency(object)? {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::AccruedRevenueCurrency,
                format!(
                    "«{}»: договір у валюті — дохід без акта закриття не нараховує, нарахуйте його бухгалтерською довідкою за курсом на кінець місяця",
                    object.name
                ),
            )));
            return Ok(None);
        }
        let foreign = foreign_accounts(self.read, &customer.id())?;
        Ok(Some(Sides {
            customer,
            debt: Account::parse(self.accounts.debt(Side::Customer, foreign), &self.chart)?,
            service,
        }))
    }

    fn post(
        &self,
        object: &Object,
        sides: &Sides,
        change: Corrections,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let revenue = || acc::REVENUE_SERVICES.account();
        let service = Analytics::of([(Item::CODE, Some(sides.service.id()))])?;
        // The mark «нараховано без акта»: the customer without a contract.
        let customer = Analytics::of([(Counterparty::CODE, Some(sides.customer.id()))])?;

        if !change.accrued.is_zero() {
            out.movements.entry(
                GlEntry::between(sides.debt.clone(), revenue(), change.accrued)
                    .dr_analytics(&self.chart, &customer)
                    .cr_analytics(&self.chart, &service)
                    .cr_cost_object(AnyItemRef(object.id))
                    .content(format!("Дохід без акта: «{}»", object.name)),
            );
        }
        if !change.deferred.is_zero() {
            out.movements.entry(
                GlEntry::between(revenue(), billed_over_earned(), change.deferred)
                    .dr_analytics(&self.chart, &service)
                    .dr_cost_object(AnyItemRef(object.id))
                    .cr_analytics(&self.chart, &customer)
                    .content(format!("Акти понад зароблений дохід: «{}»", object.name)),
            );
        }

        let settled = change.accrued - change.deferred;
        if !settled.is_zero() {
            let sign = if settled.is_negative() { -1 } else { 1 };
            SettlementMove::typed(Side::Customer, Some(sides.customer), None)
                .sign(sign)
                .valued(Valued::in_uah(settled.abs()))
                .post(&mut out.movements);
        }
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ClosingNotice::RevenueAccrued,
            format!(
                "«{}»: дохід без акта за місяць {}",
                object.name,
                money(settled)
            ),
        )));
        Ok(())
    }
}

fn card_of(object: &Object) -> Link {
    Link::Catalog {
        catalog_type: AnalyticObject::CODE.to_string(),
        id: object.id,
    }
}

fn incomplete(object: &Object, what: &str) -> Diagnostic {
    Diagnostic::from(Notice::new(
        ClosingNotice::AccruedRevenueIncomplete,
        format!("«{}»: {what}", object.name),
    ))
    .link(card_of(object))
}

fn billed_ahead(object: &Object, method: RevenueMethod, over: Amount) -> Diagnostic {
    let check = if method == RevenueMethod::Hourly {
        "перевірте години обліку часу або ціну години"
    } else {
        "перевірте очікувані загальні витрати або спосіб визнання доходу; різницю показано на рахунку 681"
    };
    Diagnostic::from(Notice::new(
        ClosingNotice::BilledAheadOfRevenue,
        format!(
            "«{}»: акти перевищили зароблений дохід на {} — {check}",
            object.name,
            money(over)
        ),
    ))
    .link(card_of(object))
}
