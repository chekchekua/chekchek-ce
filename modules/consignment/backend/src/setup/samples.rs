//! The module's sample documents for the print samples (`ledgerd print-samples`, the server test
//! `every_print_form_prints_on_the_demo_year`). The demo templates have no commission agent and no
//! processor, so a small December is built on top of the demo organization: an agent, a processor,
//! their contracts, goods, a material, a product, a service and one document of each module type.
//! The server runs it inside a savepoint that it rolls back. The documents and the cards are
//! written as their structures.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::Unit;
use module_sdk_ledger::core_catalogs::{
    ContractData, ContractVatMode, CounterpartyData, CounterpartyKind, ItemData, ItemKind,
    WarehouseData, WarehouseKind,
};
use module_sdk_ledger::core_docs::{OpeningBalance, OpeningBalanceTables, StockLine};
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kinds::{Contract, Counterparty, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::SALE_CONTRACTS;
use module_sdk_ledger::typed::{FieldSet, Kind, Ref, TableSet, TypedRow};

use crate::documents::agent_stock_writeoff::{AgentStockWriteoffHeader, AgentStockWriteoffTables};
use crate::documents::codes::{
    AgentStockWriteoff, CommittentReport, ConsignmentReport, ConsignmentReturn,
    ConsignmentTransfer, GoodsReceipt, GoodsReturn, GoodsSale, ProcessingReceipt, ProcessingReturn,
    ProcessingTransfer, TollingReceipt, TollingReport,
};
use crate::documents::committent_report::{
    CommittentReportHeader, CommittentReportLine, CommittentReportTables,
};
use crate::documents::common::{GoodsItem, PricedAmounts};
use crate::documents::consignment_report::{
    ConsignmentReportHeader, ConsignmentReportTables, ReportLine,
};
use crate::documents::consignment_return::{
    ConsignmentReturnHeader, ConsignmentReturnTables, ReturnLine,
};
use crate::documents::consignment_transfer::{
    ConsignmentTransferHeader, ConsignmentTransferTables, TransferLine,
};
use crate::documents::goods_receipt::{GoodsReceiptHeader, GoodsReceiptLine, GoodsReceiptTables};
use crate::documents::goods_return::{GoodsReturnHeader, GoodsReturnLine, GoodsReturnTables};
use crate::documents::goods_sale::{GoodsSaleHeader, GoodsSaleLine, GoodsSaleTables};
use crate::documents::processing_receipt::{
    MaterialLine, ProcessingReceiptHeader, ProcessingReceiptTables, ProductLine, ServiceLine,
    WasteLine,
};
use crate::documents::processing_return::{ProcessingReturnHeader, ProcessingReturnTables};
use crate::documents::processing_transfer::{ProcessingTransferHeader, ProcessingTransferTables};
use crate::documents::tolling_receipt::{
    TollingReceiptHeader, TollingReceiptLine, TollingReceiptTables,
};
use crate::documents::tolling_report::{
    TollingMaterialLine, TollingReportHeader, TollingReportTables,
};
use crate::model::contract::AgentContractData;
use crate::model::{COMMISSION_AGENT, COMMITTENT, PROCESSOR};

/// Recalculates and posts a document of `K` of `org` on `date` with the header and the tables
/// the structures wrote.
fn save<K: Kind>(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    date: Date,
    fill: impl FnOnce(&mut Document),
) -> Result<Id> {
    let mut doc = Document::new(K::CODE, org, date);
    fill(&mut doc);
    let doc = ctx.recalc_document(doc)?;
    Ok(ctx.save_document(doc, true)?.id)
}

fn item(ctx: &mut WriteCtx<'_>, name: &str, data: Row) -> Result<Ref<Item>> {
    Ok(Ref::new(
        ctx.create_catalog_item(Item::CODE, "", name, Value::Object(data))?
            .id,
    ))
}

/// An item card: its kind, unit and VAT rate (`stock` is its stock account).
fn item_data(kind: ItemKind, unit: Id, stock: Option<module_sdk_ledger::typed::Account>) -> Row {
    let f = ItemData::F;
    let mut d = Row::new();
    d.write(f.kind, kind);
    d.write(f.unit, Ref::new(unit));
    d.write(f.vat_rate, module_sdk_ledger::vat::VatRate::Twenty);
    d.write_opt(f.stock_account, stock);
    d
}

/// A goods row of a priced document.
fn priced(item: Ref<Item>, qty: i64, price: i64) -> (GoodsItem, Option<Price>, PricedAmounts) {
    (
        GoodsItem {
            item,
            qty: Qty::from_int(qty),
        },
        Some(Price::from_int(price)),
        PricedAmounts {
            amount: Amount::ZERO,
            vat_rate: None,
            vat_amount: Amount::ZERO,
        },
    )
}

/// Builds and posts one document of each module type for an organization in December of `year`, and
/// returns them by type.
pub fn build(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<BTreeMap<&'static str, Id>> {
    let d = |day: u32| -> Result<Date> {
        Date::from_ymd_opt(year, 12, day).ok_or_else(|| Error::internal("некоректна дата зразка"))
    };
    let pcs = ctx
        .read()
        .require_catalog_by_code(Unit::CODE, Unit::PCS.code())?
        .id;
    let kg = ctx
        .read()
        .require_catalog_by_code(Unit::CODE, Unit::KG.code())?
        .id;
    let mut wh_data = Row::new();
    wh_data.write(WarehouseData::F.kind, WarehouseKind::Wholesale);
    let wh: Ref<Warehouse> = Ref::new(
        ctx.create_catalog_item(
            Warehouse::CODE,
            "",
            "Склад комітента (зразок)",
            Value::Object(wh_data),
        )?
        .id,
    );
    let party = |ctx: &mut WriteCtx<'_>, name: &str, edrpou: &str| -> Result<Ref<Counterparty>> {
        let f = CounterpartyData::F;
        let mut data = Row::new();
        data.write(f.kind, CounterpartyKind::Legal);
        data.write(f.edrpou, edrpou.to_string());
        data.write(f.vat_payer, false);
        Ok(Ref::new(
            ctx.create_catalog_item(Counterparty::CODE, "", name, Value::Object(data))?
                .id,
        ))
    };
    let agent = party(ctx, "ТОВ «Комісіонер» (зразок)", "44700018")?;
    let mill = party(ctx, "ТОВ «Переробник» (зразок)", "44700023")?;
    let contract = |ctx: &mut WriteCtx<'_>,
                    name: &str,
                    cp: Ref<Counterparty>,
                    kind: &str,
                    number: &str,
                    extra: &dyn Fn(&mut Row)|
     -> Result<Ref<Contract>> {
        let f = ContractData::F;
        let mut data = Row::new();
        data.write(f.org, Ref::new(org));
        data.write(f.counterparty, cp);
        data.write(f.kind, kind.to_string());
        data.write(f.number, number.to_string());
        extra(&mut data);
        Ok(Ref::new(
            ctx.create_catalog_item(Contract::CODE, "", name, Value::Object(data))?
                .id,
        ))
    };
    let commission = contract(
        ctx,
        "Договір комісії № К-1 (зразок)",
        agent,
        COMMISSION_AGENT,
        "К-1",
        &|d| {
            d.write(
                AgentContractData::F.commission_fee_percent,
                Percent::from_int(10),
            )
        },
    )?;
    let processing = contract(
        ctx,
        "Договір переробки № П-1 (зразок)",
        mill,
        PROCESSOR,
        "П-1",
        &|d| d.write(ContractData::F.vat_mode, ContractVatMode::None),
    )?;
    let kettle = item(
        ctx,
        "Чайник електричний (зразок)",
        item_data(ItemKind::Goods, pcs, None),
    )?;
    let grain = item(
        ctx,
        "Зерно пшениці (зразок)",
        item_data(ItemKind::Material, kg, None),
    )?;
    let flour = item(
        ctx,
        "Борошно пшеничне (зразок)",
        item_data(ItemKind::Material, kg, None),
    )?;
    let bran = item(
        ctx,
        "Висівки пшеничні (зразок)",
        item_data(ItemKind::Material, kg, Some(acc::OTHER_MATERIALS.account())),
    )?;
    let milling = item(
        ctx,
        "Послуги з помелу зерна (зразок)",
        item_data(ItemKind::Service, pcs, None),
    )?;
    save::<OpeningBalance>(ctx, org, d(1)?, |doc| {
        doc.set_table(
            OpeningBalanceTables::F.stock,
            &[
                StockLine {
                    warehouse: wh,
                    item: kettle,
                    qty: Qty::from_int(10),
                    amount: Amount::from_int(5000),
                    account: Some(acc::GOODS_IN_WAREHOUSE.account()),
                },
                StockLine {
                    warehouse: wh,
                    item: grain,
                    qty: Qty::from_int(1000),
                    amount: Amount::from_int(8000),
                    account: Some(acc::RAW_MATERIALS.account()),
                },
            ],
        );
    })?;
    let mut out = BTreeMap::new();
    out.insert(
        ConsignmentTransfer::CODE,
        save::<ConsignmentTransfer>(ctx, org, d(2)?, |doc| {
            ConsignmentTransferHeader {
                counterparty: agent,
                contract: commission,
                warehouse: wh,
            }
            .write(&mut doc.header);
            let (goods, price, amounts) = priced(kettle, 6, 1200);
            doc.set_table(
                ConsignmentTransferTables::F.goods,
                &[TransferLine {
                    goods,
                    price,
                    amounts,
                }],
            );
        })?,
    );
    let (from, to) = (d(1)?, d(10)?);
    out.insert(
        ConsignmentReport::CODE,
        save::<ConsignmentReport>(ctx, org, d(10)?, |doc| {
            ConsignmentReportHeader {
                counterparty: agent,
                contract: commission,
                agent_report_number: Some("1".into()),
                agent_report_date: Some(to),
                period_from: Some(from),
                period_to: Some(to),
                fee_percent: None,
                fee_amount: Amount::ZERO,
                fee_manual: false,
                fee_service: None,
                expense_item: None,
                withhold_fee: false,
            }
            .write(&mut doc.header);
            let (goods, price, amounts) = priced(kettle, 4, 1200);
            doc.set_table(
                ConsignmentReportTables::F.goods,
                &[ReportLine {
                    goods,
                    price,
                    amounts,
                }],
            );
        })?,
    );
    out.insert(
        ConsignmentReturn::CODE,
        save::<ConsignmentReturn>(ctx, org, d(12)?, |doc| {
            ConsignmentReturnHeader {
                counterparty: agent,
                contract: commission,
                warehouse: wh,
            }
            .write(&mut doc.header);
            let (goods, price, amounts) = priced(kettle, 1, 1200);
            doc.set_table(
                ConsignmentReturnTables::F.goods,
                &[ReturnLine {
                    goods,
                    price,
                    amounts,
                }],
            );
        })?,
    );
    let report_date = d(13)?;
    out.insert(
        AgentStockWriteoff::CODE,
        save::<AgentStockWriteoff>(ctx, org, d(13)?, |doc| {
            AgentStockWriteoffHeader {
                counterparty: agent,
                contract: commission,
                expense_item: None,
                counterparty_act_number: Some("15".to_string()),
                counterparty_act_date: Some(report_date),
                claim_amount: Amount::from_int(1200),
                // The commission agent agreed to compensate the shortage (МР № 2 п. 5.10).
                claim_recognition_number: Some("21".to_string()),
                claim_recognition_date: Some(report_date),
                conditional_supply: false,
            }
            .write(&mut doc.header);
            doc.set_table(
                AgentStockWriteoffTables::F.goods,
                &[GoodsItem {
                    item: kettle,
                    qty: Qty::from_int(1),
                }],
            );
        })?,
    );
    let mill_header = ProcessingTransferHeader {
        counterparty: mill,
        contract: processing,
        warehouse: wh,
    };
    out.insert(
        ProcessingTransfer::CODE,
        save::<ProcessingTransfer>(ctx, org, d(3)?, |doc| {
            mill_header.write(&mut doc.header);
            doc.set_table(
                ProcessingTransferTables::F.goods,
                &[GoodsItem {
                    item: grain,
                    qty: Qty::from_int(1000),
                }],
            );
        })?,
    );
    let report_date = d(15)?;
    out.insert(
        ProcessingReceipt::CODE,
        save::<ProcessingReceipt>(ctx, org, report_date, |doc| {
            ProcessingReceiptHeader {
                counterparty: mill,
                contract: processing,
                warehouse: wh,
                processor_report_number: Some("7".into()),
                processor_report_date: Some(report_date),
            }
            .write(&mut doc.header);
            ProcessingReceiptTables {
                products: vec![ProductLine {
                    item: flour,
                    qty: Qty::from_int(700),
                }],
                materials: vec![MaterialLine {
                    item: grain,
                    qty: Qty::from_int(900),
                    product_line: Some(1),
                }],
                services: vec![ServiceLine {
                    item: milling,
                    qty: Qty::from_int(900),
                    price: Price::from_scaled(15_000),
                    amount: Amount::ZERO,
                    vat_rate: None,
                    vat_amount: Amount::ZERO,
                    product_line: Some(1),
                }],
                waste: vec![WasteLine {
                    item: bran,
                    qty: Qty::from_int(150),
                    price: Price::from_scaled(25_000),
                    amount: Amount::ZERO,
                    material_line: Some(1),
                }],
            }
            .write(&mut doc.tables);
        })?,
    );
    out.insert(
        ProcessingReturn::CODE,
        save::<ProcessingReturn>(ctx, org, d(16)?, |doc| {
            ProcessingReturnHeader {
                counterparty: mill_header.counterparty,
                contract: mill_header.contract,
                warehouse: mill_header.warehouse,
            }
            .write(&mut doc.header);
            doc.set_table(
                ProcessingReturnTables::F.goods,
                &[GoodsItem {
                    item: grain,
                    qty: Qty::from_int(100),
                }],
            );
        })?,
    );
    let farmer = party(ctx, "ФГ «Замовник» (зразок)", "44700039")?;
    let tolling = contract(
        ctx,
        "Договір на помел № Д-1 (зразок)",
        farmer,
        SALE_CONTRACTS[0],
        "Д-1",
        &|_| {},
    )?;
    tolling_samples(
        ctx,
        org,
        (d(4)?, d(17)?),
        (farmer, tolling),
        (grain, flour),
        &mut out,
    )?;
    let committent = party(ctx, "ТОВ «Комітент» (зразок)", "44700044")?;
    let commission = contract(
        ctx,
        "Договір комісії № К-7 (зразок)",
        committent,
        COMMITTENT,
        "К-7",
        &|data| {
            data.write(
                AgentContractData::F.commission_fee_percent,
                Percent::from_int(10),
            )
        },
    )?;
    let buyer = party(ctx, "ТОВ «Покупець» (зразок)", "44700050")?;
    let sale = contract(
        ctx,
        "Договір продажу № 21 (зразок)",
        buyer,
        SALE_CONTRACTS[0],
        "21",
        &|_| {},
    )?;
    let washer = item(
        ctx,
        "Машина пральна (зразок)",
        item_data(ItemKind::Goods, pcs, None),
    )?;
    let fee = item(
        ctx,
        "Комісійні послуги (зразок)",
        item_data(ItemKind::Service, pcs, None),
    )?;
    committent_samples(
        ctx,
        org,
        &d,
        CommittentDeals {
            committent,
            commission,
            buyer,
            sale,
        },
        (washer, fee),
        &mut out,
    )?;
    Ok(out)
}

