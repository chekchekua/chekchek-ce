//! `demo_it_diia`: the services the IT company buys (the rent, the SaaS subscription, the
//! subcontractor) and its acts to the customers (the timeline is in
//! `mod-demo/src/templates/it_diia.rs`).
//!
//! Every part is the same each month, so in volume modes it repeats in every month of the calendar
//! (`multi_year`), at the month end as with the volume off (the cash and VAT parts read what it
//! leaves there). The stage of the domestic act and the amount of the export act follow the
//! calendar month ([`Demo::calendar_index`], which with the volume off is the same as the index of
//! the story).

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::demo::{Demo, DemoPart, DemoRun, id_of};
use module_sdk_ledger::kinds::{Contract, Counterparty, ExpenseItem};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Body, Kind, Ref};

use super::{one, price_of, service_row};
use crate::documents::model::{PricesFields, VatMode};
use crate::documents::purchase_receipt::model::{
    PurchaseReceipt, PurchaseReceiptHeader, PurchaseReceiptTables, ReceiptServiceRow,
};
use crate::documents::sales_invoice::model::{
    SalesInvoice, SalesInvoiceHeader, SalesInvoiceTables,
};

const T: &str = "demo_it_diia";

/// The nonresident customer's act in USD, by month index (paid on the 15th of the next month); the
/// later months of a volume database repeat the three.
const EXPORT_USD: [&str; 3] = ["20000", "22000", "20000"];
/// The act to the Ukrainian customer without VAT (+ VAT 20 %; paid with VAT on the 10th of the
/// next month).
const DOMESTIC: &str = "100000";
const DOMESTIC_WITH_VAT: &str = "120000";
/// The rent without VAT (+ VAT 20 %).
const RENT: i64 = 40_000;
/// The SaaS subscription, USD.
const SAAS_USD: i64 = 600;
/// The act of the subcontractor (a sole proprietor, not a VAT payer).
const SUBCONTRACTOR: i64 = 45_000;

pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    let part = |order: u32, label: &'static str, run: DemoRun| {
        DemoPart::month(T, order, label, run).multi_year()
    };
    m.demo(part(5, "Проєкти", projects).labels())
        .demo(part(10, "Оренда офісу", rent))
        .demo(part(30, "Підписка SaaS", subscription))
        .demo(part(170, "Акт українському замовнику", domestic_act))
        .demo(part(190, "Акт субпідрядника", subcontractor))
        .demo(part(240, "Акт нерезиденту", export_act));
}

/// The first month only: the analytics of the company by projects (the pilot of the module
/// «Проєкти»): the user analytic type «Проєкт» (it may be a cost object), two projects and the
/// organization's rule from the start of the story that allows «Проєкт» on 92 and 703 (only a
/// dimension there: the core's ceiling keeps the cost object for 23). The act of the subcontractor
/// carries its project in the cost address of the row. This is one of the parts that write the
/// labels of R (`DemoPart::labels`): a database seeded with `demo.seed {analytics: false}` has none
/// of it, and the act of the subcontractor posts without a project, with the same regulated numbers
/// (the gate A/B).
fn projects(demo: &mut Demo<'_, '_>) -> Result<()> {
    if !demo.is_first_month() {
        return Ok(());
    }
    let ty = demo.call(
        "catalog.save",
        json!({"type": "analytic_type", "item": {"name": "Проєкт", "data": {
            "nameOne": "Проєкт", "nameMany": "Проєкти", "values": "OWN_LIST",
            "mayBeCostObject": true}}}),
    )?;
    let code = ty["code"]
        .as_str()
        .ok_or_else(|| Error::internal("the type of the user has no code"))?
        .to_string();
    for (role, name) in [
        (PROJECT_MOBILE, "Мобільний застосунок «Кишеня»"),
        (PROJECT_PORTAL, "Портал самообслуговування «Клієнт+»"),
    ] {
        let saved = demo.call(
            "catalog.save",
            json!({"type": "analytic_object",
                   "item": {"name": name, "subtype": code, "data": {"org": demo.org}}}),
        )?;
        demo.set_ref(role, id_of(&saved)?);
    }
    let from = demo.day(1)?;
    demo.call(
        "analytics.rule.set",
        json!({"org": demo.org, "validFrom": from, "rules": [{
            "analyticType": code, "enabled": true,
            "accounts": [{"mask": "92", "presence": "ALLOWED"},
                         {"mask": "703", "presence": "ALLOWED"}]}]}),
    )?;
    demo.put(PROJECT_TYPE, json!(code))
}

