//! A new money document and the documents it is created from «на підставі»: an invoice or a sale of
//! a customer, an invoice of or a purchase from a supplier (`Cap::InvoiceForPayment`,
//! `Cap::SupplierInvoiceForPayment`, `Cap::Supply`: the payment), a
//! return of goods (`Cap::SupplyReturn`: the money given back), a sale of non-current assets
//! (`Cap::AssetSale`: the payment), a bank receipt (its refund), a cash withdrawal from the bank
//! (the receipt cash order), an advance report (the return of the remainder or the reimbursement of
//! the overspending). For this module's own documents as a basis there are typed factories
//! (`module_sdk_ledger::typed::FromBasis`): the bank documents and an advance report
//! (`DocDraft<AdvanceReportKind>`), read by their structures. [`check`] says which operations of a
//! base the type has nothing to do with.

use module_sdk_ledger::acc;
use module_sdk_ledger::cash::{HolderKind, main_holder};
use module_sdk_ledger::kernel;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{Side, allocation};

use module_sdk_ledger::app::TypedDocDecl;
use module_sdk_ledger::caps::refs::{
    AssetSalePaid, CashCount, DividendsAccrual, SupplyCustomerPaid, SupplyReturnCustomerPaid,
    SupplyReturnSupplierPaid, SupplySupplierPaid,
};
use module_sdk_ledger::cash::{CashCountView, PaidDealView};
use module_sdk_ledger::catalog::{CatalogFilter, PAGE_MAX};
use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::document::BasedOnCheck;
use module_sdk_ledger::kernel::{CurAmount, Currency};
use module_sdk_ledger::kinds::{
    Contract, Counterparty, InvoiceForPaymentPaid, SupplierInvoicePaid,
};
use module_sdk_ledger::typed::{
    Account, ByCap, CapSource, DocDraft, FieldSet, FromBasis, Kind, Link, NoFields, Ref, Remainder,
    Taken, TypedDocument, TypedRow,
};

use super::MoneyDocSpec;
use super::shared::{BankAmount, CashAmount, MoneyShared};
use crate::documents::advance_report::{
    AdvanceReportKind, AdvanceReportTotals, currency as report_currency,
};
use crate::documents::bank_payment::model::BankPayment;
use crate::documents::bank_receipt::model::BankReceipt;
use crate::documents::cash_expense::model::CashExpense;
use crate::documents::cash_receipt::model::CashReceipt;
use crate::documents::{BANK_PAYMENT, BANK_RECEIPT, CASH_EXPENSE, CASH_RECEIPT};
use crate::model::ops::{Direction, Op};
use crate::queries::invoice_payments::SupplierPaper;

/// The key of the total of a document of any type (`Document::totals`; by a convention of the core,
/// the document amount in its currency). A payment «на підставі» such a document takes this amount.
const SOURCE_TOTAL: &str = "total";

/// A new document gets the default money holder of the organization and what a document «на
/// підставі» gives (the operation, the counterparty and the contract, the amount, the purpose or
/// the basis).
pub(super) fn new_draft(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    _based_on: Option<&Document>,
) -> Result<()> {
    if s.holder_of(doc)?.is_none()
        && let Some(id) = main_holder(ctx, s.holder, &doc.org, doc.date, None)?
    {
        set_holder(s, doc, id);
    }
    // The typed factories «на підставі» below handle the bases (`FromBasis`, registered in
    // `documents::register`); the platform runs them after this. The choice links of `doc.new` fill
    // in the contract if only one fits (`autoFill` of the `contract` field).
    Ok(())
}

/// A payment of a customer's invoice or sale, or of a supplier's purchase (a document of another
/// module, read through the core view [`PaidDealView`]): the operation `op`, the deal party and the
/// contract of the source, the bank account that its payment details name, the total, the invoice,
/// the VAT rate and the purpose.
fn from_paid_deal(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    basis: &CapSource<PaidDealView>,
    op: Op,
    invoice: bool,
    amount: Amount,
    doc: &mut Document,
) -> Result<()> {
    let f = MoneyShared::F;
    let src = &basis.doc;
    s.set_op(doc, op);
    // Copies the deal party and the contract of the source (the same keys in every type).
    if let Some(cp) = basis.view.counterparty {
        doc.header.write(f.counterparty, cp);
    }
    if let Some(contract) = basis.view.contract {
        doc.header.write(f.contract, contract);
    }
    set_deal_holder(ctx, s, doc)?;
    // The buyer pays to the bank account that the payment details of the invoice (sale) name
    // (`module_sdk_ledger::cash::receiving`).
    if s.holder == HolderKind::Bank
        && op == Op::CustomerPayment
        && s.ops.contains(&op)
        && let Some(account) = basis.view.bank_account
    {
        doc.header.write(BankAmount::F.bank_account, account);
    }
    if amount.is_positive() {
        set_amount(ctx, s, doc, amount)?;
    }
    if invoice && s.ops.contains(&op) {
        match s.pays() {
            Side::Customer => doc.header.write(f.invoice, Link::new(src.id)),
            Side::Supplier => doc.header.write(f.supplier_invoice, Link::new(src.id)),
        }
    }
    // The rate of VAT is derived by the recalculation (`recalc::derive_payment_vat_rate`).
    let text = if op == Op::SupplierPayment {
        paid_to_supplier(src, invoice)?
    } else {
        paid_by(&src.number, src.date)
    };
    set_text(s, doc, text);
    Ok(())
}

