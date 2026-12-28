//! Calculator `trade.min_base`: the minimum VAT base of a supply of goods.
//!
//! **Basis.** п. 188.1 ПКУ: the base of a supply of goods may not be lower than their purchase
//! price. The tax liabilities on the difference are recorded by a separate tax invoice with the
//! reason type 15 «складена на суму перевищення ціни придбання товарів/послуг над фактичною ціною
//! їх постачання» (Порядок заповнення ПН, наказ МФУ від 31.12.2015 № 1307). The exemptions of
//! п. 188.1 абз. 2 ПКУ are exactly three: prices under state regulation, gas for the needs of the
//! population, electricity priced on the market.
//!
//! **What the calculator does.** The purchase price of sold goods is known only after the
//! `inventory.costing` calculator of `mod-inventory` has written them off, so this calculator
//! watches `stock`. For every posted `trade.sales_invoice` of a VAT payer whose write-off was
//! (re)valued it compares, line by line, the cost written off with the base of the line (the amount
//! without VAT in UAH, kept in the costing request as `attrs.tradeSale`). If the base is lower, it
//! books, per VAT rate:
//!
//! * Dt 949 «Інші витрати операційної діяльності» (expense item «ПДВ на різницю між ціною придбання
//!   і ціною продажу») Ct 641 «Розрахунки за податками» (ПДВ): the VAT on the difference, a
//!   liability of the supply (`module_sdk_ledger::vat::liability`) that is not charged to the
//!   buyer;
//! * a `vat_events` movement `direction = out`, `event = min_base` with `amountWithVat` = base
//!   difference + VAT, `vatAmount`, `rateBp`, `attrs = {vatRate, docType, base}`: the event of the
//!   reason-15 tax invoice that `mod-vat` draws up (it books nothing, since the liability is on 641
//!   already).
//!
//! Self-made products (`item.kind = product`) are compared with their ordinary price
//! (`module_sdk_ledger::vat::min_base::comparison_base`), not with the cost. Services are compared
//! with the purchase price of the receipt the row names, otherwise with the latest one on the date
//! of the sale. Purchases and sales of
//! services write [`SERVICES_REGISTER`], which the calculator watches too, so a purchase entered,
//! changed, redated or unposted after the sale re-evaluates the sale (the entries depend only on
//! the documents and their dates). A return from the buyer reverses the share of the returned goods
//! ([`crate::documents::customer_return::min_base::book`] with the sign −1).
//!
//! The rules of the comparison, the liabilities of a document's goods and their booking belong to
//! the core service `module_sdk_ledger::vat::min_base` (the transfers on commission use it too);
//! this calculator adds the services of a sale.
//!
//! Lines without VAT (`0_export`, `0_domestic`, `exempt`), lines with an exemption of п. 188.1
//! chosen in the row (`minBaseExempt`) and organizations that are not VAT payers are skipped. The
//! accounting policy cannot switch the check off: п. 188.1 абз. 2 ПКУ has no general exemption.

use std::collections::BTreeSet;

use crate::documents::common::TradeHeader;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::{
    min_base,
    min_base::{ByRate, MinBaseLine, line_liability},
};

use crate::documents::PurchaseReceipt;
use crate::documents::codes::SALES_INVOICE;
use crate::documents::model::FreeServicePurpose;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::links::Mentions;
use module_sdk_ledger::typed::{Link, Ref, RegisterRecord};

use crate::registers::trade_services::{
    SERVICES_REGISTER, ServiceMove, ServiceSaleData, ServiceSide,
};

/// Source code of the calculator's entries and movements.
pub const CODE: &str = "trade.min_base";
/// `event` of the `vat_events` movement (of the core service).
pub const EVENT: &str = min_base::EVENT;

/// A purchase of a service: its receipt, the quantity and the amount without VAT, UAH.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ServicePurchase {
    pub receipt: Id,
    qty: Qty,
    amount: Amount,
}

impl ServicePurchase {
    pub fn qty(&self) -> Qty {
        self.qty
    }

    /// The price without VAT, UAH per unit.
    pub fn unit(&self) -> Exact {
        Exact::new(self.amount.decimal() / self.qty.decimal())
    }
}

/// The purchases of the service `item` on or before `date`, the latest first; within one document
/// its lines in their order.
pub(crate) fn service_purchases(
    ctx: &dyn PostingReads,
    org: &Id,
    item: Ref<Item>,
    date: Date,
) -> Result<Vec<ServicePurchase>> {
    let f = ServiceMove::F;
    let q = MovementQuery::new(SERVICES_REGISTER, *org)
        .filter(
            DimFilter::new()
                .dim(f.item, &item)
                .dim(f.side, &ServiceSide::Purchase),
        )
        .through(MomentBound::end_of_day(date));
    let mut found = Vec::new();
    for m in ctx.movements(&q)? {
        let r = ServiceMove::from_movement(&m)?;
        if r.qty.is_positive() {
            let purchase = ServicePurchase {
                receipt: m.recorder_id,
                qty: r.qty,
                amount: r.amount,
            };
            found.push((m.moment, m.line_no, purchase));
        }
    }
    found.sort_by_key(|(moment, line, _)| (std::cmp::Reverse(*moment), *line));
    Ok(found.into_iter().map(|(_, _, p)| p).collect())
}