/// The roles of the projects and the key under which the code of their type is kept.
const PROJECT_MOBILE: &str = "project.mobile";
const PROJECT_PORTAL: &str = "project.portal";
const PROJECT_TYPE: &str = "project.type";

/// 1st — the rent (paid on the 5th; the landlord's tax invoice the same day).
fn rent(demo: &mut Demo<'_, '_>) -> Result<()> {
    let m = demo.month;
    let d1 = demo.day(1)?;
    let (cp, contract) = (demo.r("cp.landlord")?, demo.r("contract.landlord")?);
    let item = demo.r("item.rent")?;
    let expense = demo.by_code(ExpenseItem::CODE, "rent")?;
    let receipt = service_receipt(
        demo,
        d1,
        SupplierDeal {
            counterparty: Ref::new(cp),
            contract: Ref::new(contract),
            number: format!("ОР-{m:02}"),
        },
        Service {
            item,
            price: RENT,
            expense,
        },
    )?;
    let id = id_of(&receipt)?;
    demo.put(
        "payable.rent",
        json!({"doc": id, "amount": receipt["totals"]["total"]}),
    )?;
    super::leave_incoming(demo, id, "rent")
}

/// 3rd — the SaaS subscription (paid in USD on the 5th; the company charges the VAT itself, a tax
/// invoice of type 14).
fn subscription(demo: &mut Demo<'_, '_>) -> Result<()> {
    let m = demo.month;
    let d3 = demo.day(3)?;
    let (cp, contract) = (demo.r("cp.saas")?, demo.r("contract.saas")?);
    let (item, expense) = (demo.r("item.subscription")?, demo.r("expense.software")?);
    let receipt = service_receipt(
        demo,
        d3,
        SupplierDeal {
            counterparty: Ref::new(cp),
            contract: Ref::new(contract),
            number: format!("INV-CC-{m:02}"),
        },
        Service {
            item,
            price: SAAS_USD,
            expense,
        },
    )?;
    let id = id_of(&receipt)?;
    // The amount as text (`"600"`): the cash part pays it in the form it is left in.
    demo.put(
        "payable.saas",
        json!({"doc": id, "amount": SAAS_USD.to_string()}),
    )?;
    demo.leave(&module_sdk_ledger::demo::ReverseChargeReceipt(id))
}

/// 25th — the act to the Ukrainian customer 100 000.00 + VAT 20 000.00 (the VAT part issues its tax
/// invoice).
fn domestic_act(demo: &mut Demo<'_, '_>) -> Result<()> {
    let d25 = demo.day(25)?;
    let (cp, contract) = (demo.r("cp.domestic")?, demo.r("contract.domestic")?);
    let item = demo.r("item.development")?;
    let f = SalesInvoiceHeader::F;
    let header = Body::new()
        .set(f.counterparty, Ref::new(cp))
        .set(f.contract, Ref::new(contract));
    let row = service_row(item, one(), price_of(DOMESTIC)?);
    let tables = Body::new().table(SalesInvoiceTables::F.services, [row]);
    let act = demo.post(SalesInvoice::CODE, d25, header.into(), tables.into())?;
    demo.leave(&module_sdk_ledger::demo::InvoiceOfAct(id_of(&act)?))?;
    demo.put("receivable.domestic", json!({"amount": DOMESTIC_WITH_VAT}))
}