/// The purpose of a payment by a document that both parties know under `number`.
fn paid_by(number: &str, date: kernel::Date) -> String {
    format!("Оплата згідно з документом {number}{}", dated(Some(date)))
}

/// « від 20.12.2026», nothing without a date.
fn dated(date: Option<kernel::Date>) -> String {
    match date {
        Some(date) => format!(" від {}", kernel::format_date_ua(date)),
        None => String::new(),
    }
}

/// The purpose of a payment to a supplier: the number and the date of the supplier's own paper,
/// because the supplier does not know the number the document has in the program. A blank date of
/// an invoice is the date of the document (the hint of its field); another paper promises no such
/// thing, so without a date it is named by its number alone.
fn paid_to_supplier(src: &Document, invoice: bool) -> Result<String> {
    let paper = SupplierPaper::of(src)?;
    let Some(number) = paper.number else {
        return Ok(paid_by(&src.number, src.date));
    };
    let (named, date) = if invoice {
        ("рахунком", paper.date.or(Some(src.date)))
    } else {
        ("документом", paper.date)
    };
    Ok(format!("Оплата згідно з {named} № {number}{}", dated(date)))
}

/// The payment of dividends accrued by a decision of the participants, for the first participant
/// with a sum left to pay (`dividends::first_due`); a type without the operation gets nothing.
fn from_dividends(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    decision: &Document,
    taken: &Taken,
    doc: &mut Document,
) -> Result<Remainder<()>> {
    if !s.ops.contains(&Op::DividendPayment) {
        return Ok(taken.whole());
    }
    let f = MoneyShared::F;
    s.set_op(doc, Op::DividendPayment);
    super::recalc::fill_fixed_item(ctx, doc, Op::DividendPayment)?;
    let due = super::dividends::first_due(ctx, decision, taken)?;
    if let Some((participant, left)) = *due.get() {
        doc.header.write(f.counterparty, Ref::new(participant));
        // «Видати» of a cash order is derived from the participant (`recalc::derive_issued_to`).
        // Dividends are accrued in hryvnias (account 671).
        set_sum(ctx, s, doc, CurAmount::new(left, Currency::UAH))?;
    }
    let text = format!(
        "Виплата дивідендів згідно з документом {} від {}",
        decision.number,
        kernel::format_date_ua(decision.date)
    );
    set_text(s, doc, text);
    Ok(due.map(|_| ()))
}

/// The four money documents «на підставі» documents of other modules, by their capabilities: the
/// customer pays an invoice for payment (`Cap::InvoiceForPayment`) and a sale
/// (`Cap::Supply(Customer)`), and an invoice of a supplier (`Cap::SupplierInvoiceForPayment`) and a
/// purchase (`Cap::Supply(Supplier)`) are paid to the supplier
/// ([`from_paid_deal`]); a decision on the dividends (`Cap::DividendsAccrual`) gives the payment to
/// a participant ([`from_dividends`]).
macro_rules! from_other_modules {
    ($($kind:ty => $spec:expr),* $(,)?) => {$(
        impl FromBasis<ByCap<InvoiceForPaymentPaid>> for $kind {
            fn from_basis(
                basis: &CapSource<PaidDealView>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                paid_deal(ctx, &$spec, basis, Op::CustomerPayment, Deal::Invoice, taken, doc)
            }
        }
        impl FromBasis<ByCap<SupplyCustomerPaid>> for $kind {
            fn from_basis(
                basis: &CapSource<PaidDealView>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                paid_deal(ctx, &$spec, basis, Op::CustomerPayment, Deal::Supply, taken, doc)
            }
        }
        impl FromBasis<ByCap<SupplierInvoicePaid>> for $kind {
            fn from_basis(
                basis: &CapSource<PaidDealView>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                paid_deal(ctx, &$spec, basis, Op::SupplierPayment, Deal::Invoice, taken, doc)
            }
        }
        impl FromBasis<ByCap<SupplySupplierPaid>> for $kind {
            fn from_basis(
                basis: &CapSource<PaidDealView>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                paid_deal(ctx, &$spec, basis, Op::SupplierPayment, Deal::Supply, taken, doc)
            }
        }
        impl FromBasis<ByCap<DividendsAccrual>> for $kind {
            fn from_basis(
                basis: &CapSource<NoFields>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                from_dividends(ctx, &$spec, &basis.doc, taken, doc)
            }
        }
    )*};
}

