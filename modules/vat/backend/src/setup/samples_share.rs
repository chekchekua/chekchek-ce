//! Builds the sample «Річний перерахунок частки ПДВ (п. 199.4)» and «Заява зі скаргою (Д6)»
//! documents for the print samples (`ledgerd print-samples`, the server test
//! `every_print_form_prints_on_the_demo_year`).
//!
//! The demo year has no purchases used partly in taxable supplies. So the builder enters the share
//! of the year before (40 %, in the VAT section of the accounting policy) and adds, in December of
//! the demo year, the act of a lease (its first event) and the incoming tax invoice for the lease
//! of an office used in both kinds of supplies («Частково в оподатковуваних операціях»), the
//! consolidated tax invoice of type 08 code 2 and the recalculation of 31 December by the demo
//! year's supplies. It also adds an application with a complaint about a supplier that has not
//! registered its tax invoice. Catalog items get the suffix «(зразок)»; the server runs the builder
//! in a savepoint that it rolls back. Every document goes through the RPC methods the clients use.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{
    CONTRACT_KIND_PURCHASE, ContractData, ContractVatMode, CounterpartyData, CounterpartyKind,
    ExpenseItemData, ExpenseKind, ItemData, ItemKind, Unit,
};
use module_sdk_ledger::kernel::NetAmount;
use module_sdk_ledger::kinds::{Contract, Counterparty, ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Body, Kind, Link, Ref};
use module_sdk_ledger::vat::VatRate;

use super::samples::post_doc;
use crate::invoices::documents::incoming_tax_invoice::{
    IncomingTaxInvoice, IncomingTaxInvoiceHeader,
};
use crate::invoices::documents::rows::{InvoicePrice, InvoiceQty, InvoiceRow, InvoiceTables};
use crate::invoices::documents::tax_invoice::{TaxInvoice, TaxInvoiceHeader};
use crate::invoices::queries::first_event::load_special;
use crate::model::MODULE;
use crate::model::codes::{Consolidated, CreditUsage, FirstEvent};
use crate::model::policy::{SHARE_OPTION, SHARE_YEAR_OPTION};
use crate::model::reasons::ReasonType;
use crate::model::sources::GOODS_RECEIPT;
use crate::vat_return::documents::complaint::{
    COMPLAINT, ComplaintHeader, ComplaintKind, ComplaintRow, ComplaintTables,
};
use crate::vat_return::documents::share_recalc::SHARE_RECALC;

/// Document types the builder covers.
pub const TYPES: &[&str] = &[SHARE_RECALC, COMPLAINT];

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::print::samples::Samples>(
        module_sdk_ledger::print::samples::sample(TYPES, build),
    );
}

fn id_of(v: &Value) -> Result<Id> {
    v["id"]
        .as_str()
        // saturate(own_value): demo database: the id in the server's own answer; a missing id is
        // reported just below (ok_or_else)
        .and_then(|s| Id::parse(s).ok())
        .ok_or_else(|| Error::internal("зразок перерахунку частки ПДВ: немає id"))
}

fn item(ctx: &mut WriteCtx<'_>, ty: &str, name: &str, data: Body) -> Result<Id> {
    let v = ctx.call_method(
        "catalog.save",
        json!({"type": ty, "item": {"name": name, "data": Value::from(data)}}),
    )?;
    id_of(&v)
}

/// The card of a legal entity that is a VAT payer.
fn vat_payer(edrpou: &str, ipn: &str) -> Body {
    let f = CounterpartyData::F;
    Body::new()
        .set(f.kind, CounterpartyKind::Legal)
        .set(f.edrpou, edrpou.into())
        .set(f.ipn, ipn.into())
        .set(f.vat_payer, true)
}