/// 26th — the act of the subcontractor (paid on the 27th).
fn subcontractor(demo: &mut Demo<'_, '_>) -> Result<()> {
    let m = demo.month;
    let d26 = demo.day(26)?;
    let (cp, contract) = (
        demo.r("cp.subcontractor")?,
        demo.r("contract.subcontractor")?,
    );
    let (item, expense) = (demo.r("item.subcontract")?, demo.r("expense.subcontract")?);
    // The subcontractor develops the mobile application: its project in the cost address.
    let project = match (demo.get(PROJECT_TYPE), demo.find_ref(PROJECT_MOBILE)) {
        (Some(Value::String(code)), Some(id)) => Some((code.clone(), id)),
        _ => None,
    };
    let receipt = service_receipt_of(
        demo,
        d26,
        SupplierDeal {
            counterparty: Ref::new(cp),
            contract: Ref::new(contract),
            number: format!("А-{m:02}"),
        },
        Service {
            item,
            price: SUBCONTRACTOR,
            expense,
        },
        project,
    )?;
    demo.put(
        "payable.subcontractor",
        json!({"doc": id_of(&receipt)?, "amount": receipt["totals"]["total"]}),
    )
}

/// The last day: the act to the nonresident in USD (the place of supply is abroad, so it is not
/// subject to VAT; declaration line 5).
fn export_act(demo: &mut Demo<'_, '_>) -> Result<()> {
    let (m, i) = (
        demo.month,
        usize::try_from(demo.calendar_index()).map_err(Error::internal)? % EXPORT_USD.len(),
    );
    let last = demo.last_day(m)?;
    let (cp, contract) = (demo.r("cp.export")?, demo.r("contract.export")?);
    let item = demo.r("item.development")?;
    let f = SalesInvoiceHeader::F;
    let header = Body::new()
        .set(f.counterparty, Ref::new(cp))
        .set(f.contract, Ref::new(contract))
        .set(PricesFields::F.vat_mode, VatMode::None);
    let row = service_row(item, one(), price_of(EXPORT_USD[i])?);
    let tables = Body::new().table(SalesInvoiceTables::F.services, [row]);
    demo.post(SalesInvoice::CODE, last, header.into(), tables.into())?;
    demo.put("receivable.export", json!({"amount": EXPORT_USD[i]}))
}

/// The supplier of a service, its contract and its incoming number.
struct SupplierDeal {
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
    number: String,
}

/// A service bought: the item, its price and the expense item.
struct Service {
    item: Id,
    price: i64,
    expense: Id,
}

/// Posts a receipt of one unit of a service to administrative expenses (92); the incoming date is
/// `date`.
fn service_receipt(
    demo: &mut Demo<'_, '_>,
    date: Date,
    deal: SupplierDeal,
    service: Service,
) -> Result<Value> {
    service_receipt_of(demo, date, deal, service, None)
}

/// [`service_receipt`] with the value of a type of analytics in the cost address of the row
/// (`(code of the type, value)`).
fn service_receipt_of(
    demo: &mut Demo<'_, '_>,
    date: Date,
    deal: SupplierDeal,
    service: Service,
    analytics: Option<(String, Id)>,
) -> Result<Value> {
    let f = PurchaseReceiptHeader::F;
    let header = Body::new()
        .set(f.counterparty, deal.counterparty)
        .set(f.contract, deal.contract)
        .set(f.supplier_number, deal.number)
        .set(f.supplier_date, date);
    let row = service_row(service.item, one(), Price::from_int(service.price)).set(
        ReceiptServiceRow::F.expense,
        CostAddress::by_kind(
            acc::ADMINISTRATIVE_EXPENSES.account(),
            [(ExpenseItem::CODE, Some(service.expense))]
                .into_iter()
                .chain(
                    analytics
                        .as_ref()
                        .map(|(code, id)| (code.as_str(), Some(*id))),
                ),
        )?,
    );
    demo.post(
        PurchaseReceipt::CODE,
        date,
        header.into(),
        Body::new()
            .table(PurchaseReceiptTables::F.services, [row])
            .into(),
    )
}