/// The parties and the contracts of the samples of a commission agent.
struct CommittentDeals {
    committent: Ref<Counterparty>,
    commission: Ref<Contract>,
    buyer: Ref<Counterparty>,
    sale: Ref<Contract>,
}

/// The four documents of a commission agent: the goods of a committent taken in, sold, reported and
/// returned.
fn committent_samples(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    day: &dyn Fn(u32) -> Result<Date>,
    deals: CommittentDeals,
    (washer, fee_service): (Ref<Item>, Ref<Item>),
    out: &mut BTreeMap<&'static str, Id>,
) -> Result<()> {
    let received = day(4)?;
    out.insert(
        GoodsReceipt::CODE,
        save::<GoodsReceipt>(ctx, org, received, |doc| {
            GoodsReceiptHeader {
                counterparty: deals.committent,
                contract: deals.commission,
                waybill_number: Some("15".into()),
                waybill_date: Some(received),
            }
            .write(&mut doc.header);
            let (goods, price, amounts) = priced(washer, 10, 1200);
            doc.set_table(
                GoodsReceiptTables::F.goods,
                &[GoodsReceiptLine {
                    goods,
                    price,
                    amounts,
                    used: false,
                }],
            );
        })?,
    );
    out.insert(
        GoodsSale::CODE,
        save::<GoodsSale>(ctx, org, day(10)?, |doc| {
            GoodsSaleHeader {
                counterparty: deals.buyer,
                contract: deals.sale,
                committent: deals.committent,
                committent_contract: deals.commission,
            }
            .write(&mut doc.header);
            let (goods, price, amounts) = priced(washer, 6, 1200);
            doc.set_table(
                GoodsSaleTables::F.goods,
                &[GoodsSaleLine {
                    goods,
                    price,
                    amounts,
                    used: false,
                }],
            );
        })?,
    );

    let reported = day(15)?;
    out.insert(
        CommittentReport::CODE,
        save::<CommittentReport>(ctx, org, reported, |doc| {
            CommittentReportHeader {
                counterparty: deals.committent,
                contract: deals.commission,
                period_from: Some(received),
                period_to: Some(reported),
                fee_percent: Some(Percent::from_int(10)),
                fee_amount: Amount::ZERO,
                fee_manual: false,
                fee_service,
                fee_paid_separately: false,
            }
            .write(&mut doc.header);
            doc.set_table(
                CommittentReportTables::F.goods,
                &[CommittentReportLine {
                    goods: priced(washer, 6, 0).0,
                    amount: Amount::ZERO,
                    withheld_vat: Amount::ZERO,
                }],
            );
        })?,
    );

    out.insert(
        GoodsReturn::CODE,
        save::<GoodsReturn>(ctx, org, day(18)?, |doc| {
            GoodsReturnHeader {
                counterparty: deals.committent,
                contract: deals.commission,
            }
            .write(&mut doc.header);
            let (goods, _, amounts) = priced(washer, 4, 0);
            doc.set_table(
                GoodsReturnTables::F.goods,
                &[GoodsReturnLine { goods, amounts }],
            );
        })?,
    );
    Ok(())
}

