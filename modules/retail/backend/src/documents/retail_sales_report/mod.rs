//! «Звіт про роздрібні продажі (Z-звіт)» (`retail.sales_report`).
//!
//! One document is one fiscal report (Z-report) of one shift of one PRRO (Закон № 265/95-ВР «Про
//! застосування реєстраторів розрахункових операцій…», ст. 3: a daily fiscal report and the book of
//! settlement operations; the PRRO itself is an external system, and the module accounts for its
//! totals). The document's date is the date the shift was closed.
//!
//! A shift that crosses midnight (a night shift) is split by the calendar days of its checks: the
//! table «Розбивка за днями чеків» gives each day's totals by forms of payment, and a row gives its
//! day (`checkDate`; blank means the document date). The liabilities arise on the day of the sale
//! (ПКУ п. 187.1 «б»), and the tax invoice of the daily totals is made on that day «незалежно від
//! дати формування Z-звіт» (ЗІР 101.06 № 44012): for the checks of an earlier day, the revenue, the
//! VAT, the disposal of goods, the day's cash and the VAT module events are booked on that day (the
//! document's sequence, `posting::day_moment`). A shift that crosses a month end without the split
//! is rejected; one that crosses midnight within a month gets a warning.
//!
//! Posting per sale row `n` (cash/card/other are the shares of the payment totals allocated to the
//! rows by amount, `Amount::allocate`):
//!
//! | Dt | Ct | amount |
//! |---|---|---|
//! | 308 [cash desk, customer_receipts] | 702 [item] (703 — services) | cash_n |
//! | 301 [cash desk] | 308 [cash desk] | the cash of the day handed to the desk (308 / 301 — issued for refunds) |
//! | 333 [customer_receipts] | 702 [item] | card_n |
//! | `otherPaymentAccount` | 702 [item] | other_n |
//! | 702 [item] | 643 [Неплатник, Роздрібна торгівля] | VAT_n (п. 187.1 ПКУ: the first event) |
//! | 902 [item] | 282 [item, store] (qty) | sale_n, at the accounting sale value |
//!
//! The cash of the checks is rounded (Постанова НБУ № 25 п. 4, 4-1); the revenue and the VAT are
//! not. The rounding is no discount, so the rows and the base of ПКУ п. 188.1 are the sums before
//! it. Received less than due is Dt 949 Ct 702, more is Dt 308 Ct 719; for the returns, paid out
//! less is Dt 704 (702) Ct 719, more is Dt 949 Ct 308. The Z-report gives one signed sum of the
//! shift for the sales and one for the returns; the cash in the register is the sum after the
//! rounding.
//!
//! A same-day return is a red storno of the same entries (the daily tax invoice is made on the net
//! amount). A return of goods sold on an earlier day is Dt 704 Ct 308/333 (the refund), Dt 643 Ct
//! 704 (VAT, reduced by an adjustment to the sale day's tax invoice, п. 192.1 ПКУ; past the 1 095
//! days for registering that adjustment, п. 192.1 абз. 2, there is no adjustment: the VAT is
//! written off Dt 949 Ct 643 and posting warns) and Dt 282 Ct 902 at the accounting value at which
//! the goods left 282 on the sale day (reversing that disposal). If the price has changed since,
//! the goods put back on the shelf are revalued to the current price like any goods on hand (Dt 282
//! Ct 285, or Dt 285 / 946 Ct 282).
//!
//! Registers: `cash` of the store's cash desk (net cash), `retail.stock`, `retail.sales`,
//! `vat_events` of «Неплатник» (sales: `shipment` and `payment` per rate, the first event of
//! п. 187.1 ПКУ for both; earlier-day returns: `return` and `payment` with sign −1, `saleDate` in
//! the attributes). The VAT module makes the type 11 daily tax invoices from them.
//!
//! An own product of the organization (the kind of its card) keeps its nature in the revenue and
//! the cost: 701 and 901 instead of 702 and 902 (`documents::common::is_own_product`), whichever
//! way the store is kept.
//!
//! A store kept at cost (`priceAccounting = cost`) writes off the goods with a costing request Dt
//! 902 Ct 281 instead of 282.

/// Print forms of the document.
pub mod print {
    pub mod retail_cash_receipt_order;
    pub mod retail_sales_report_form;
}

mod agent;
mod cash_order;
mod excise;
mod lines;
mod meta;
mod posting;
mod supply;
mod untaxed_goods;
mod validate;

