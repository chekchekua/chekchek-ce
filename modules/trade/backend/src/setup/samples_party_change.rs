//! Sample documents for replacing a party to an obligation, for the print samples
//! (`ledgerd print-samples`), made on demand (`module_sdk_ledger::print::samples::on_demand`): a
//! demo year has no «Переведення боргу», «Відступлення права вимоги», «Правонаступництво
//! контрагента», «Вимога про повернення переплати», «Коригування боргу», «Визнання боргу» or
//! «Списання кредиторської заборгованості». The samples are drafts dated 30 December of
//! the year, «на підставі» the latest sale of the year (its buyer and contract), with another buyer
//! of the database as the new party. A draft prints like a posted document and needs no debt on the
//! date. Every call goes through the RPC methods the clients use; the server runs the builder in a
//! savepoint it rolls back.

use std::collections::BTreeMap;

use chrono::Datelike;

use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use serde::Serialize;

use crate::documents::claim_assignment::{AssignmentRole, ClaimAssignmentHeader};
use crate::documents::codes::{
    CLAIM_ASSIGNMENT, DEBT_ACKNOWLEDGEMENT, DEBT_ADJUSTMENT, DEBT_TRANSFER, PAYABLE_WRITE_OFF,
    REFUND_DEMAND, SALES_INVOICE, SUCCESSION, SUPPLIER_INVOICE,
};
use crate::documents::debt_acknowledgement::DebtAcknowledgementHeader;
use crate::documents::debt_adjustment::DebtAdjustmentHeader;
use crate::documents::debt_transfer::{DebtTransferHeader, DebtTransferRole};
use crate::documents::payable_write_off::{
    PayableRow, PayableWriteOffHeader, PayableWriteOffTables,
};
use crate::documents::refund_demand::RefundDemandHeader;
use crate::documents::sales_invoice::model::SalesInvoiceHeader;
use crate::documents::succession::{Reorganization, SuccessionHeader};
use crate::documents::supplier_invoice::SupplierInvoiceHeader;

/// The builder (to `module_sdk_ledger::print::samples::Samples`, on demand).
pub(crate) fn sample() -> module_sdk_ledger::print::samples::SampleSet {
    module_sdk_ledger::print::samples::on_demand(
        &[
            DEBT_TRANSFER,
            CLAIM_ASSIGNMENT,
            SUCCESSION,
            REFUND_DEMAND,
            DEBT_ADJUSTMENT,
            DEBT_ACKNOWLEDGEMENT,
            PAYABLE_WRITE_OFF,
            SUPPLIER_INVOICE,
        ],
        samples,
    )
}

/// The params of `catalog.list`.
#[derive(Serialize)]
struct CatalogList {
    #[serde(rename = "type")]
    catalog_type: &'static str,
    limit: u32,
}

/// The params of `doc.new`, «на підставі» or not.
#[derive(Serialize)]
struct New<'a> {
    #[serde(rename = "type")]
    doc_type: &'static str,
    org: Id,
    date: Date,
    #[serde(rename = "basedOn", skip_serializing_if = "Option::is_none")]
    based_on: Option<&'a Value>,
}

/// The params of `doc.save`, a draft.
#[derive(Serialize)]
struct Save<'a> {
    doc: &'a Value,
    post: bool,
}

/// A new document of `doc_type` on `date` (from `doc.new`).
fn new(
    ctx: &mut WriteCtx<'_>,
    doc_type: &'static str,
    org: Id,
    date: Date,
    based_on: Option<&Value>,
) -> Result<Value> {
    let params = New {
        doc_type,
        org,
        date,
        based_on,
    };
    ctx.call_method("doc.new", serde_json::to_value(params)?)
}

/// Saves a draft, its id.
fn save(ctx: &mut WriteCtx<'_>, doc: &Value) -> Result<Id> {
    let saved = ctx.call_method("doc.save", serde_json::to_value(Save { doc, post: false })?)?;
    module_sdk_ledger::print::samples::id_of(&saved)
}