/// The two documents of a processor: the raw materials of a customer taken in and the report on
/// them (`days`).
fn tolling_samples(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    days: (Date, Date),
    (counterparty, contract): (Ref<Counterparty>, Ref<Contract>),
    (grain, flour): (Ref<Item>, Ref<Item>),
    out: &mut BTreeMap<&'static str, Id>,
) -> Result<()> {
    out.insert(
        TollingReceipt::CODE,
        save::<TollingReceipt>(ctx, org, days.0, |doc| {
            TollingReceiptHeader {
                counterparty,
                contract,
                customer_waybill_number: Some("12".into()),
                customer_waybill_date: Some(days.0),
            }
            .write(&mut doc.header);
            doc.set_table(
                TollingReceiptTables::F.goods,
                &[TollingReceiptLine {
                    goods: GoodsItem {
                        item: grain,
                        qty: Qty::from_int(500),
                    },
                    price: Price::from_int(8),
                    amount: Amount::ZERO,
                }],
            );
        })?,
    );
    out.insert(
        TollingReport::CODE,
        save::<TollingReport>(ctx, org, days.1, |doc| {
            TollingReportHeader {
                counterparty,
                contract,
            }
            .write(&mut doc.header);
            TollingReportTables {
                products: vec![GoodsItem {
                    item: flour,
                    qty: Qty::from_int(370),
                }],
                materials: vec![TollingMaterialLine {
                    item: grain,
                    qty_by_norm: Some(Qty::from_int(480)),
                    used_qty: Qty::from_int(475),
                    returned_qty: Qty::from_int(25),
                }],
            }
            .write(&mut doc.tables);
        })?,
    );
    Ok(())
}