pub use cash_order::{
    Handover, LeftInPrro, handover_of, left_in_prro, numbering_available, reserve_cash_order,
    without_cash_order,
};
pub use excise::lacks_excise;
pub use lines::{
    LineKind, Payments, TaxGroup, ZLine, compute, compute_at, day_payments, is_split, lines_total,
    tax_groups, vat_of,
};
pub use meta::{
    DayLine, PAYMENT_FORMS, Pay, RetailSalesReport, ReturnLine, SaleLine, TaxLine, ZLineBase,
    ZReportHeader, ZReportTables, ZReportTotals,
};
pub use validate::duplicates;

use module_sdk_ledger::document::Phase;
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Kind, TypedRow};

use super::common::store_for_recalc;
use super::fields::StoreField;
use crate::model::catalogs::Store;
use crate::model::nonpayer::retail_contract;

/// Code of the document type.
pub const RETAIL_SALES_REPORT: &str = RetailSalesReport::CODE;

/// RPC method of the form command «Присвоїти номер касового ордера».
pub const RESERVE_CASH_ORDER: &str = "retail.salesReport.reserveCashOrderNumber";

/// Whether the adjustment to the tax invoice of the sale day `sale` for a return on `on` can no
/// longer be registered: «не може бути зареєстрований … пізніше 1095 календарних днів з дати
/// складання податкової накладної» (ПКУ п. 192.1 абз. 2). The term is the VAT module's dated norm,
/// read through the port `module_sdk_ledger::ports::IssuedTaxInvoices` (the retail module does not
/// see it). A return of goods sold earlier is still accepted, because it is a real operation, but
/// no return event goes to the VAT module and its VAT is written off Dt 949 Ct 643. Without the VAT
/// module there is no tax invoice to adjust, so nothing expires.
pub fn adjustment_expired(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    sale: Date,
    on: Date,
) -> Result<bool> {
    Ok(adjustment_last_day(ctx, sale)?.is_some_and(|last| on > last))
}

/// The last day an adjustment to the tax invoice of the sale day `sale` can be registered (the
/// VAT module through the port; `None` without it).
pub fn adjustment_last_day(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    sale: Date,
) -> Result<Option<Date>> {
    ctx.port::<dyn module_sdk_ledger::ports::IssuedTaxInvoices>()
        .map(|vat| vat.adjustment_last_day(ctx, sale))
        .transpose()
}

/// The expense item for the VAT of a return whose adjustment can no longer be registered (Dt 949).
pub const EXPIRED_RETURN_VAT_ITEM: &str = "expired_return_vat";

/// Header field with the number of the cash order of the Z-report (mod-cash).
pub const CASH_ORDER_FIELD: module_sdk_ledger::typed::FieldId<String, ZReportHeader> =
    ZReportHeader::F.cash_order_number;

/// The kind of the cash order of the Z-report, written with the number (`engine::cash::ORDER_KIND_FIELD`).
pub const CASH_ORDER_KIND_FIELD: module_sdk_ledger::typed::FieldId<String, ZReportHeader> =
    ZReportHeader::F.cash_order_kind;

pub struct RetailSalesReportType;

/// Drops the tax groups without a rate from the report of a shop that is not a payer of VAT: they
/// mean nothing ([`tax_groups`]), the form does not show them ([`ZReportTables::taxes`]), and the
/// blank rate would stop the posting. A group with its rate stays as it was entered.
fn drop_groups_without_rate(doc: &mut Document) {
    let rate = meta::TaxLine::F.rate.name();
    if let Some(groups) = doc.tables.get_mut(ZReportTables::F.taxes.name()) {
        groups.retain(|group| {
            let rate = group.get(rate);
            rate.is_some_and(|rate| !derived::blank(rate))
        });
    }
}

impl DocumentType for RetailSalesReportType {
    fn meta(&self) -> DocumentTypeMeta {
        meta::meta()
    }

