//! The derived fields of the consignment and processing documents
//! (`module_sdk_ledger::meta::derived`). A derived value is taken by the program from another field
//! or object until the accountant changes it by hand: the expense item of a shortage and of the
//! fee, the fee and its withholding from the contract of commission, the conditional supply flag of
//! a shortage at a processor, the price of a transferred item. The rules are declared on the fields
//! (`derived(rule, &[from])`) and registered here; the recalculation of a type never writes these
//! fields.

use module_sdk_ledger::ReadCtx;
use module_sdk_ledger::core_catalogs::{
    ContractData, ContractVatMode, Predefined, PriceTerms, PriceVat, item_price,
};
use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::kinds::{Contract, ExpenseItem};
use module_sdk_ledger::meta::derived::DeriveScope;
use module_sdk_ledger::meta::derived::offers;
use module_sdk_ledger::meta::derived::or_gone;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, TypedRow};
use serde_json::Value;

use super::codes::GoodsReceipt;
use super::common::{G, contract_kind};
use super::goods_receipt::{GoodsReceiptLine, GoodsReceiptTables};
use super::held_stock::Held;
use crate::model::contract::AgentContractData;
use crate::model::{AgentKind, COMMISSION_FEE};

/// The expense item of a shortage at a commission agent or a processor: «Нестачі і втрати»
/// (рахунок 947).
pub const SHORTAGE_EXPENSE_ITEM: &str = "consignment.shortageExpenseItem";
/// The conditional supply flag of a shortage: on for a shortage at a processor when the
/// organization is a VAT payer (пп. «г» п. 198.5 ПКУ), off at a commission agent (the goods are the
/// organization's until they are sold).
pub const SHORTAGE_CONDITIONAL_SUPPLY: &str = "consignment.shortageConditionalSupply";
/// The expense item for a commission agent's fee: «Комісійна винагорода» (рахунок 93).
pub const FEE_EXPENSE_ITEM: &str = "consignment.feeExpenseItem";
/// A commission agent's fee in %, taken from its contract of commission (ЦКУ ст. 1013 ч. 1).
pub const FEE_PERCENT: &str = "consignment.feePercent";
/// Whether the agent withholds its fee from the proceeds (ЦКУ ст. 1020): yes, unless the accountant
/// says otherwise.
pub const WITHHOLD_FEE: &str = "consignment.withholdFee";
/// Whether the committent pays our fee by a payment of its own, taken from its contract of
/// commission.
pub const FEE_PAID_SEPARATELY: &str = "consignment.feePaidSeparately";
/// The price of a transferred item under the contract of commission: the price of the item
/// (`item.defaultPrice`) in hryvnias, with VAT or without it as «Ціни» of the contract say.
pub const ITEM_PRICE: &str = "consignment.itemPrice";

/// Whether goods of a committent are used ones: as their latest receipt on commission says (п. 189.3
/// ПКУ).
pub const USED_GOODS: &str = "consignment.usedGoods";

/// Returns the id of a predefined item as a field value (`None` if it is not seeded).
fn predefined<K: Kind>(ctx: &ReadCtx<'_>, p: Predefined<K>) -> Result<Option<Value>> {
    Ok(p.find(ctx)?.map(|r| Value::String(r.id().to_string())))
}

