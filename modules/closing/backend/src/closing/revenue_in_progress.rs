//! The works and services in progress at a balance date with no revenue recognized: their costs are
//! on 23, the customer has paid an advance (681), and there is no act yet. НП(С)БО 15 п. 10 (НП(С)БО
//! 18 for a construction contract) recognizes the revenue by the stage of completion at the balance
//! date, so without it the year closes with an understated result. The amount is the accountant's
//! estimate: the program names the works, the costs and the advances, and posts nothing.
//!
//! A cost object with a way of recognizing the revenue is left to the step itself
//! ([`super::accrued_revenue`]). A service with the income on 713 or 719 has its revenue recognized: what stays
//! of its costs on 23 is named by the step [`super::services_cost`].

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::object::{AnalyticObject, ClosingMode, cost_object_card};
use module_sdk_ledger::analytics::revenue_methods::RevenueMethod;
use module_sdk_ledger::closing::gl::end_of;
use module_sdk_ledger::core_catalogs::{ItemData, ItemKind, OrgKind};
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{CostObjectKey, KeyRef, ServiceIncome};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref};

use super::accrued_revenue::method_on;
use super::links::account_card;
use crate::domain::format::money;
use crate::queries::services_cost::{balances, net_of, revenue};
use crate::rules::notices::ClosingNotice;

/// The works and the advances a text names; the rest are counted.
const NAMED: usize = 3;

/// The debtor of an advance: the counterparty and the contract as the analytics of 681 keeps them.
type Debtor = (Option<String>, Option<String>);

/// The works in progress whose customer is known (`Some`) or not.
struct Work {
    /// The service or the cost object.
    object: Id,
    name: String,
    costs: Amount,
    customer: Option<Id>,
}