/// What a payment «на підставі» pays: an invoice for payment or a document of the debt (a sale,
/// a purchase, a sale of non-current assets).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Deal {
    Invoice,
    Supply,
    Asset,
}

/// What is left to pay of the deal `src` for the payment `draft` of `date` (`took` holds the posted
/// documents that refer to the deal). For an invoice it is its total less the payments, the returns
/// and the price decreases ([`crate::queries::invoice_payments::left_of`], which also reads the
/// documents of the supplies of the invoice). For a sale or a purchase it is the debt left on the document
/// (`module_sdk_ledger::settlements::allocation::debt_left`: its change of the debt with the
/// payments, the returns and the adjustments that refer to it, not above the debt of its contract
/// on `date`).
fn deal_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
    total: Amount,
    deal: Deal,
    (draft, date): (&Id, kernel::Date),
    took: &[Document],
) -> Result<Amount> {
    match deal {
        Deal::Invoice => crate::queries::invoice_payments::left_of(ctx, src, total, draft),
        Deal::Supply => {
            allocation::debt_left(ctx, src, took, kernel::MomentBound::end_of_day(date))
        }
        Deal::Asset => {
            let at = kernel::MomentBound::end_of_day(date);
            // The debt is on one account: that of the buyers (36) or 377.
            Ok(allocation::debt_left(ctx, src, took, at)? + other_debt_left(ctx, src, took, at)?)
        }
    }
}

/// What is left to pay of the debt of `src` on 377 (the account of the sale of a non-current asset,
/// outside the register of the settlements): its entries with those of the documents that refer to
/// it, not above the balance of its contract at `at`. Only a contract in hryvnias has it: a payment
/// in a currency does not close 377.
fn other_debt_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
    took: &[Document],
    at: kernel::MomentBound,
) -> Result<Amount> {
    if deal_currency(ctx, src)? != Currency::UAH {
        return Ok(Amount::ZERO);
    }
    let view = MoneyShared::of(src)?;
    let (Some(counterparty), Some(contract)) = (view.counterparty, view.contract) else {
        return Ok(Amount::ZERO);
    };

    let account = acc::OTHER_DEBTORS.code();
    let subs = [Some(counterparty.to_string()), Some(contract.to_string())];
    let mut by_refs = Amount::ZERO;
    for doc in std::iter::once(src).chain(took) {
        for stored in ctx.recorder_entries(&doc.id)? {
            let entry = &stored.entry;
            if entry.dr.as_str() == account && entry.dr_sub[..2] == subs {
                by_refs += entry.amount;
            }
            if entry.cr.as_str() == account && entry.cr_sub[..2] == subs {
                by_refs -= entry.amount;
            }
        }
    }

    let key = SubcontoKey::new(account, counterparty).sub2(contract);
    let balance = ctx.account_net_of(&src.org, &key, at)?;
    Ok(by_refs.min_of(balance).max_of(Amount::ZERO))
}

/// A payment «на підставі» a deal ([`from_paid_deal`]). If the type pays the deal by the operation
/// `op` (a receipt from the customer, a payment to the supplier), it takes what is left to pay; a
/// type without the operation uses the base as a template (its total).
fn paid_deal(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    basis: &CapSource<PaidDealView>,
    op: Op,
    deal: Deal,
    taken: &Taken,
    doc: &mut Document,
) -> Result<Remainder<()>> {
    let invoice = deal == Deal::Invoice;
    let total = basis
        .doc
        .totals
        // A base without a total has nothing to pay (a blank total is zero); a damaged stored total
        // is an error that names it, not a payment of zero.
        .get_amount(SOURCE_TOTAL)?;
    if !s.ops.contains(&op) {
        from_paid_deal(ctx, s, basis, op, invoice, total, doc)?;
        return Ok(taken.whole());
    }
    let left =
        taken.rest(|took| deal_left(ctx, &basis.doc, total, deal, (&doc.id, doc.date), took))?;
    from_paid_deal(ctx, s, basis, op, invoice, *left.get(), doc)?;
    Ok(left.map(|_| ()))
}

from_other_modules!(
    BankReceipt => BANK_RECEIPT,
    BankPayment => BANK_PAYMENT,
    CashReceipt => CASH_RECEIPT,
    CashExpense => CASH_EXPENSE,
);