    fn new_draft(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        let h = ZReportHeader::F;
        if let Some(c) = retail_contract(ctx, &doc.org)? {
            doc.header
                .write(h.contract, module_sdk_ledger::typed::Ref::new(c));
        }
        let stores = Store::of_org(ctx, &doc.org)?;
        if let [only] = stores.as_slice() {
            // The fiscal number of its PRRO is a derived field (`documents::derived`).
            doc.header.write(StoreField::F.store, only.id);
        }
        Ok(())
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        cash_order::write_kind(doc)?;
        excise::write_mark(ctx, doc)?;
        // saturate(input): `fill` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let h = ZReportHeader::read_draft(&doc.header).value;
        let store = store_for_recalc(ctx, doc, h.store.store)?;
        agent::fill(ctx, doc, store.as_ref())?;
        let payer = ctx.is_vat_payer(&doc.org, doc.date)?;
        if !payer {
            drop_groups_without_rate(doc);
        }
        let lines = compute(ctx, doc, store.as_ref(), payer)?;
        let (mut sales, mut returns, mut vat, mut sale) =
            (Amount::ZERO, Amount::ZERO, Amount::ZERO, Amount::ZERO);
        let mut excise = None;
        let (t, sl, rl) = (ZReportTables::F, SaleLine::F, ReturnLine::F);
        for l in &lines {
            if let Some(of_line) = &l.excise {
                let total = excise.get_or_insert(Amount::ZERO);
                *total += match l.kind {
                    LineKind::Sale => of_line.amount,
                    LineKind::SameDayReturn | LineKind::EarlierReturn => -of_line.amount,
                };
            }
            let of_row = l.excise.as_ref().map(|excise| excise.amount);
            match l.kind {
                LineKind::Sale => {
                    if let Some(row) = doc.rows_mut(t.sales.name()).get_mut(l.row) {
                        row.write(sl.sale, l.sale);
                        row.write(sl.vat, l.vat);
                        row.write_opt(sl.excise, of_row);
                    }
                    sales += l.amount.amount();
                    vat += l.vat;
                    sale += l.sale;
                }
                LineKind::SameDayReturn | LineKind::EarlierReturn => {
                    if let Some(row) = doc.rows_mut(t.returns.name()).get_mut(l.row) {
                        row.write(rl.sale, l.sale);
                        row.write(rl.vat, l.vat);
                        row.write_opt(rl.excise, of_row);
                        row.write(rl.revaluation, l.revaluation);
                    }
                    returns += l.amount.amount();
                    // The VAT in the totals is that of the events, that is, of the liabilities: a
                    // return past the term of п. 192.1 абз. 2 ПКУ decreases none.
                    if !(l.kind == LineKind::EarlierReturn
                        && match l.sale_date {
                            Some(d) => adjustment_expired(ctx, d, doc.date)?,
                            None => false,
                        })
                    {
                        vat -= l.vat;
                    }
                    sale -= l.sale;
                }
            }
        }
        let tt = ZReportTotals::F;
        doc.totals.write(tt.sales, sales);
        doc.totals.write(tt.returns, returns);
        doc.totals.write(tt.vat, vat);
        doc.totals.write_opt(tt.excise, excise);
        doc.totals.write(tt.sale, sale);
        doc.totals.write(tt.total, sales - returns);
        Ok(())
    }

    /// The warnings of the Z-report about itself ([`validate::warnings`]): in the form.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        out.notices(validate::warnings(ctx, doc)?);
        Ok(())
    }

    /// Compares the service cash with the day's cash orders (other documents), so it is reported
    /// when the document is posted, not in its form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        out.notices(validate::service_cash_warnings(ctx, doc)?);
        out.notices(validate::untaxed_sales_warnings(ctx, doc)?);
        Ok(())
    }

    fn on_copy(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _source: &Document,
    ) -> Result<()> {
        // A copy is another shift: the fiscal number of the report is not copied.
        let h = ZReportHeader::F;
        for key in [
            h.z_fiscal_number.name(),
            h.shift_number.name(),
            h.shift_opened_at.name(),
            h.shift_closed_at.name(),
        ] {
            doc.header.shift_remove(key);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// Registers the document type.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    use module_sdk_ledger::stock::MovesStock;
    m.document(RetailSalesReportType)
        .place(crate::model::MODULE, 20)
        .moves_stock()
        // Moves the cash of its cash desk (the revenue in cash, Положення НБУ № 148).
        .legal_paths(module_sdk_ledger::cash::register::RULES)
        .typed::<RetailSalesReport>()
        .supply_lines(&[module_sdk_ledger::vat::supply::SellerCap::Sells])
        .invariants();
}

/// Registers the print forms of the document.
pub(super) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::retail_sales_report_form::SalesReportForm)
        .print_form(print::retail_cash_receipt_order::ZCashOrder);
}
