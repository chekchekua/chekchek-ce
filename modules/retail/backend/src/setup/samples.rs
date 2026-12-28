//! The module's sample documents for the print samples (`ledgerd print-samples`, the server test
//! `every_print_form_prints_on_the_demo_year`): the demo year of a trading company has no shop. In
//! December of the demo year, the builder opens a shop of the demo company at sale prices on goods
//! of the main warehouse: the opening balance, a transfer from the warehouse, a price change, a
//! Z-report, a return to the warehouse and the year-end count with an offset of the regrading (a
//! draft), a shortage written off and a surplus taken in; and the online sales: a payment through a
//! payment agent and its crediting, and two parcels handed to a delivery service, one of them
//! handed to the buyer and the other returned. Every call goes through the RPC methods the clients
//! use (`catalog.save`, `doc.new`, `retail.inventory.fill`, `doc.save`), and the bodies are written
//! by their structs. The server runs the builder in a savepoint that it rolls back, so the demo
//! database is never changed. The catalog items the builder creates are marked «(зразок)».

use std::collections::BTreeMap;

use module_sdk_ledger::cash::OrderKind;
use module_sdk_ledger::core_catalogs::{
    ContractData, CounterpartyData, CounterpartyKind, ItemData, ItemKind, WarehouseData,
    WarehouseKind,
};
use module_sdk_ledger::kernel::{Exact, GrossAmount, Rounding};
use module_sdk_ledger::kinds::{BankAccount, CashDesk, Contract, Counterparty, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{Body, Kind, NumForm, Ref, RegisterRecord, TypedRow};
use rust_decimal_macros::dec;
use serde::Serialize;

use crate::documents::codes::{
    RETAIL_AGENT_PAYMENT, RETAIL_AGENT_SETTLEMENT, RETAIL_DELIVERY_HANDOVER,
    RETAIL_DELIVERY_REPORT, RETAIL_DELIVERY_RETURN, RETAIL_INVENTORY, RETAIL_OPENING,
    RETAIL_PRICE_SETTING, RETAIL_REGRADING_OFFSET, RETAIL_SALES_REPORT, RETAIL_SURPLUS,
    RETAIL_TRANSFER_IN, RETAIL_TRANSFER_OUT, RETAIL_WRITEOFF,
};
use crate::documents::fields::StoreField;
use crate::documents::retail_agent_payment::{
    AgentPaymentHeader, AgentPaymentLine, AgentPaymentTables,
};
use crate::documents::retail_agent_settlement::AgentSettlementHeader;
use crate::documents::retail_delivery_handover::{HandoverHeader, HandoverLine, HandoverTables};
use crate::documents::retail_delivery_report::{
    DeliveredParcel, DeliveryReportHeader, DeliveryReportTables,
};
use crate::documents::retail_inventory::{FILL_INVENTORY, InventoryLine, InventoryTables};
use crate::documents::retail_opening::{OpeningLine, RetailOpeningTables};
use crate::documents::retail_price_setting::{PriceSettingLine, PriceSettingTables};
use crate::documents::retail_regrading_offset::{OffsetPair, OffsetTables};
use crate::documents::retail_sales_report::{ZLineBase, ZReportHeader, ZReportTables};
use crate::documents::retail_surplus::SurplusTables;
use crate::documents::retail_transfer_in::{TransferInHeader, TransferInLine, TransferInTables};
use crate::documents::retail_transfer_out::{
    Target, TransferOutHeader, TransferOutLine, TransferOutTables,
};
use crate::documents::retail_writeoff::WriteoffTables;
use crate::model::catalogs::retail_store::{RetailStore, RetailStoreData};

/// Document types the builder covers.
const TYPES: &[&str] = &[
    RETAIL_OPENING,
    RETAIL_PRICE_SETTING,
    RETAIL_TRANSFER_IN,
    RETAIL_TRANSFER_OUT,
    RETAIL_SALES_REPORT,
    RETAIL_INVENTORY,
    RETAIL_REGRADING_OFFSET,
    RETAIL_WRITEOFF,
    RETAIL_SURPLUS,
    RETAIL_AGENT_PAYMENT,
    RETAIL_AGENT_SETTLEMENT,
    RETAIL_DELIVERY_HANDOVER,
    RETAIL_DELIVERY_REPORT,
    RETAIL_DELIVERY_RETURN,
];

/// The fiscal number of the sample ПРРО, fictitious.
const PRRO: &str = "4000123456";

/// Registers the builder of the samples.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::print::samples::Samples>(
        module_sdk_ledger::print::samples::sample(TYPES, build),
    );
}