/// The card of the contract chosen in `contract`.
fn contract_card(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<CatalogItem>> {
    let Some(id) = s.id("contract") else {
        return Ok(None);
    };
    Ok(ctx
        .catalog_item_opt(&id)?
        .filter(|c| c.catalog_type == Contract::CODE))
}

/// Registers the rules for the derived fields of the module's documents.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.derive_rule(
        SHORTAGE_EXPENSE_ITEM,
        module_sdk_ledger::meta::derived::or_undecided(|ctx: &ReadCtx<'_>, _: &DeriveScope<'_>| {
            predefined(ctx, ExpenseItem::SHORTAGE)
        }),
    );
    m.derive_rule(
        SHORTAGE_CONDITIONAL_SUPPLY,
        or_gone(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            let (Some(org), Some(date)) = (s.org, s.date) else {
                return Ok(None);
            };
            let Some(contract) = contract_card(ctx, s)? else {
                return Ok(None);
            };
            let processor = AgentKind::of_contract_kind(&contract_kind(&contract)?)
                == Some(AgentKind::Processing);
            Ok(Some(Value::Bool(processor && payer(ctx, &org, date)?)))
        }),
    );
    m.derive_rule(
        FEE_EXPENSE_ITEM,
        module_sdk_ledger::meta::derived::or_undecided(|ctx: &ReadCtx<'_>, _: &DeriveScope<'_>| {
            predefined(ctx, COMMISSION_FEE)
        }),
    );
    m.derive_rule(
        FEE_PERCENT,
        offers(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            let Some(contract) = contract_card(ctx, s)? else {
                return Ok(None);
            };
            Ok(Some(module_sdk_ledger::typed::FieldValue::write_value(
                &AgentContractData::of(&contract)?.fee_percent(),
            )))
        }),
    );
    m.derive_rule(
        WITHHOLD_FEE,
        or_gone(|_: &ReadCtx<'_>, _: &DeriveScope<'_>| Ok(Some(Value::Bool(true)))),
    );
    m.derive_rule(
        FEE_PAID_SEPARATELY,
        offers(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            let Some(contract) = contract_card(ctx, s)? else {
                return Ok(None);
            };
            let separately = AgentContractData::of(&contract)?.fee_paid_separately;
            Ok(Some(Value::Bool(separately)))
        }),
    );
    m.derive_rule(USED_GOODS, or_gone(used_goods));
    m.derive_rule(
        ITEM_PRICE,
        offers(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            Ok(transfer_price(ctx, s)?
                .map(|price| module_sdk_ledger::typed::FieldValue::write_value(&price)))
        }),
    );
}

/// The mark «Вживаний товар» of the latest receipt of the item under the contract of commission: a
/// debit of 024 by a posted «Прийняття товарів на комісію». Goods of an opening balance have none.
fn used_goods(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let (Some(org), Some(date), Some(item), Some(contract)) =
        (s.org, s.date, s.id("item"), s.id("committentContract"))
    else {
        return Ok(None);
    };
    let entries = ctx.gl_entries(&EntryQuery {
        org: Some(org),
        to: Some(date),
        account: Some(Held::Goods.account().into()),
        sub_filter: [Some(item.to_string()), None, Some(contract.to_string())],
        ..Default::default()
    })?;
    let receipts = entries
        .iter()
        .rev()
        .filter(|e| e.entry.dr.as_str() == Held::Goods.account());
    for e in receipts {
        let Some(doc) = ctx.document_opt(&e.recorder_id)? else {
            continue;
        };
        if doc.doc_type != GoodsReceipt::CODE {
            continue;
        }
        for row in doc.rows(GoodsReceiptTables::F.goods.name()) {
            if row.read(G.item)?.map(|i| i.id()) == Some(item) {
                let used = row.read_or_default(GoodsReceiptLine::F.used)?;
                return Ok(Some(Value::Bool(used)));
            }
        }
    }
    Ok(Some(Value::Bool(false)))
}

/// The value of [`ITEM_PRICE`].
fn transfer_price(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Price>> {
    let (Some(org), Some(date), Some(item)) = (s.org, s.date, s.id("item")) else {
        return Ok(None);
    };
    let Some(card) = ctx.catalog_item_opt(&item)? else {
        return Ok(None);
    };
    let vat = if payer(ctx, &org, date)? {
        let mode = match contract_card(ctx, s)? {
            Some(contract) => contract.data.read(ContractData::F.vat_mode)?,
            None => None,
        };
        Some(match mode {
            None | Some(ContractVatMode::Included) => PriceVat::Included,
            Some(ContractVatMode::Excluded | ContractVatMode::None | ContractVatMode::Export) => {
                PriceVat::Excluded
            }
        })
    } else {
        None
    };
    let terms = PriceTerms {
        date,
        currency: Currency::UAH,
        vat,
    };
    item_price(ctx, &card, terms)
}

/// Whether the organization is a VAT payer on the date (the tax profile of the core).
fn payer(ctx: &ReadCtx<'_>, org: &Id, date: Date) -> Result<bool> {
    let reads: &dyn module_sdk_ledger::BoundedReads = ctx;
    reads.is_vat_payer(org, date)
}