/// Registers the factories of a money document from documents of other modules, after those from
/// its own module, in order of precedence: a document with several of the capabilities counts as an
/// invoice first, then as a sale, then as an invoice of a supplier, then as a purchase.
pub(crate) fn based_on_other_modules<K>(d: TypedDocDecl<'_, K>) -> TypedDocDecl<'_, K>
where
    K: TypedDocument
        + FromBasis<ByCap<InvoiceForPaymentPaid>>
        + FromBasis<ByCap<SupplyCustomerPaid>>
        + FromBasis<ByCap<SupplierInvoicePaid>>
        + FromBasis<ByCap<SupplySupplierPaid>>
        + FromBasis<ByCap<DividendsAccrual>>,
{
    d.based_on::<ByCap<InvoiceForPaymentPaid>>()
        .based_on::<ByCap<SupplyCustomerPaid>>()
        .based_on::<ByCap<SupplierInvoicePaid>>()
        .based_on::<ByCap<SupplySupplierPaid>>()
        .based_on::<ByCap<DividendsAccrual>>()
}

/// The money of a return of goods given back «на підставі» it: to the buyer (`Cap::SupplyReturn`
/// of the customer) or by the supplier. The amount is what is left to give back
/// (`allocation::refund_left`), in the currency of the contract; the VAT of the refund is that of
/// its contract, as for any other refund.
fn from_return(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    basis: &CapSource<PaidDealView>,
    op: Op,
    taken: &Taken,
    doc: &mut Document,
) -> Result<Remainder<()>> {
    let f = MoneyShared::F;
    s.set_op(doc, op);
    doc.header
        .write_opt(f.counterparty, basis.view.counterparty);
    doc.header.write_opt(f.contract, basis.view.contract);
    set_deal_holder(ctx, s, doc)?;
    let at = kernel::MomentBound::end_of_day(doc.date);
    let left = taken.rest(|took| allocation::refund_left(ctx, &basis.doc, took, at))?;
    if left.get().is_positive() {
        set_amount(ctx, s, doc, *left.get())?;
    }
    let text = format!(
        "Повернення коштів згідно з документом {}{}",
        basis.doc.number,
        dated(Some(basis.doc.date))
    );
    set_text(s, doc, text);
    Ok(left.map(|_| ()))
}

/// The receipts «на підставі» a return to a supplier (the supplier gives the money back) and a sale
/// of non-current assets (the buyer pays).
macro_rules! receipts_of_other_modules {
    ($($kind:ty => $spec:expr),* $(,)?) => {$(
        impl FromBasis<ByCap<SupplyReturnSupplierPaid>> for $kind {
            fn from_basis(
                basis: &CapSource<PaidDealView>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                from_return(ctx, &$spec, basis, Op::SupplierRefund, taken, doc)
            }
        }
        impl FromBasis<ByCap<AssetSalePaid>> for $kind {
            fn from_basis(
                basis: &CapSource<PaidDealView>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                paid_deal(ctx, &$spec, basis, Op::CustomerPayment, Deal::Asset, taken, doc)
            }
        }
    )*};
}

receipts_of_other_modules!(
    BankReceipt => BANK_RECEIPT,
    CashReceipt => CASH_RECEIPT,
);

/// The payments «на підставі» a return of a customer: the money is given back to the buyer.
macro_rules! payments_of_other_modules {
    ($($kind:ty => $spec:expr),* $(,)?) => {$(
        impl FromBasis<ByCap<SupplyReturnCustomerPaid>> for $kind {
            fn from_basis(
                basis: &CapSource<PaidDealView>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                from_return(ctx, &$spec, basis, Op::CustomerRefund, taken, doc)
            }
        }
    )*};
}

payments_of_other_modules!(
    BankPayment => BANK_PAYMENT,
    CashExpense => CASH_EXPENSE,
);

/// The factories of a receipt from documents of other modules, after [`based_on_other_modules`].
pub(crate) fn receipt_of_other_modules<K>(d: TypedDocDecl<'_, K>) -> TypedDocDecl<'_, K>
where
    K: TypedDocument + FromBasis<ByCap<SupplyReturnSupplierPaid>> + FromBasis<ByCap<AssetSalePaid>>,
{
    d.based_on::<ByCap<SupplyReturnSupplierPaid>>()
        .based_on::<ByCap<AssetSalePaid>>()
}

/// The factory of a payment from a return of a customer, after [`based_on_other_modules`].
pub(crate) fn payment_of_other_modules<K>(d: TypedDocDecl<'_, K>) -> TypedDocDecl<'_, K>
where
    K: TypedDocument + FromBasis<ByCap<SupplyReturnCustomerPaid>>,
{
    d.based_on::<ByCap<SupplyReturnCustomerPaid>>()
}

/// «Прибутковий касовий ордер» на підставі «Списання з банківського рахунку»: the cash taken from
/// the bank comes to the cash desk (Положення НБУ № 148 п. 25), the sum that no other order on the
/// withdrawal has received yet.
impl FromBasis<BankPayment> for CashReceipt {
    fn from_basis(
        basis: &DocDraft<BankPayment>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        CASH_RECEIPT.set_op(doc, Op::BankWithdrawal);
        let left = taken.rest(|took| withdrawal_left(basis.header.amount, took))?;
        if let Some(sum) = (*left.get()).filter(|a| a.is_positive()) {
            set_sum(ctx, &CASH_RECEIPT, doc, sum)?;
        }
        let text = format!(
            "Отримання готівки з банку згідно з документом {}{}",
            basis.doc.number,
            dated(Some(basis.doc.date))
        );
        set_text(&CASH_RECEIPT, doc, text);
        Ok(left.map(|_| ()))
    }
}

/// What the receipt cash orders of `took` have not yet received of the cash withdrawn; `None` if
/// the withdrawal has no amount.
fn withdrawal_left(withdrawn: Option<CurAmount>, took: &[Document]) -> Result<Option<CurAmount>> {
    let Some(withdrawn) = withdrawn else {
        return Ok(None);
    };
    let mut left = withdrawn.amount();
    for d in took.iter().filter(|d| d.doc_type == CASH_RECEIPT.code) {
        if let Some(a) = d.header.read(CashAmount::F.amount.as_value::<Amount>())? {
            left -= a;
        }
    }
    Ok(Some(CurAmount::new(
        left.max_of(Amount::ZERO),
        withdrawn.currency(),
    )))
}

/// Whether the document of the type `s` follows the operation of `src`. Money is given back only
/// for a return that left the contract overpaid; cash comes to the desk only from a withdrawal;
/// the buyer pays only for a sale of assets, not for a liquidation.
pub(super) fn check(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    s: &MoneyDocSpec,
    src: &Document,
) -> Result<BasedOnCheck> {
    let has = |cap: Cap| ctx.app().document_has(&src.doc_type, cap);
    if s.code == CASH_RECEIPT.code && src.doc_type == BANK_PAYMENT.code {
        return Ok(if BANK_PAYMENT.op_of(src)? == Some(Op::CashWithdrawal) {
            BasedOnCheck::available()
        } else {
            BasedOnCheck::not_applicable(
                "Прибутковий касовий ордер складають на підставі списання «Зняття готівки в касу»",
            )
        });
    }
    if has(Cap::SupplyReturn(Side::Customer)) || has(Cap::SupplyReturn(Side::Supplier)) {
        return check_return(ctx, s, src);
    }
    if ctx.app().document_has(&src.doc_type, Cap::AssetSale)
        && MoneyShared::of(src)?.contract.is_none()
    {
        return Ok(BasedOnCheck::not_applicable(
            "Оплату вводять на підставі продажу активу: у документі немає договору з покупцем",
        ));
    }
    Ok(BasedOnCheck::available())
}

fn check_return(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    s: &MoneyDocSpec,
    src: &Document,
) -> Result<BasedOnCheck> {
    if !src.is_posted() {
        return Ok(BasedOnCheck::available()
            .needs_post()
            .reason("Суму до повернення видно після проведення повернення товару"));
    }
    // The day of the refund is not known yet: with every entry of the books.
    let at = kernel::MomentBound::end_of_day(kernel::dates::OPEN_END);
    if allocation::refund_left(ctx, src, &[], at)?.is_positive() {
        return Ok(BasedOnCheck::available());
    }
    Ok(BasedOnCheck::unavailable(match s.pays() {
        Side::Supplier => {
            "Переплати за договором немає: кошти вже повернуто або повернення товару зменшило борг покупця"
        }
        Side::Customer => {
            "Переплати за договором немає: кошти вже повернуто або повернення товару зменшило ваш борг"
        }
    }))
}

/// «Списання з банківського рахунку» на підставі «Надходження на банківський рахунок» gives the
/// money received back: the operation mirrors that of the receipt ([`Op::returned_by`]: a loan is
/// repaid, a payment of a customer is refunded), with the parties, the contract and the account of
/// the receipt and what is left of its amount (in the currency of its bank account).
impl FromBasis<BankReceipt> for BankPayment {
    fn from_basis(
        basis: &DocDraft<BankReceipt>,
        taken: &Taken,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let f = MoneyShared::F;
        let op = match BANK_RECEIPT.op_of(&basis.doc)? {
            Some(received) => received.returned_by(),
            // A draft receipt without an operation: the first of the list, a payment of a customer.
            None => Op::CustomerRefund,
        };
        BANK_PAYMENT.set_op(doc, op);
        copy_party(&MoneyShared::of(&basis.doc)?, op, doc);
        // The money goes back from the account it came to, so in its currency.
        if let Some(account) = basis.header.bank_account {
            doc.header.write(BankAmount::F.bank_account, account);
        }
        // Takes what is left of the receipt to give back, in the currency of its bank account: the
        // amount received less what the payments on its basis gave back, of any date (no more than
        // was received is returned under the document).
        let left = taken.rest(|took| amount_left(basis.header.amount, op, took))?;
        if let Some(amount) = *left.get()
            && amount.amount().is_positive()
        {
            doc.header.write_cur(BankAmount::F.amount, amount);
        }
        // The other operations have a purpose of their own (`purpose::default_purpose`): «Погашення
        // кредиту (позики) згідно з договором …».
        if matches!(
            op,
            Op::CustomerRefund | Op::SupplierPayment | Op::OtherExpense
        ) {
            doc.header.write(
                f.purpose,
                format!(
                    "Повернення коштів, отриманих згідно з документом {} від {}",
                    basis.doc.number,
                    kernel::format_date_ua(basis.doc.date)
                ),
            );
        }
        Ok(left.map(|_| ()))
    }
}

/// Copies the deal party, the contract, the employee and the account of a receipt to the payment
/// `op` that gives the money back (the same keys in every operation), as far as it names them.
fn copy_party(received: &MoneyShared, op: Op, doc: &mut Document) {
    let f = MoneyShared::F;
    if let Some(counterparty) = received.counterparty.filter(|_| op.needs_counterparty()) {
        doc.header.write(f.counterparty, counterparty);
    }
    if let Some(contract) = received.contract.filter(|_| op.needs_counterparty()) {
        doc.header.write(f.contract, contract);
    }
    if let Some(employee) = received.employee.filter(|_| op.needs_employee()) {
        doc.header.write(f.employee, employee);
    }
    if let Some(account) = &received.corr_account {
        doc.header.write(f.corr_account, account.clone());
    }
    for (field, sub) in [
        (f.corr_sub1, &received.corr_sub1),
        (f.corr_sub2, &received.corr_sub2),
        (f.corr_sub3, &received.corr_sub3),
    ] {
        if let Some(sub) = sub {
            doc.header.write(field, sub.clone());
        }
    }
}

/// What is left of the amount `whole` of a base to pay or give back: less the money documents of the
/// operation `op` among `took` (the posted documents that refer to the base), not below zero; `None`
/// if the base has no amount. The money goes by the currency of the base, so in its units.
fn amount_left(whole: Option<CurAmount>, op: Op, took: &[Document]) -> Result<Option<CurAmount>> {
    let Some(whole) = whole else {
        return Ok(None);
    };
    let mut moved = Amount::ZERO;
    for d in took {
        let Some(s) = super::spec_of(&d.doc_type) else {
            continue;
        };
        if s.op_of(d)? != Some(op) {
            continue;
        }
        if let Some(a) = d.header.read(s.amount_field().as_value::<Amount>())? {
            moved += a;
        }
    }
    Ok(Some(CurAmount::new(
        (whole.amount() - moved).max_of(Amount::ZERO),
        whole.currency(),
    )))
}

/// A money document на підставі «Авансовий звіт»: a receipt returns the remainder of the advance,
/// and a payment reimburses the overspending (Положення НБУ № 148, розд. II). It gets the employee,
/// the operation, what is left of the amount after the posted documents that refer to the report,
/// and the purpose (the basis of a cash order).
fn from_advance_report(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    basis: &DocDraft<AdvanceReportKind>,
    taken: &Taken,
    doc: &mut Document,
) -> Result<Remainder<()>> {
    if let Some(employee) = basis.header.employee {
        doc.header.write(MoneyShared::F.employee, employee);
    }
    // The totals are amounts of the report itself, so a malformed one is an error.
    let totals_keys = AdvanceReportTotals::key_list();
    Error::check(
        basis
            .problems
            .iter()
            .filter(|p| totals_keys.contains(&p.field.as_str()))
            .cloned()
            .collect(),
    )?;

    let uah = |a: Amount| CurAmount::new(a, Currency::UAH);
    let (op, sum) = match s.direction() {
        // Currency issued under report is returned in the currency (НП(С)БО 21 п. 8 values it at the
        // rate of the day of the return); the totals of the report are in hryvnias.
        Direction::In => {
            let left = report_currency::outcome(ctx, &basis.doc)?
                .map(|o| o.left)
                .filter(|left| left.is_positive());
            (
                Op::AccountableReturn,
                left.or(basis.totals.remainder.map(uah)),
            )
        }
        // What is spent above the advance is a debt in hryvnias.
        Direction::Out => (Op::AccountableIssue, basis.totals.overspent.map(uah)),
    };
    s.set_op(doc, op);
    super::recalc::fill_fixed_item(ctx, doc, op)?;

    let left = taken.rest(|took| amount_left(sum, op, took))?;
    if let Some(sum) = (*left.get()).filter(|a| a.is_positive()) {
        set_sum(ctx, s, doc, sum)?;
    }

    let text = format!(
        "За авансовим звітом {} від {}",
        basis.doc.number,
        kernel::format_date_ua(basis.doc.date)
    );
    set_text(s, doc, text);
    Ok(left.map(|_| ()))
}

/// The four money documents на підставі «Авансовий звіт» ([`from_advance_report`]).
macro_rules! from_advance_report {
    ($($kind:ty => $spec:expr),* $(,)?) => {$(
        impl FromBasis<AdvanceReportKind> for $kind {
            fn from_basis(
                basis: &DocDraft<AdvanceReportKind>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                from_advance_report(ctx, &$spec, basis, taken, doc)
            }
        }
    )*};
}

from_advance_report!(
    BankReceipt => BANK_RECEIPT,
    BankPayment => BANK_PAYMENT,
    CashReceipt => CASH_RECEIPT,
    CashExpense => CASH_EXPENSE,
);

/// The operation of a cash order «на підставі» the count of a cash desk, and the account of the
/// other side: the surplus found goes to the income of the period (Положення про інвентаризацію
/// № 879, розд. IV п. 4; Положення НБУ № 148, розд. IV п. 46), the shortage to the expenses until
/// the guilty person is found (Інструкція № 291, 947). The shortage is written off by an expense
/// order by practice **(unverified)**: Положення № 148 names the order for the surplus alone.
fn of_cash_count(
    s: &MoneyDocSpec,
    found: &<CashCountView as FieldSet>::Draft,
) -> (Op, &'static str, Option<CurAmount>) {
    match s.direction() {
        Direction::In => (
            Op::OtherIncome,
            acc::OTHER_OPERATING_INCOME_ITEMS.code(),
            found.surplus,
        ),
        Direction::Out => (
            Op::OtherExpense,
            acc::SHORTAGES_AND_SPOILAGE.code(),
            found.shortage,
        ),
    }
}

/// A cash order «на підставі» «Інвентаризація каси»: a receipt for the surplus, an expense for the
/// shortage, less what the earlier orders on the same basis took. An act without the difference of
/// this side, or with all of it entered already, gives nothing to enter.
fn from_cash_count(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    basis: &CapSource<CashCountView>,
    taken: &Taken,
    doc: &mut Document,
) -> Result<Remainder<()>> {
    let (op, account, found) = of_cash_count(s, &basis.view);
    let Some(found) = found.filter(|a| a.amount().is_positive()) else {
        return Err(Error::business(match s.direction() {
            Direction::In => {
                "За цим актом інвентаризації каси лишку немає — оприбутковувати нічого"
            }
            Direction::Out => "За цим актом інвентаризації каси нестачі немає — списувати нічого",
        }));
    };
    let left = taken.rest(|took| {
        let mut left = found.amount();
        for order in took.iter().filter(|d| d.doc_type == s.code) {
            if let Some(a) = order.header.read(s.amount_field().as_value::<Amount>())? {
                left -= a;
            }
        }
        Ok(left.max_of(Amount::ZERO))
    })?;
    if !left.get().is_positive() {
        return Err(Error::business(match s.direction() {
            Direction::In => "Лишок за цим актом інвентаризації каси вже оприбутковано повністю",
            Direction::Out => "Нестачу за цим актом інвентаризації каси вже списано повністю",
        }));
    }

    s.set_op(doc, op);
    if let Some(desk) = basis.view.cash_desk {
        doc.header.write(CashAmount::F.cash_desk, desk);
    }
    doc.header.write(
        MoneyShared::F.corr_account,
        Account::parse(account, &ctx.chart()?)?,
    );
    let sum = CurAmount::new(*left.get(), found.currency());
    doc.header.write_cur(s.amount_field(), sum);
    let text = format!(
        "{} за актом інвентаризації каси № {} від {}",
        match s.direction() {
            Direction::In => "Лишок",
            Direction::Out => "Нестача",
        },
        basis.doc.number,
        kernel::format_date_ua(basis.doc.date)
    );
    set_text(s, doc, text);
    Ok(left.map(|_| ()))
}

/// The two cash orders «на підставі» the count of a cash desk ([`from_cash_count`]).
macro_rules! from_cash_count {
    ($($kind:ty => $spec:expr),* $(,)?) => {$(
        impl FromBasis<ByCap<CashCount>> for $kind {
            fn from_basis(
                basis: &CapSource<CashCountView>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                from_cash_count(ctx, &$spec, basis, taken, doc)
            }
        }
    )*};
}

from_cash_count!(CashReceipt => CASH_RECEIPT, CashExpense => CASH_EXPENSE);

/// Sets the holder of a document of the type.
fn set_holder(s: &MoneyDocSpec, doc: &mut Document, id: Id) {
    match s.holder {
        HolderKind::Bank => doc.header.write(BankAmount::F.bank_account, Ref::new(id)),
        HolderKind::Cash => doc.header.write(CashAmount::F.cash_desk, Ref::new(id)),
    }
}

/// Sets the holder of the currency the deal of the document is kept in: the checks reject a payment
/// from a holder of any other. Without such a holder the field stays blank for the accountant to
/// choose, because the default one would show the sum of the deal in a currency it is not in.
fn set_deal_holder(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
) -> Result<()> {
    let currency = deal_currency(ctx, doc)?;
    match main_holder(ctx, s.holder, &doc.org, doc.date, Some(currency))? {
        Some(id) => set_holder(s, doc, id),
        None => match s.holder {
            HolderKind::Bank => doc.header.unset(BankAmount::F.bank_account),
            HolderKind::Cash => doc.header.unset(CashAmount::F.cash_desk),
        },
    }
    Ok(())
}

/// The currency of the contract of the document, the hryvnia without one.
fn deal_currency(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Currency> {
    match doc.header.read(MoneyShared::F.contract)? {
        Some(contract) => module_sdk_ledger::fx::contract_currency_of(ctx, &contract.id()),
        None => Ok(Currency::UAH),
    }
}

/// The holder follows the counterparty just chosen: when all its contracts for the operation are in
/// one other currency, the main holder gives way to the main one in that currency, with the only
/// contract. Otherwise the list of its contracts, which is that of the currency of the holder,
/// would be empty. A holder that the accountant chose instead of the main one stays.
pub(super) fn follow_counterparty(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    changed: &[String],
) -> Result<()> {
    let f = MoneyShared::F;
    if !changed.iter().any(|c| f.counterparty == c.as_str())
        || doc.header.read(f.contract)?.is_some()
        || s.holder_of(doc)? != main_holder(ctx, s.holder, &doc.org, doc.date, None)?
    {
        return Ok(());
    }
    let (Some(counterparty), Some(side)) = (
        doc.header.read(f.counterparty)?,
        s.op_of(doc)?.and_then(Op::side),
    ) else {
        return Ok(());
    };
    let kinds = ctx.app().settlements().contract_kinds(side);
    let contracts = contracts_for(ctx, &doc.org, counterparty, &kinds)?;
    let Some((_, currency)) = contracts.first().copied() else {
        return Ok(());
    };
    if currency == Currency::UAH || contracts.iter().any(|(_, c)| *c != currency) {
        return Ok(());
    }
    let Some(holder) = main_holder(ctx, s.holder, &doc.org, doc.date, Some(currency))? else {
        return Ok(());
    };
    set_holder(s, doc, holder);
    if let [(only, _)] = contracts.as_slice() {
        doc.header.write(f.contract, *only);
    }
    Ok(())
}

/// The contracts of the counterparty of the kinds `kinds`, each with its currency.
fn contracts_for(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    counterparty: Ref<Counterparty>,
    kinds: &[&str],
) -> Result<Vec<(Ref<Contract>, Currency)>> {
    let c = ContractData::F;
    let filter = CatalogFilter {
        catalog_type: Contract::CODE.to_string(),
        org: Some(*org),
        is_group: Some(false),
        data_in: [
            (
                c.counterparty.name().to_string(),
                vec![Value::String(counterparty.id().to_string())],
            ),
            (
                c.kind.name().to_string(),
                kinds.iter().map(|k| Value::from(*k)).collect(),
            ),
        ]
        .into_iter()
        .collect(),
        limit: Some(PAGE_MAX),
        ..Default::default()
    };
    let (page, _) = ctx.catalog_page(&filter)?;
    page.iter()
        .map(|item| {
            let currency = module_sdk_ledger::fx::contract_currency_of(ctx, &item.id)?;
            Ok((Ref::new(item.id), currency))
        })
        .collect()
}

/// Sets the amount of a document of the type to the number from the source, in the currency of its
/// contract: a payment of a document is in the document's currency, and the holder is of the same
/// currency ([`set_deal_holder`]).
fn set_amount(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    amount: Amount,
) -> Result<()> {
    let currency = deal_currency(ctx, doc)?;
    doc.header
        .write_cur(s.amount_field(), CurAmount::new(amount, currency));
    Ok(())
}

/// Sets the amount of a document of the type to `sum`, with a holder of its currency. Without such a
/// holder the amount stays blank: the same number in another currency is another sum.
fn set_sum(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    sum: CurAmount,
) -> Result<()> {
    if let Some(id) = main_holder(ctx, s.holder, &doc.org, doc.date, Some(sum.currency()))? {
        set_holder(s, doc, id);
        doc.header.write_cur(s.amount_field(), sum);
    }
    Ok(())
}

/// The text of a document «на підставі»: the purpose of a payment instruction, the basis of a
/// cash order.
fn set_text(s: &MoneyDocSpec, doc: &mut Document, text: String) {
    let f = MoneyShared::F;
    match s.holder {
        HolderKind::Bank => doc.header.write(f.purpose, text),
        HolderKind::Cash => doc.header.write(f.basis, text),
    }
}