/// The params of `catalog.list`.
#[derive(Serialize)]
struct CatalogList<'a> {
    #[serde(rename = "type")]
    catalog_type: &'a str,
    limit: u32,
}

/// The params of `catalog.save`: a new card.
#[derive(Serialize)]
struct CatalogSave<'a> {
    #[serde(rename = "type")]
    catalog_type: &'a str,
    item: NewItem<'a>,
}

/// The card of [`CatalogSave`]: its name and data.
#[derive(Serialize)]
struct NewItem<'a> {
    name: &'a str,
    data: Value,
}

/// A new document: of `doc.save` (with its header and tables) or of `doc.new` (without them,
/// maybe on the basis of another document).
#[derive(Serialize)]
struct NewDoc<'a> {
    #[serde(rename = "type")]
    doc_type: &'a str,
    org: Id,
    date: Date,
    #[serde(skip_serializing_if = "Option::is_none")]
    header: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tables: Option<Value>,
    #[serde(rename = "basedOn", skip_serializing_if = "Option::is_none")]
    based_on: Option<Id>,
}

/// The params of `doc.save` and of a fill command (`post` is only for the save).
#[derive(Serialize)]
struct DocParams<'a, D: Serialize> {
    doc: &'a D,
    #[serde(skip_serializing_if = "Option::is_none")]
    post: Option<bool>,
}

fn id_of(v: &Value) -> Result<Id> {
    let id = v["id"]
        .as_str()
        .ok_or_else(|| Error::internal("зразок: метод не повернув id"))?;
    Id::parse(id).map_err(|_| Error::internal("зразок: метод не повернув id"))
}

/// The text of a JSON value (empty for `null`).
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            other.to_string()
        }
    }
}

/// The object of a JSON value (a header, a row of a table) to write its fields.
fn object(v: &mut Value) -> Result<&mut Row> {
    v.as_object_mut()
        .ok_or_else(|| Error::internal("зразок: метод повернув неочікуваний документ"))
}