fn samples(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<BTreeMap<&'static str, Id>> {
    let mut out = BTreeMap::new();
    let Some(sale) =
        module_sdk_ledger::print::samples::posted(ctx, org, SALES_INVOICE, Some(false), 1)?
            .into_iter()
            .next()
    else {
        return Ok(out);
    };
    let sale = module_sdk_ledger::print::samples::document(ctx, &sale["id"])?;
    let buyer = sale["header"][SalesInvoiceHeader::F.counterparty.name()].clone();
    // Another counterparty with a contract: the new party of the samples.
    let params = CatalogList {
        catalog_type: Contract::CODE,
        limit: 1000,
    };
    let contracts = ctx.call_method("catalog.list", serde_json::to_value(params)?)?;
    let by = ContractData::F.counterparty.name();
    let Some(other) = contracts["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["data"][by] != buyer && c["data"][by].is_string())
        .cloned()
    else {
        return Ok(out);
    };
    let (party, contract) = (other["data"][by].clone(), other["id"].clone());
    let date = Date::from_ymd_opt(year, 12, 30)
        .ok_or_else(|| Error::internal("зразок заміни сторони: некоректна дата"))?;

    let t = DebtTransferHeader::F;
    let mut transfer = new(ctx, DEBT_TRANSFER, org, date, Some(&sale["id"]))?;
    transfer["header"][t.role.name()] = Value::from(DebtTransferRole::Creditor.code());
    transfer["header"][t.new_counterparty.name()] = party.clone();
    transfer["header"][t.new_contract.name()] = contract.clone();
    transfer["header"][t.amount.name()] = Value::from("1200");
    transfer["header"][t.transfer_agreement.name()] =
        Value::from(format!("№ ПБ-1 від 30.12.{year}"));
    out.insert(DEBT_TRANSFER, save(ctx, &transfer)?);

    let a = ClaimAssignmentHeader::F;
    let mut assignment = new(ctx, CLAIM_ASSIGNMENT, org, date, Some(&sale["id"]))?;
    assignment["header"][a.role.name()] = Value::from(AssignmentRole::Assignor.code());
    assignment["header"][a.new_counterparty.name()] = party.clone();
    assignment["header"][a.amount.name()] = Value::from("1200");
    assignment["header"][a.price.name()] = Value::from("1100");
    assignment["header"][a.assignment_agreement.name()] =
        Value::from(format!("№ ВВ-1 від 30.12.{year}"));
    out.insert(CLAIM_ASSIGNMENT, save(ctx, &assignment)?);

    // The buyer of the sale and its contract: a draft prints in the contract currency.
    let r = RefundDemandHeader::F;
    let mut demand = new(ctx, REFUND_DEMAND, org, date, None)?;
    demand["header"][r.counterparty.name()] = buyer.clone();
    demand["header"][r.contract.name()] =
        sale["header"][SalesInvoiceHeader::F.contract.name()].clone();
    demand["header"][r.cur_amount.name()] = Value::from("300");
    demand["header"][r.party_document.name()] =
        Value::from(format!("Вимога покупця № 12 від 29.12.{year}"));
    demand["header"][r.refund_details.name()] =
        Value::from("UA213223130000026007233566001, АТ «Перший Банк»");
    out.insert(REFUND_DEMAND, save(ctx, &demand)?);

    by_contract(ctx, org, date, &sale, &contracts["items"], &mut out)?;

    let s = SuccessionHeader::F;
    let mut succession = new(ctx, SUCCESSION, org, date, None)?;
    succession["header"][s.counterparty.name()] = buyer;
    succession["header"][s.successor.name()] = party;
    succession["header"][s.reorganization.name()] = Value::from(Reorganization::Accession.code());
    succession["header"][s.basis.name()] =
        Value::from(format!("Передавальний акт від 20.12.{year}"));
    out.insert(SUCCESSION, save(ctx, &succession)?);
    Ok(out)
}

/// The samples of the documents about the settlements by contract, in which the party stays: the
/// buyer of `sale` with its contract, and a supplier among `contracts`.
fn by_contract(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    date: Date,
    sale: &Value,
    contracts: &Value,
    out: &mut BTreeMap<&'static str, Id>,
) -> Result<()> {
    let buyer = &sale["header"][SalesInvoiceHeader::F.counterparty.name()];
    let contract = &sale["header"][SalesInvoiceHeader::F.contract.name()];
    let year = date.year();

    let a = DebtAdjustmentHeader::F;
    let mut adjustment = new(ctx, DEBT_ADJUSTMENT, org, date, None)?;
    adjustment["header"][a.counterparty.name()] = buyer.clone();
    adjustment["header"][a.contract.name()] = contract.clone();
    adjustment["header"][a.target_contract.name()] = contract.clone();
    adjustment["header"][a.amount.name()] = Value::from("1200");
    adjustment["header"][a.basis.name()] =
        Value::from(format!("Додаткова угода № 1 від 30.12.{year}"));
    out.insert(DEBT_ADJUSTMENT, save(ctx, &adjustment)?);

    let k = DebtAcknowledgementHeader::F;
    let mut acknowledgement = new(ctx, DEBT_ACKNOWLEDGEMENT, org, date, None)?;
    acknowledgement["header"][k.counterparty.name()] = buyer.clone();
    acknowledgement["header"][k.contract.name()] = contract.clone();
    acknowledgement["header"][k.acknowledged_on.name()] = serde_json::to_value(date)?;
    acknowledgement["header"][k.amount.name()] = Value::from("1200");
    acknowledgement["header"][k.evidence.name()] =
        Value::from(format!("Акт звірки від 30.12.{year}"));
    out.insert(DEBT_ACKNOWLEDGEMENT, save(ctx, &acknowledgement)?);

    let c = ContractData::F;
    let Some(purchase) = contracts
        .as_array()
        .into_iter()
        .flatten()
        .find(|i| i["data"][c.kind.name()] == "PURCHASE")
    else {
        return Ok(());
    };
    let i = SupplierInvoiceHeader::F;
    let mut invoice = new(ctx, SUPPLIER_INVOICE, org, date, None)?;
    invoice["header"][i.counterparty.name()] = purchase["data"][c.counterparty.name()].clone();
    invoice["header"][i.contract.name()] = purchase["id"].clone();
    invoice["header"][i.supplier_number.name()] = Value::from("РФ-118");
    out.insert(SUPPLIER_INVOICE, save(ctx, &invoice)?);

    let (h, r) = (PayableWriteOffHeader::F, PayableRow::F);
    let mut row = serde_json::Map::new();
    row.insert(
        r.counterparty.name().into(),
        purchase["data"][c.counterparty.name()].clone(),
    );
    row.insert(r.contract.name().into(), purchase["id"].clone());
    row.insert(r.amount.name().into(), Value::from("1200"));
    row.insert(
        r.evidence.name().into(),
        Value::from(format!("Накладна № 7 від 05.10.{}", year - 4)),
    );
    let mut write_off = new(ctx, PAYABLE_WRITE_OFF, org, date, None)?;
    write_off["header"][h.inventory_act.name()] = Value::from(format!("№ 1 від 28.12.{year}"));
    write_off["header"][h.order.name()] = Value::from(format!("№ 15 від 30.12.{year}"));
    write_off["tables"][PayableWriteOffTables::F.payables.name()] =
        Value::Array(vec![Value::Object(row)]);
    out.insert(PAYABLE_WRITE_OFF, save(ctx, &write_off)?);
    Ok(())
}