/// How much of the service `item` the other sales of the organization of `doc` name the receipt `act`
/// for.
pub(crate) fn resold_by(
    ctx: &dyn PostingReads,
    doc: &Document,
    item: Ref<Item>,
    act: &Link<Mentions, PurchaseReceipt>,
) -> Result<Qty> {
    let f = ServiceMove::F;
    let q = MovementQuery::new(SERVICES_REGISTER, doc.org).filter(
        DimFilter::new()
            .dim(f.item, &item)
            .dim(f.side, &ServiceSide::Sale),
    );
    let mut sold = Qty::ZERO;
    for m in ctx.movements(&q)? {
        if m.recorder_id != doc.id
            && ServiceSaleData::of(m.attrs.as_ref())?.purchase == Some(act.id())
        {
            sold += ServiceMove::from_movement(&m)?.qty;
        }
    }
    Ok(sold)
}

/// The purchase price without VAT (UAH per unit) of a service resold on `date`: of the receipt the
/// row names («таких товарів/послуг», п. 188.1 ПКУ), otherwise of its latest purchase. A named
/// receipt that is no longer posted gives the latest one too.
fn service_purchase_price(
    ctx: &ReadCtx<'_>,
    org: &Id,
    item: Ref<Item>,
    date: Date,
    sale: &ServiceSaleData,
) -> Result<Option<Exact>> {
    let purchases = service_purchases(ctx, org, item, date)?;
    let named = purchases.iter().find(|p| Some(p.receipt) == sale.purchase);
    Ok(named.or(purchases.first()).map(ServicePurchase::unit))
}

/// Adds the minimum-base liabilities of the services of a sale (п. 188.1 ПКУ: «товарів/ послуг») to
/// `by_rate` as `(base difference, VAT)`, for every taxed service line below the latest purchase
/// price of the service.
fn services_liability(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    by_rate: &mut ByRate,
    promotion: &mut ByRate,
) -> Result<()> {
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    for m in ctx.recorder_movements(&doc.id)? {
        if m.register != SERVICES_REGISTER {
            continue;
        }
        let r = ServiceMove::from_movement(&m)?;
        if r.side != ServiceSide::Sale {
            continue;
        }
        let data = ServiceSaleData::of(m.attrs.as_ref())?;
        let Some(unit) = service_purchase_price(ctx, &doc.org, r.item, doc.date, &data)? else {
            continue;
        };
        // A free service promoting sales: selling expenses (93).
        let purpose = data.purpose()?;
        // A line without a rate of the law bears no liabilities on the difference.
        let Some(rate) = data.rate else {
            continue;
        };
        let line = MinBaseLine {
            net: r.amount,
            rate,
            exempt: data.exempt,
        };
        let bought = (unit * Exact::from(r.qty)).round(Rounding::Kopeck);
        if let Some((base, vat)) = line_liability(&rates, &line, bought) {
            let to = match purpose {
                Some(FreeServicePurpose::SalesPromotion) => &mut *promotion,
                Some(FreeServicePurpose::Other) | None => &mut *by_rate,
            };
            min_base::add(to, line.rate, base, vat);
        }
    }
    Ok(())
}

/// See the module documentation.
pub struct MinBaseCalculator;

impl Calculator for MinBaseCalculator {
    fn code(&self) -> &str {
        CODE
    }