/// The first item of a catalog of the organization (or any, for an item without `org`).
fn first_of(ctx: &mut WriteCtx<'_>, catalog_type: &str, org: Id) -> Result<Option<Id>> {
    let params = CatalogList {
        catalog_type,
        limit: 1000,
    };
    let list = ctx.call_method("catalog.list", serde_json::to_value(params)?)?;
    let org = org.to_string();
    list["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["isGroup"] != true)
        .find(|i| i["data"]["org"].is_null() || text_of(&i["data"]["org"]) == org)
        .map(id_of)
        .transpose()
}

/// Creates a card of the catalog `K` (`catalog.save`); returns its id.
fn card<K: Kind>(ctx: &mut WriteCtx<'_>, name: &str, data: Body) -> Result<Id> {
    let params = CatalogSave {
        catalog_type: K::CODE,
        item: NewItem {
            name,
            data: data.into(),
        },
    };
    id_of(&ctx.call_method("catalog.save", serde_json::to_value(params)?)?)
}

/// Saves a document (`doc.save`), posted when `post`; returns its id.
fn save<D: Serialize>(ctx: &mut WriteCtx<'_>, doc: &D, post: bool) -> Result<Id> {
    let params = DocParams {
        doc,
        post: Some(post),
    };
    id_of(&ctx.call_method("doc.save", serde_json::to_value(params)?)?)
}

/// Posts a new document with its header and tables; returns its id.
fn post(
    ctx: &mut WriteCtx<'_>,
    doc_type: &str,
    (org, date): (Id, Date),
    header: Body,
    tables: Body,
) -> Result<Id> {
    let doc = NewDoc {
        doc_type,
        org,
        date,
        header: Some(header.into()),
        tables: Some(tables.into()),
        based_on: None,
    };
    save(ctx, &doc, true)
}

/// A new document from `doc.new` (on the basis of `based_on`, if any).
fn new_doc(
    ctx: &mut WriteCtx<'_>,
    doc_type: &str,
    (org, date): (Id, Date),
    based_on: Option<Id>,
) -> Result<Value> {
    let doc = NewDoc {
        doc_type,
        org,
        date,
        header: None,
        tables: None,
        based_on,
    };
    ctx.call_method("doc.new", serde_json::to_value(doc)?)
}

/// A balance of `stock`: `(warehouse, item, qty, amount)`.
type StockRow = (Ref<Warehouse>, Ref<Item>, Qty, Amount);

/// Goods in stock at the end of a day, the largest quantity first.
fn goods_in_stock(ctx: &WriteCtx<'_>, org: Id, on: Date) -> Result<Vec<StockRow>> {
    let f = StockRecord::F;
    let rows = ctx.read().balance(
        StockRecord::CODE,
        &org,
        MomentBound::end_of_day(on),
        &DimFilter::default(),
        &[f.warehouse.name(), f.item.name()],
    )?;
    let mut out = Vec::new();
    for row in &rows {
        let r = StockRecord::from_reg_row(row)?;
        if let (Some(warehouse), Some(item)) = (r.warehouse, r.item)
            && r.qty.is_positive()
            && r.amount.is_positive()
        {
            out.push((warehouse, item, r.qty, r.amount));
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.2));
    Ok(out)
}

/// The card of an item: whether it is goods (`kind` empty or `GOODS`) and its default price.
fn item_card(ctx: &WriteCtx<'_>, item: Ref<Item>) -> Result<(bool, Option<Price>)> {
    let card = ctx.read().catalog_item_of(Item::CODE, &item.id())?;
    let f = ItemData::F;
    let goods = matches!(card.data.read(f.kind)?, None | Some(ItemKind::Goods));
    Ok((goods, card.data.read(f.default_price)?))
}

/// The commission of a sample act or count: up to three employee records of `org` working on `on`,
/// the first one being the chair (`module_sdk_ledger::people::working_commission`); none if there
/// are no records.
fn commission(ctx: &WriteCtx<'_>, org: Id, on: Date) -> Result<Vec<Body>> {
    let f = module_sdk_ledger::people::CommissionMember::F;
    Ok(
        module_sdk_ledger::people::working_commission(&ctx.read(), &org, &[], None, on, 3)?
            .into_iter()
            .map(|m| {
                Body::new()
                    .set(f.employee, m.employee)
                    .set(f.chairman, m.chairman)
            })
            .collect(),
    )
}

/// A sale price rounded to kopecks, half away from zero.
fn kopecks(value: Exact) -> Price {
    Price::new(value.round(Rounding::Kopeck).decimal())
}

/// The goods and the store that the samples share.
struct Samples {
    org: Id,
    year: i32,
    warehouse: Ref<Warehouse>,
    item: Ref<Item>,
    /// Another item in stock, for the surplus and the regrading.
    other: Option<Ref<Item>>,
    unit_cost: Price,
    price: Price,
    /// The price after the revaluation.
    new_price: Price,
    store: Ref<RetailStore>,
}

/// A day of December.
fn december(year: i32, day: u32) -> Result<Date> {
    Date::from_ymd_opt(year, 12, day).ok_or_else(|| Error::internal("зразок: некоректна дата"))
}

/// Creates the shop of the demo company and its warehouse.
fn create_store(ctx: &mut WriteCtx<'_>, org: Id) -> Result<Ref<RetailStore>> {
    let desk = first_of(ctx, CashDesk::CODE, org)?
        .ok_or_else(|| Error::business("у демо-даних немає каси"))?;
    let shop = card::<Warehouse>(
        ctx,
        "Склад магазину (зразок)",
        // The warehouse is not a catalog of an organization: no `org` (суворе введення, S1).
        Body::new().set(WarehouseData::F.kind, WarehouseKind::Retail),
    )?;
    let s = RetailStoreData::F;
    let store = card::<RetailStore>(
        ctx,
        "Магазин (зразок)",
        Body::new()
            .org(org)
            .set(s.warehouse, Ref::new(shop))
            .set(s.cash_desk, Ref::new(desk))
            .set(s.prro_fiscal_number, PRRO.to_string())
            .set(s.address, "м. Київ, вул. Прикладна, 1".to_string()),
    )?;
    Ok(Ref::new(store))
}

impl Samples {
    /// The goods of the demo company with the largest stock, their prices, and a new shop.
    fn create(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Samples> {
        let mut goods = Vec::new();
        for row in goods_in_stock(ctx, org, december(year, 1)?)? {
            if row.2 >= Qty::from_int(10) && item_card(ctx, row.1)?.0 {
                goods.push(row);
            }
        }
        let Some((warehouse, item, qty, amount)) = goods.first().cloned() else {
            return Err(Error::business(
                "у демо-даних на 01.12 немає товару на складі (потрібно щонайменше 10 одиниць)",
            ));
        };
        let unit_cost = amount
            .unit_price(qty)
            .ok_or_else(|| Error::internal("зразок: товар без кількості"))?;
        // The prices keep every digit of the cost and are rounded to kopecks only once.
        let base = match item_card(ctx, item)?.1 {
            Some(p) if p.is_positive() => p.decimal(),
            Some(_) | None => unit_cost.decimal() * dec!(1.5),
        };
        let price = kopecks(Exact::new(base * dec!(1.3)));
        let new_price = kopecks(Exact::new(price.decimal() * dec!(1.1)));
        let other = goods.iter().find(|g| g.1 != item).map(|g| g.1);
        Ok(Samples {
            org,
            year,
            warehouse,
            item,
            other,
            unit_cost,
            price,
            new_price,
            store: create_store(ctx, org)?,
        })
    }

    fn day(&self, day: u32) -> Result<Date> {
        december(self.year, day)
    }

    fn at_store(&self) -> Body {
        Body::new().set(StoreField::F.store, self.store)
    }

    /// The opening balance of the shop.
    fn opening(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let o = OpeningLine::F;
        let opening = Body::new()
            .set(o.item, self.item)
            .text(o.qty, Qty::from_int(50))
            .form(o.price, self.price, NumForm::Fixed(2))
            .set(o.cost, self.unit_cost * Qty::from_int(50));
        let tables = Body::new().table(RetailOpeningTables::F.goods, [opening]);
        post(
            ctx,
            RETAIL_OPENING,
            (self.org, self.day(1)?),
            self.at_store(),
            tables,
        )
    }

    /// A transfer from the main warehouse.
    fn transfer_in(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let header = Body::new()
            .set(TransferInHeader::F.warehouse_from, self.warehouse)
            .set(StoreField::F.store, self.store);
        let t = TransferInLine::F;
        let line = Body::new()
            .set(t.item, self.item)
            .text(t.qty, Qty::from_int(5))
            .form(t.price, self.price, NumForm::Fixed(2));
        let tables = Body::new().table(TransferInTables::F.goods, [line]);
        post(
            ctx,
            RETAIL_TRANSFER_IN,
            (self.org, self.day(2)?),
            header,
            tables,
        )
    }

    /// The new price of the goods.
    fn price_change(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let header = self.at_store();
        let p = PriceSettingLine::F;
        let line =
            Body::new()
                .set(p.item, self.item)
                .form(p.new_price, self.new_price, NumForm::Fixed(2));
        let tables = Body::new()
            .table(PriceSettingTables::F.goods, [line])
            .table(
                PriceSettingTables::F.commission,
                commission(ctx, self.org, self.day(3)?)?,
            );
        post(
            ctx,
            RETAIL_PRICE_SETTING,
            (self.org, self.day(3)?),
            header,
            tables,
        )
    }

    /// The sales of a day by a Z-report.
    fn sales_report(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let order = module_sdk_ledger::cash::require_order_number(
            ctx,
            &self.org,
            OrderKind::Receipt,
            self.day(10)?,
        )?;
        let sales = self.new_price * Qty::from_int(10);
        let z = ZReportHeader::F;
        let header = self
            .at_store()
            .set(z.prro_fiscal_number, PRRO.to_string())
            .set(z.z_fiscal_number, "1".to_string())
            .set(z.shift_number, 1)
            .set(z.sales_cash, sales)
            .set(z.cash_order_number, order);
        let l = ZLineBase::F;
        let line = Body::new()
            .set(l.item, self.item)
            .text(l.qty, Qty::from_int(10))
            .set(l.amount, GrossAmount::from_amount(sales));
        let tables = Body::new().table(ZReportTables::F.sales, [line]);
        post(
            ctx,
            RETAIL_SALES_REPORT,
            (self.org, self.day(10)?),
            header,
            tables,
        )
    }

    /// A return to the warehouse.
    fn transfer_out(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let r = TransferOutHeader::F;
        let header = self
            .at_store()
            .set(r.target, Target::Warehouse)
            .set(r.warehouse_to, self.warehouse);
        let back = Body::new()
            .set(TransferOutLine::F.item, self.item)
            .text(TransferOutLine::F.qty, Qty::from_int(2));
        let tables = Body::new().table(TransferOutTables::F.goods, [back]);
        post(
            ctx,
            RETAIL_TRANSFER_OUT,
            (self.org, self.day(11)?),
            header,
            tables,
        )
    }

    /// The year-end count: one unit short of the book; one unit of another item found.
    fn count(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let mut count = new_doc(ctx, RETAIL_INVENTORY, (self.org, self.day(31)?), None)?;
        let header = object(&mut count["header"])?;
        header.write_explicit(StoreField::F.store, self.store);
        let fill = DocParams {
            doc: &count,
            post: None,
        };
        let mut count = ctx.call_method(FILL_INVENTORY, serde_json::to_value(fill)?)?;
        let table = InventoryTables::F.goods.name();
        let i = InventoryLine::F;
        let mut rows = Vec::new();
        for row in count["tables"][table].as_array().into_iter().flatten() {
            let mut row = row
                .as_object()
                .cloned()
                .ok_or_else(|| Error::internal("зразок: некоректний рядок інвентаризації"))?;
            let book = row
                .read(i.qty_book)?
                .ok_or_else(|| Error::internal("зразок: рядок інвентаризації без залишку"))?;
            let actual = if row.read(i.item)? == Some(self.item) {
                book - Qty::from_int(1)
            } else {
                book
            };
            row.write_explicit(i.qty_actual, actual);
            rows.push(Value::Object(row));
        }
        if let Some(other) = self.other {
            let found = Body::new()
                .set(i.item, other)
                .text(i.qty_actual, Qty::from_int(1));
            rows.push(found.into());
        }
        count["tables"][table] = Value::Array(rows);
        count["tables"][InventoryTables::F.commission.name()] = Value::Array(
            commission(ctx, self.org, self.day(31)?)?
                .into_iter()
                .map(Value::from)
                .collect(),
        );
        save(ctx, &count, false)
    }

    /// The count's regrading offset is saved as a draft: the goods of the demo year have no offset
    /// group, and a posted offset would take the shortage and the surplus that the write-off and the
    /// surplus below print.
    fn regrading(&self, ctx: &mut WriteCtx<'_>, count: Id, other: Ref<Item>) -> Result<Id> {
        let mut offset = new_doc(
            ctx,
            RETAIL_REGRADING_OFFSET,
            (self.org, self.day(31)?),
            Some(count),
        )?;
        let p = OffsetPair::F;
        let pair = Body::new()
            .set(p.shortage_item, self.item)
            .set(p.surplus_item, other)
            .text(p.qty, Qty::from_int(1));
        offset["tables"][OffsetTables::F.pairs.name()] = Value::Array(vec![pair.into()]);
        save(ctx, &offset, false)
    }
}

/// A shop of the demo company at sale prices: the opening balance, a transfer from the main
/// warehouse, a price change, a Z-report, a return to the warehouse and the year-end count
/// with a shortage written off and a surplus taken in.
fn build(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<BTreeMap<&'static str, Id>> {
    let samples = Samples::create(ctx, org, year)?;
    let mut out = BTreeMap::from([
        (RETAIL_OPENING, samples.opening(ctx)?),
        (RETAIL_TRANSFER_IN, samples.transfer_in(ctx)?),
        (RETAIL_PRICE_SETTING, samples.price_change(ctx)?),
        (RETAIL_SALES_REPORT, samples.sales_report(ctx)?),
        (RETAIL_TRANSFER_OUT, samples.transfer_out(ctx)?),
    ]);
    let count = samples.count(ctx)?;
    out.insert(RETAIL_INVENTORY, count);
    if let Some(other) = samples.other {
        out.insert(
            RETAIL_REGRADING_OFFSET,
            samples.regrading(ctx, count, other)?,
        );
    }
    let by_count = [
        (RETAIL_WRITEOFF, WriteoffTables::F.goods.name()),
        (RETAIL_SURPLUS, SurplusTables::F.goods.name()),
    ];
    for (ty, goods) in by_count {
        let doc = new_doc(ctx, ty, (org, samples.day(31)?), Some(count))?;
        if doc["tables"][goods]
            .as_array()
            .is_some_and(|g| !g.is_empty())
        {
            out.insert(ty, save(ctx, &doc, true)?);
        }
    }
    online(ctx, &samples, &mut out)?;
    Ok(out)
}

/// A counterparty with its contract.
struct Party {
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
}

/// The buyer without a name, «Неплатник».
fn unnamed_buyer(ctx: &mut WriteCtx<'_>, org: Id) -> Result<Party> {
    let buyer = crate::model::nonpayer::nonpayer_id(&ctx.read())?
        .ok_or_else(|| Error::business("у демо-даних немає контрагента «Неплатник»"))?;
    // The demo company of the samples has no shop, so the builder ensures the contract «Роздрібна
    // торгівля» of «Неплатник», which otherwise comes with an organization that the wizard marks as
    // a retailer.
    crate::model::nonpayer::ensure_contract(ctx, &org)?;
    let buyer_contract = crate::model::nonpayer::retail_contract(&ctx.read(), &org)?
        .ok_or_else(|| Error::business("у демо-даних немає договору «Роздрібна торгівля»"))?;
    Ok(Party {
        counterparty: Ref::new(buyer),
        contract: Ref::new(buyer_contract),
    })
}

/// A hryvnia account of the demo company: the agent credits hryvnias.
fn hryvnia_account(ctx: &WriteCtx<'_>, org: Id) -> Result<Id> {
    let mut bank = None;
    for b in ctx.read().catalog_items(BankAccount::CODE, Some(&org))? {
        let holder = module_sdk_ledger::cash::Holder::load(
            &ctx.read(),
            module_sdk_ledger::cash::HolderKind::Bank,
            &org,
            module_sdk_ledger::cash::HolderRef::new(b.id),
        )?;
        if holder.currency == module_sdk_ledger::kernel::Currency::UAH.as_str() && !b.deletion_mark
        {
            bank = Some(b.id);
            break;
        }
    }
    bank.ok_or_else(|| Error::business("у демо-даних немає гривневого банківського рахунку"))
}

/// Creates a company with its contract.
fn party(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    name: &str,
    contract: &str,
    edrpou: &str,
) -> Result<Party> {
    let c = CounterpartyData::F;
    let k = ContractData::F;
    let cp = card::<Counterparty>(
        ctx,
        name,
        Body::new()
            .set(c.kind, CounterpartyKind::Legal)
            .set(c.edrpou, edrpou.to_string()),
    )?;
    let ct = card::<Contract>(
        ctx,
        contract,
        Body::new()
            .org(org)
            .set(k.counterparty, Ref::<Counterparty>::new(cp))
            .set(
                k.kind,
                module_sdk_ledger::core_catalogs::CONTRACT_KIND_OTHER.to_string(),
            ),
    )?;
    Ok(Party {
        counterparty: Ref::new(cp),
        contract: Ref::new(ct),
    })
}

/// The documents of the online sales: a buyer's payment through a payment agent and its crediting
/// by the agent; a parcel handed to a delivery service, then handed to the buyer and reported, and
/// another one returned.
fn online(
    ctx: &mut WriteCtx<'_>,
    samples: &Samples,
    out: &mut BTreeMap<&'static str, Id>,
) -> Result<()> {
    let buyer = unnamed_buyer(ctx, samples.org)?;
    agent_documents(ctx, samples, &buyer, out)?;
    delivery_documents(ctx, samples, &buyer, out)
}

/// The agent: the payment of an order and its crediting less the fee.
fn agent_documents(
    ctx: &mut WriteCtx<'_>,
    samples: &Samples,
    buyer: &Party,
    out: &mut BTreeMap<&'static str, Id>,
) -> Result<()> {
    let agent = party(
        ctx,
        samples.org,
        "ТОВ «ПейСервіс» (зразок)",
        "Договір про прийом платежів (зразок)",
        "42000084",
    )?;
    let ah = AgentPaymentHeader::F;
    let header = Body::new()
        .set(ah.agent, agent.counterparty)
        .set(ah.agent_contract, agent.contract);
    let al = AgentPaymentLine::F;
    let row = Body::new()
        .set(al.counterparty, buyer.counterparty)
        .set(al.contract, buyer.contract)
        .set(al.order, "1001".to_string())
        .set(al.amount, samples.price * Qty::from_int(2));
    let tables = Body::new().table(AgentPaymentTables::F.buyer_payments, [row]);
    let payment = post(
        ctx,
        RETAIL_AGENT_PAYMENT,
        (samples.org, samples.day(12)?),
        header,
        tables,
    )?;
    out.insert(RETAIL_AGENT_PAYMENT, payment);
    let mut settlement = new_doc(
        ctx,
        RETAIL_AGENT_SETTLEMENT,
        (samples.org, samples.day(13)?),
        Some(payment),
    )?;
    let sh = AgentSettlementHeader::F;
    let header = object(&mut settlement["header"])?;
    header.write_explicit(
        sh.bank_account,
        Ref::<BankAccount>::new(hryvnia_account(ctx, samples.org)?),
    );
    header.write_explicit(
        sh.withheld_fee,
        kopecks(Exact::new(samples.price.decimal() * dec!(0.05))) * Qty::from_int(1),
    );
    out.insert(RETAIL_AGENT_SETTLEMENT, save(ctx, &settlement, true)?);
    Ok(())
}

/// The delivery service: two parcels handed over, one handed to the buyer, one returned.
fn delivery_documents(
    ctx: &mut WriteCtx<'_>,
    samples: &Samples,
    buyer: &Party,
    out: &mut BTreeMap<&'static str, Id>,
) -> Result<()> {
    let carrier = party(
        ctx,
        samples.org,
        "ТОВ «Швидка Доставка» (зразок)",
        "Договір про доставку і накладений платіж (зразок)",
        "42000090",
    )?;
    let transit = card::<Warehouse>(
        ctx,
        "Товари у службі доставки (зразок)",
        Body::new().set(WarehouseData::F.kind, WarehouseKind::Wholesale),
    )?;
    let hh = HandoverHeader::F;
    let hl = HandoverLine::F;
    let mut handovers = Vec::new();
    for tracking_number in ["20450000000001", "20450000000002"] {
        let header = Body::new()
            .set(hh.counterparty, buyer.counterparty)
            .set(hh.contract, buyer.contract)
            .set(hh.delivery_service, carrier.counterparty)
            .set(hh.delivery_service_contract, carrier.contract)
            .set(hh.warehouse, samples.warehouse)
            .set(hh.delivery_warehouse, Ref::<Warehouse>::new(transit))
            .set(hh.tracking_number, tracking_number.to_string());
        let line = Body::new()
            .set(hl.item, samples.item)
            .text(hl.qty, Qty::from_int(1))
            .form(hl.price, samples.price, NumForm::Fixed(2));
        let tables = Body::new().table(HandoverTables::F.goods, [line]);
        handovers.push(post(
            ctx,
            RETAIL_DELIVERY_HANDOVER,
            (samples.org, samples.day(14)?),
            header,
            tables,
        )?);
    }
    out.insert(RETAIL_DELIVERY_HANDOVER, handovers[0]);
    let rh = DeliveryReportHeader::F;
    let header = Body::new()
        .set(rh.delivery_service, carrier.counterparty)
        .set(rh.delivery_service_contract, carrier.contract);
    let parcel = Body::new().set(
        DeliveredParcel::F.handover,
        module_sdk_ledger::typed::Link::<
            module_sdk_ledger::links::Executes,
            crate::documents::retail_delivery_handover::RetailDeliveryHandover,
        >::new(handovers[0]),
    );
    let tables = Body::new().table(DeliveryReportTables::F.parcels, [parcel]);
    out.insert(
        RETAIL_DELIVERY_REPORT,
        post(
            ctx,
            RETAIL_DELIVERY_REPORT,
            (samples.org, samples.day(16)?),
            header,
            tables,
        )?,
    );
    let ret = new_doc(
        ctx,
        RETAIL_DELIVERY_RETURN,
        (samples.org, samples.day(17)?),
        Some(handovers[1]),
    )?;
    out.insert(RETAIL_DELIVERY_RETURN, save(ctx, &ret, true)?);
    Ok(())
}