/// The warning about the works in progress at the end of a quarter; `None` if there are none, or if
/// no customer has paid for them.
pub(super) fn revenue_in_progress(
    read: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Option<Notice>> {
    let organization = read.catalog_item_of(Organization::CODE, org)?;
    // A ФОП keeps no accounting and has no balance date (Закон № 996-XIV ч. 1 ст. 2).
    if !period.month().is_multiple_of(3) || OrgKind::of(&organization)? == OrgKind::Fop {
        return Ok(None);
    }
    let mut works = works(read, org, period)?;
    if !works.is_empty() {
        let recognized = on_other_income(read, org, period)?;
        works.retain(|w| !recognized.contains(&w.object));
    }
    if works.is_empty() {
        return Ok(None);
    }

    let advances = advances(read, org, period)?;
    let paid = |w: &Work| {
        advances.keys().any(|(customer, _)| {
            w.customer
                .is_none_or(|c| customer.as_deref() == Some(&c.to_string()))
        })
    };
    let works: Vec<Work> = works.into_iter().filter(paid).collect();
    if works.is_empty() {
        return Ok(None);
    }

    let costs = works
        .iter()
        .map(|w| format!("«{}» — {}", w.name, money(w.costs)));
    let mut debts = Vec::new();
    for ((customer, contract), amount) in &advances {
        if works.iter().any(|w| {
            w.customer
                .is_none_or(|c| customer.as_deref() == Some(&c.to_string()))
        }) {
            debts.push(debt_text(
                read,
                customer.as_deref(),
                contract.as_deref(),
                *amount,
            )?);
        }
    }
    let date = period.last_day();
    Ok(Some(
        Notice::new(
            ClosingNotice::RevenueInProgress,
            format!(
                "Роботи й послуги на {} тривають, а доходу за ними не визнано. Витрати на рахунку 23: {}. Одержано авансів (681): {}. Фінансовий результат може бути занижений",
                format_date_ua(date),
                listed(costs),
                listed(debts.into_iter())
            ),
        )
        .cause("Дохід від послуг визнають за ступенем завершеності на дату балансу, якщо результат операції можна достовірно оцінити (НП(С)БО 15 п. 10); за будівельним контрактом — НП(С)БО 18. Витрати на 23 без доходу у фінансовий результат не входять")
        .link(account_card(
            org,
            period.first_day(),
            date,
            acc::PRODUCTION.code(),
        )),
    ))
}

/// The services and the cost objects with costs on 23 and no revenue from the start.
fn works(read: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Vec<Work>> {
    let balances = balances(read, org, end_of(period))?;
    if balances.is_empty() {
        return Ok(Vec::new());
    }
    let (revenues, _) = revenue(read, org, period)?;

    let mut out = Vec::new();
    for (key, rows) in &balances {
        let costs = net_of(rows);
        let earned = revenues.get(key).is_some_and(|r| r.to_date.is_positive());
        if !costs.is_positive() || earned {
            continue;
        }
        out.extend(work(read, org, key, costs, period)?);
    }
    // The largest first; equal ones stay in the order of the objects.
    out.sort_by_key(|w| std::cmp::Reverse(w.costs));
    Ok(out)
}

/// The services and the cost objects sold with the income on 713 or 719, from the start; without the
/// module of the sales there are none.
fn on_other_income(read: &ReadCtx<'_>, org: &Id, period: Period) -> Result<BTreeSet<Id>> {
    match read.port::<dyn ServiceIncome>() {
        Some(sales) => sales.on_other_income(read, org, period.last_day()),
        None => Ok(BTreeSet::new()),
    }
}

/// The work with its `costs`, when `key` is a service or a cost object with a customer whose
/// revenue goes by the acts; `None` for a product, a capitalized development and the pool.
fn work(
    read: &ReadCtx<'_>,
    org: &Id,
    key: &CostObjectKey,
    costs: Amount,
    period: Period,
) -> Result<Option<Work>> {
    match key.of() {
        KeyRef::CostObject(id) => {
            let object: Ref<AnalyticObject> = Ref::new(*id);
            let Some(card) = cost_object_card(read, object)? else {
                return Ok(None);
            };
            let customer = card.data.customer.map(|c| c.id());
            let by_acts = method_on(read, Ref::new(*org), object, period.last_day())?
                == RevenueMethod::ByActs;
            let of_contract = card.data.closing_mode != Some(ClosingMode::Capitalized);
            Ok(
                (customer.is_some() && by_acts && of_contract).then_some(Work {
                    object: *id,
                    name: card.name,
                    costs,
                    customer,
                }),
            )
        }
        KeyRef::Item(item) => {
            let id = module_sdk_ledger::stored_subconto(
                read.app(),
                "item",
                Some(acc::PRODUCTION.code()),
                Some(item),
            )?;
            let Some(id) = id else { return Ok(None) };
            let Some(card) = read.catalog_item_opt(&id)? else {
                return Ok(None);
            };
            let kind = card.data_draft::<ItemData>().strict()?.kind;
            Ok((kind == Some(ItemKind::Service)).then_some(Work {
                object: id,
                name: card.name,
                costs,
                customer: None,
            }))
        }
        KeyRef::Pool => Ok(None),
    }
}

/// The advances received at the end of the month by customer and contract.
fn advances(read: &ReadCtx<'_>, org: &Id, period: Period) -> Result<BTreeMap<Debtor, Amount>> {
    let mut out: BTreeMap<Debtor, Amount> = BTreeMap::new();
    let query = AccountQuery::new(acc::ADVANCES_RECEIVED.code()).by_subconto(2);
    for row in read.account_balance(org, &query, end_of(period))? {
        let [customer, contract, _] = &row.sub;
        *out.entry((customer.clone(), contract.clone())).or_default() -= row.net();
    }
    out.retain(|_, amount| amount.is_positive());
    Ok(out)
}

fn debt_text(
    read: &ReadCtx<'_>,
    customer: Option<&str>,
    contract: Option<&str>,
    amount: Amount,
) -> Result<String> {
    let name = |id: Option<&str>| match id {
        Some(id) => read.repr(id),
        None => Ok("не вказано".to_string()),
    };
    Ok(format!(
        "{}, договір «{}» — {}",
        name(customer)?,
        name(contract)?,
        money(amount)
    ))
}

/// The first items of a list, and how many more there are.
fn listed(items: impl ExactSizeIterator<Item = String>) -> String {
    let rest = items.len().saturating_sub(NAMED);
    let mut named: Vec<String> = items.take(NAMED).collect();
    if rest > 0 {
        named.push(format!("ще {rest}"));
    }
    named.join("; ")
}