    /// What it reads besides the books (`Calculator::reads`): the classes that its runs read; every
    /// run is checked against them.
    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &["accounting_policy", "tax_status"],
            cards: &["item", "organization"],
            posted_cards: &["expense_item", "tax", "vat_balance_kind"],
            tables: &[],
            document_tables: &[],
        }
    }
    fn label(&self) -> Option<&str> {
        Some("Мінімальна база ПДВ")
    }

    fn watches(&self) -> &[&str] {
        &["stock", SERVICES_REGISTER]
    }

    // No `after`: the cost written off by `inventory.costing` (derived `stock` movements) re-triggers the
    // calculator, so it converges in the next round; it is registered before `inventory.costing`.

    /// Dt 949 Ct 641 (Dt 643 Ct 949 of a return), Dt 93 Ct 641 of a free service
    /// promoting sales and the `vat_events` event of the reason-15 tax invoice.
    fn writes(&self) -> Writes {
        Writes {
            registers: &["vat_events"],
            accounts: const {
                &[
                    module_sdk_ledger::acc::TAXES.code(),
                    module_sdk_ledger::acc::TAX_LIABILITIES.code(),
                    module_sdk_ledger::acc::SELLING_EXPENSES.code(),
                    module_sdk_ledger::acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
                ]
            },
            ..Writes::NOTHING
        }
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        let mut recorders: BTreeSet<Id> = BTreeSet::new();
        // A purchase (or a sale) of a service changed from `from`: every sale of the service on
        // that day or later compares with a purchase price that may have changed.
        let mut services: BTreeSet<String> = BTreeSet::new();
        for key in keys.iter().filter(|k| k.register == SERVICES_REGISTER) {
            // The first dimension of the key is the service (`ServiceMove::item`). A stored
            // dimension that is not an id means a damaged database, reported by the dimension
            // rather than leaving a service out of the minimum base (п. 188.1 ПКУ).
            if let Some(item) = key.dim(0)
                && services.insert(item.to_string())
                && let Some(item) = module_sdk_ledger::stored_id(
                    Some(item),
                    &format!("вимір «{}» регістру послуг", ServiceMove::F.item.label()),
                )?
            {
                let f = ServiceMove::F;
                let q = MovementQuery::new(SERVICES_REGISTER, *org)
                    .filter(
                        DimFilter::new()
                            .dim(f.item, &Ref::new(item))
                            .dim(f.side, &ServiceSide::Sale),
                    )
                    .after(MomentBound::start_of_day(from.date));
                recorders.extend(tx.movements(&q)?.into_iter().map(|m| m.recorder_id));
            }
        }
        recorders.extend(min_base::recorders_of_keys(tx, org, keys, from)?);
        for id in recorders {
            rebuild(tx, &id)?;
        }
        Ok(())
    }
}

/// Rebuilds the minimum-base entries and events of one sale.
fn rebuild(tx: &mut DerivedTx<'_, '_>, id: &Id) -> Result<()> {
    tx.delete_gl_entries(id, None)?;
    tx.delete_movements(id, None)?;
    let Some(doc) = tx.document_opt(id)? else {
        return Ok(());
    };
    // The document may still be saved as a draft while its posting runs the calculators: the
    // costing requests (deleted on unposting) tell that it is being posted.
    if doc.doc_type != SALES_INVOICE {
        return Ok(());
    }
    let read = tx.read();
    if !min_base::enabled(&read, &doc.org, doc.date)? {
        return Ok(());
    }
    // goods: the cost written off by `inventory.costing` against the base of the line
    let mut by_rate = min_base::goods_liabilities(&read, id, doc.date)?;
    // Goods sold beyond the stock: their purchase price became known on the date of the receipt
    // that covered them, so the change is dated then.
    let covers = min_base::cover_liabilities(&read, id, doc.date)?;
    // services: the latest purchase price of the service (п. 188.1 ПКУ «товарів/послуг»)
    let mut promotion = ByRate::new();
    services_liability(&read, &doc, &mut by_rate, &mut promotion)?;
    if by_rate.is_empty() && promotion.is_empty() && covers.is_empty() {
        return Ok(());
    }
    let cp = crate::documents::common::required_counterparty(&doc.header, "Покупець")?.id();
    let contract = doc
        .header
        .read(TradeHeader::F.contract)?
        .ok_or_else(|| {
            Error::field(
                TradeHeader::F.contract.name(),
                "Не заповнено поле «Договір»",
            )
        })?
        .id();
    let mut set = MovementSet::new();
    min_base::book(
        &read,
        &mut set,
        &by_rate,
        module_sdk_ledger::typed::Ref::new(cp),
        module_sdk_ledger::typed::Ref::new(contract),
        1,
        &doc,
        None,
    )?;
    for c in &covers {
        min_base::book_cover(
            &read,
            &mut set,
            c,
            module_sdk_ledger::typed::Ref::new(cp),
            module_sdk_ledger::typed::Ref::new(contract),
            &doc,
        )?;
    }
    if !promotion.is_empty() {
        let item = read.require_catalog_by_code(
            <module_sdk_ledger::kinds::ExpenseItem as module_sdk_ledger::typed::Kind>::CODE,
            crate::setup::seed::FREE_SERVICE_PROMOTION_ITEM,
        )?;
        min_base::book_with(
            &read,
            &mut set,
            &doc,
            min_base::MinBaseBooking {
                by_rate: &promotion,
                expense: min_base::MinBaseExpense::Selling(item.id),
                counterparty: cp,
                contract,
                sign: 1,
                sale: None,
            },
        )?;
    }
    let recorder = Recorder::of(&doc);
    tx.write_movements(&recorder, set)
}
