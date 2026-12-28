//! The balance of `consignment.stock_at_agents` of an agent: per item, quantity and amount.

use module_sdk_ledger::kinds::{Contract, Counterparty, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DimValue, Ref};

use crate::documents::common::{Agent, load_agent};
use crate::documents::remainder::ItemQty;
use crate::registers::STOCK_AT_AGENTS;
use crate::registers::stock_at_agents::F;

/// The balance of one item at an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentItem {
    pub item: Ref<Item>,
    pub qty: Qty,
    pub amount: Amount,
}

/// The filter for an agent's place in `consignment.stock_at_agents`: its counterparty, contract and
/// kind.
pub fn place_filter(agent: &Agent) -> DimFilter {
    DimFilter::new()
        .dim(F.counterparty, &agent.counterparty)
        .dim(F.contract, &agent.contract)
        .dim(F.kind, &agent.kind)
}

/// The register key of an agent's place: the counterparty is its first dimension, narrowed by the
/// contract and the kind (one key, not all the agents in the database).
pub fn place_key(agent: &Agent) -> module_sdk_ledger::registers::RegKey {
    module_sdk_ledger::registers::RegKey::of(agent.counterparty.dim_text())
        .eq(F.contract.name(), agent.contract.dim_text())
        .eq(F.kind.name(), agent.kind.dim_text())
}

/// Returns an agent's inventories (its counterparty, contract and kind) at `at`, per item with a
/// positive quantity, ordered by item name.
pub fn agent_items(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    agent: &Agent,
    at: MomentBound,
) -> Result<Vec<AgentItem>> {
    let rows = ctx.key_balance(
        STOCK_AT_AGENTS,
        org,
        at,
        &place_key(agent),
        &[F.item.name()],
    )?;
    let names = ctx.names();
    let mut out: Vec<(String, AgentItem)> = Vec::new();
    for r in rows {
        let Some(item) = Ref::<Item>::from_dim(F.item.name(), r.dim(F.item.name()))? else {
            continue;
        };
        let qty = r.qty(F.qty.name())?;
        if !qty.is_positive() {
            continue;
        }
        out.push((
            names.sort_key(&item.id().to_string()),
            AgentItem {
                item,
                qty,
                amount: r.amount(F.amount.name())?,
            },
        ));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out.into_iter().map(|(_, i)| i).collect())
}

/// The quantity of every item the agent of a contract holds at the end of `date`; `None` when the
/// deal (the counterparty and the contract of a document read as a draft) is not named in full.
pub(crate) fn held_by_agent(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    deal: (Option<Ref<Counterparty>>, Option<Ref<Contract>>),
    date: Date,
) -> Result<Option<Vec<ItemQty>>> {
    let (Some(counterparty), Some(contract)) = deal else {
        return Ok(None);
    };
    let agent = load_agent(ctx, counterparty, contract, date)?;
    let items = agent_items(ctx, org, &agent, MomentBound::end_of_day(date))?;
    Ok(Some(items.into_iter().map(|i| (i.item, i.qty)).collect()))
}
