//! The ports the module provides: the explanation of the 643 debit on contracts with a commission
//! agent (`module_sdk_ledger::ports::VatLiabilityExplainer`), so that the VAT control of the books
//! does not report the VAT of goods still at the agent. The goods used in exempt transfers on
//! commission (`module_sdk_ledger::ports::ExemptGoods`), for Д4 of the VAT return. The money of the
//! goods of committents (`module_sdk_ledger::ports::CommittentProceeds`), for the income of a
//! commission agent.

mod committent_proceeds;
mod exempt_goods;
mod goods_flows;
mod vat_liability;

use module_sdk_ledger::prelude::*;

pub use vat_liability::GoodsAtAgents;

/// Provides the module's ports.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::ports::VatLiabilityExplainer>(GoodsAtAgents);
    m.contribute::<dyn module_sdk_ledger::ports::ExemptGoods>(exempt_goods::TransferredExemptGoods);
    m.contribute::<dyn module_sdk_ledger::ports::GoodsFlows>(goods_flows::AgentFlows);
    m.contribute::<dyn module_sdk_ledger::ports::CommittentProceeds>(
        committent_proceeds::GoodsOfCommittents,
    );
}