/// Builds the samples for `org` in December of `year`.
pub fn build(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<BTreeMap<String, Id>> {
    let samples = Samples { org, year };
    samples.enter_share_of_year_before(ctx)?;
    let lease = samples.lease(ctx)?;
    samples.lease_act(ctx, &lease)?;
    let invoice = samples.incoming_invoice(ctx, &lease)?;
    samples.compensating_invoice(ctx, &lease, invoice)?;
    let recalc = post_doc(ctx, SHARE_RECALC, org, samples.december(31)?, None, None)?;
    let complaint = samples.complaint(ctx)?;
    Ok(BTreeMap::from([
        (SHARE_RECALC.to_string(), id_of(&recalc)?),
        (COMPLAINT.to_string(), complaint),
    ]))
}

/// The organization and the demo year of the samples.
struct Samples {
    org: Id,
    year: i32,
}

/// The lease of an office used in both kinds of supplies (ст. 199 ПКУ).
struct Lease {
    landlord: Id,
    contract: Id,
    office: Id,
}

impl Samples {
    fn date(&self, month: u32, day: u32) -> Result<Date> {
        Date::from_ymd_opt(self.year, month, day)
            .ok_or_else(|| Error::internal("зразок перерахунку частки ПДВ: некоректний рік"))
    }

    fn december(&self, day: u32) -> Result<Date> {
        self.date(12, day)
    }

    /// The share of the year before the demo year, entered as a payer that starts accounting in the
    /// program would (п. 199.2 ПКУ; the demo database has no supplies of that year): 40 %.
    fn enter_share_of_year_before(&self, ctx: &mut WriteCtx<'_>) -> Result<()> {
        let from = self.date(1, 1)?;
        let mut policy = ctx.policy(&self.org, from)?;
        let section = Value::Object(serde_json::Map::from_iter([
            (SHARE_OPTION.to_string(), json!("40")),
            (SHARE_YEAR_OPTION.to_string(), json!(self.year - 1)),
        ]));
        policy.merge_json(MODULE, section);
        ctx.set_policy_with_warnings(&self.org, from, &policy)?;
        Ok(())
    }

    fn lease(&self, ctx: &mut WriteCtx<'_>) -> Result<Lease> {
        let landlord = item(
            ctx,
            Counterparty::CODE,
            "ТОВ «Офіс-центр» (зразок)",
            vat_payer("45000004", "450000040004"),
        )?;
        let service = ctx
            .require_catalog_by_code(Unit::CODE, Unit::SERVICE.code())?
            .id;
        let i = ItemData::F;
        let office = item(
            ctx,
            Item::CODE,
            "Оренда офісного приміщення (зразок)",
            Body::new()
                .set(i.kind, ItemKind::Service)
                .set(i.unit, Ref::new(service))
                .set(i.vat_rate, VatRate::Twenty)
                .set(i.dkpp, "68.20".into()),
        )?;
        let c = ContractData::F;
        let contract = item(
            ctx,
            Contract::CODE,
            "Договір оренди офісу (зразок)",
            Body::new()
                .set(c.org, Ref::new(self.org))
                .set(c.counterparty, Ref::new(landlord))
                .set(c.kind, CONTRACT_KIND_PURCHASE.into())
                .set(c.vat_mode, ContractVatMode::Excluded),
        )?;
        Ok(Lease {
            landlord,
            contract,
            office,
        })
    }

    /// The lease act is the first event of the purchase (п. 198.2 ПКУ), and the credit and the
    /// compensating liabilities follow it.
    fn lease_act(&self, ctx: &mut WriteCtx<'_>, lease: &Lease) -> Result<()> {
        let e = ExpenseItemData::F;
        let rent = item(
            ctx,
            ExpenseItem::CODE,
            "Оренда офісу (зразок)",
            Body::new()
                .set(e.account, acc::ADMINISTRATIVE_EXPENSES.account())
                .set(e.kind, ExpenseKind::Admin),
        )?;
        // The purchase document of goods and services of the application (`Cap::GoodsReceipt`,
        // «Надходження товарів і послуг»): the VAT module does not name a document of trade.
        let receipt = ctx
            .app()
            .documents_with(GOODS_RECEIPT)
            .first()
            .cloned()
            .ok_or_else(|| {
                Error::internal("зразок перерахунку частки ПДВ: немає документа надходження")
            })?;
        // `json!`, not a structure: this is a trade document, whose structure the VAT module cannot
        // see (module boundaries)
        let doc = json!({
            "type": receipt, "org": self.org.to_string(), "date": self.december(1)?,
            "header": {
                "counterparty": lease.landlord, "contract": lease.contract, "vatMode": "EXCLUDED",
            },
            "tables": {"services": [{
                "item": lease.office, "qty": "1", "price": "50000",
                "expense": {"analytics": {"expense_item": rent}},
            }]},
        });
        ctx.call_method("doc.save", json!({"doc": doc, "post": true}))?;
        Ok(())
    }

    fn incoming_invoice(&self, ctx: &mut WriteCtx<'_>, lease: &Lease) -> Result<Id> {
        let r = InvoiceRow::F;
        let f = IncomingTaxInvoiceHeader::F;
        let day = self.december(2)?;
        let header = Body::new()
            .set(f.counterparty, Ref::new(lease.landlord))
            .set(f.contract, Ref::new(lease.contract))
            .set(f.supplier_number, "41".into())
            .set(f.supplier_date, day)
            .set(f.registration_date, day)
            .set(f.credit_usage, CreditUsage::Mixed);
        let row = Body::new()
            .set(r.item, Ref::new(lease.office))
            .set(r.qty, InvoiceQty::ONE)
            .set(r.price, InvoicePrice::of_price(Price::from_int(50_000)))
            .set(r.vat_rate, VatRate::Twenty);
        let rows = Body::new().table(InvoiceTables::F.goods, [row]);
        let invoice = post_doc(
            ctx,
            IncomingTaxInvoice::CODE,
            self.org,
            day,
            Some(header),
            Some(rows),
        )?;
        id_of(&invoice)
    }

    /// The consolidated tax invoice of type 08 code 2 on the compensating liabilities of the lease.
    fn compensating_invoice(
        &self,
        ctx: &mut WriteCtx<'_>,
        lease: &Lease,
        incoming: Id,
    ) -> Result<()> {
        let (first, last) = (self.december(1)?, self.december(31)?);
        let mut gross = Amount::ZERO;
        let mut vat = Amount::ZERO;
        for e in load_special(&ctx.read(), &self.org, first, last)? {
            if e.recorder == incoming {
                gross += e.gross;
                vat += e.vat;
            }
        }
        if !vat.is_positive() {
            return Ok(());
        }
        let r = InvoiceRow::F;
        let h = TaxInvoiceHeader::F;
        let header = Body::new()
            .set(h.first_event, FirstEvent::Other)
            .set(h.reason_type, ReasonType::NotObjectSupplies)
            .set(h.consolidated, Consolidated::PartialUse)
            .set(h.source_document, Link::new(incoming))
            .set(h.source_documents, vec![Link::new(incoming)]);
        let row = Body::new()
            .set(r.item, Ref::new(lease.office))
            .set(r.qty, InvoiceQty::ONE)
            .set(r.amount, NetAmount::from_amount(gross - vat))
            .set(r.vat_rate, VatRate::Twenty)
            .set(r.vat, vat);
        let rows = Body::new().table(InvoiceTables::F.goods, [row]);
        post_doc(
            ctx,
            TaxInvoice::CODE,
            self.org,
            last,
            Some(header),
            Some(rows),
        )?;
        Ok(())
    }

    /// An application with a complaint on a supplier that has not registered its tax invoice.
    fn complaint(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let supplier = item(
            ctx,
            Counterparty::CODE,
            "ТОВ «Постачальник» (зразок)",
            vat_payer("46000006", "460000060006"),
        )?;
        let k = ComplaintRow::F;
        let row = Body::new()
            .set(k.kind, ComplaintKind::TaxInvoice)
            .set(k.counterparty, Ref::new(supplier))
            .set(k.doc_date, self.december(3)?)
            .text(k.base, Amount::from_int(10_000))
            .text(k.vat, Amount::from_int(2_000))
            .set(
                k.description,
                "Продавець не зареєстрував податкову накладну в ЄРПН на першу подію (оплата), граничний строк реєстрації минув (п. 201.10 ПКУ)".into(),
            );
        let complaint = post_doc(
            ctx,
            COMPLAINT,
            self.org,
            self.december(31)?,
            Some(Body::new().set(ComplaintHeader::F.sheets, 2)),
            Some(Body::new().table(ComplaintTables::F.rows, [row])),
        )?;
        id_of(&complaint)
    }
}
