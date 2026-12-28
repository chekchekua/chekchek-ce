//! The invoices of the suppliers with an amount left to pay on a date: the read model of the report
//! «Рахунки постачальників до оплати» (`trade.supplier_invoices_to_pay`) and of the signal of the
//! same name.
//!
//! «Рахунок постачальника» is not a primary document and makes no entries (Закон № 996-XIV ст. 1,
//! ст. 9 ч. 1), so what is left to pay of it is a figure for managing the area:
//!
//! * **paid**: what the posted payments that name the invoice, or are entered on its basis, have
//!   paid on it, in its currency (the port `module_sdk_ledger::ports::InvoicePayments`);
//! * **received**: the posted «Надходження» entered on the basis of the invoice. Unlike a sale of
//!   an invoice to a customer, a receipt does not take the invoice off the list: what is received
//!   is still to be paid;
//! * **returned**: the returns to the supplier and the price decreases of the goods of the invoice
//!   that were not supplied again on it
//!   (`module_sdk_ledger::settlements::allocation::taken_off_invoices`);
//! * **the rest**: the total less what is paid and returned, when it is above zero;
//! * **the term**: «Оплатити до», otherwise the date of the invoice plus «Строк оплати, днів» of
//!   its contract, otherwise the date of the invoice.
//!
//! A payment by the contract without a reference pays no invoice; the balance of the contract beside
//! the rest shows that nothing may be owed. An invoice that will not be paid is removed with the
//! deletion mark.

use std::collections::{HashMap, HashSet};

use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::ports::InvoicePayments;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::settlements::allocation::taken_off_invoices;
use module_sdk_ledger::typed::TypedRow;

use super::contract_balances::{ContractCurrencies, contract_balances};
use super::unpaid_invoices::total_of;
use crate::documents::codes::{
    PURCHASE_ADJUSTMENT, PURCHASE_RECEIPT, SUPPLIER_INVOICE, SUPPLIER_RETURN,
};
use crate::documents::common::contract_due_date;
use crate::documents::supplier_invoice::SupplierInvoiceHeader;

/// A supplier's invoice with an amount left to pay.
#[derive(Debug, Clone, PartialEq)]
pub struct InvoiceToPay {
    pub id: Id,
    /// The number and the date the supplier gave the invoice.
    pub number: String,
    pub date: Date,
    pub counterparty: Option<Id>,
    pub contract: Option<Id>,
    /// The currency of the contract; all the amounts are in it.
    pub currency: Currency,
    pub total: Amount,
    pub paid: Amount,
    pub received: Amount,
    /// The returns and the price decreases of what was received, without what was supplied again.
    pub returned: Amount,
    /// `total` less `paid` and `returned`.
    pub rest: Amount,
    pub due: Date,
    /// The balance of the contract: positive for our debt, negative for our advance.
    pub contract_balance: Amount,
}

/// The invoices of the suppliers of `org` with an amount left to pay at the end of `on`, the
/// earliest term first; with `due_only`, only those whose term is `on` or has passed.
pub fn invoices_to_pay(
    ctx: &ReadCtx<'_>,
    org: &Id,
    on: Date,
    due_only: bool,
) -> Result<Vec<InvoiceToPay>> {
    let invoices = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![SUPPLIER_INVOICE.into()]),
        to: Some(on),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    if invoices.is_empty() {
        return Ok(Vec::new());
    }
    let paid = match ctx.port::<dyn InvoicePayments>() {
        Some(port) => port.paid(ctx, org, on)?,
        None => HashMap::new(),
    };
    let received = received(ctx, org, on, &invoices)?;
    let returned = taken_off_invoices(ctx, Side::Supplier, &decreases(ctx, org, on)?, Some(on))?;

    let f = SupplierInvoiceHeader::F;
    let mut currencies = ContractCurrencies::default();
    let mut out = Vec::new();
    for d in &invoices {
        let total = total_of(d)?;
        let paid = amount_of(&paid, &d.id);
        let returned = amount_of(&returned, &d.id);
        let rest = total - paid - returned;
        if !rest.is_positive() {
            continue;
        }

        let contract = d.header.read(f.contract)?.map(|c| c.id());
        let due = match d.header.read(f.due_date)? {
            Some(date) => date,
            None => match contract_due_date(ctx, d)? {
                Some((date, _)) => date,
                None => d.date,
            },
        };
        if due_only && due > on {
            continue;
        }
        let number = match d.header.read(f.supplier_number)? {
            Some(number) => number,
            None => d.number.clone(),
        };
        let date = match d.header.read(f.supplier_date)? {
            Some(date) => date,
            None => d.date,
        };
        out.push(InvoiceToPay {
            id: d.id,
            number,
            date,
            counterparty: d.header.read(f.counterparty)?.map(|c| c.id()),
            contract,
            currency: currencies.of(ctx, contract)?,
            total,
            paid,
            received: amount_of(&received, &d.id),
            returned,
            rest,
            due,
            contract_balance: Amount::ZERO,
        });
    }
    if out.is_empty() {
        return Ok(out);
    }

    let balances = contract_balances(ctx, org, on, Side::Supplier, &currencies)?;
    for i in &mut out {
        i.contract_balance = amount_of(&balances, &i.contract);
    }
    out.sort_by(|a, b| (a.due, a.date, &a.number).cmp(&(b.due, b.date, &b.number)));
    Ok(out)
}

/// What the posted receipts on the basis of the invoices brought, by invoice.
fn received(
    ctx: &ReadCtx<'_>,
    org: &Id,
    on: Date,
    invoices: &[Document],
) -> Result<HashMap<Id, Amount>> {
    let ids: HashSet<Id> = invoices.iter().map(|d| d.id).collect();
    let mut received = HashMap::new();
    for receipt in ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![PURCHASE_RECEIPT.into()]),
        to: Some(on),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })? {
        if let Some(base) = receipt.based_on.filter(|b| ids.contains(b)) {
            *received.entry(base).or_insert(Amount::ZERO) += total_of(&receipt)?;
        }
    }
    Ok(received)
}

/// The posted returns to the suppliers and adjustments of the price of the purchases.
fn decreases(ctx: &ReadCtx<'_>, org: &Id, on: Date) -> Result<Vec<Document>> {
    ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![SUPPLIER_RETURN.into(), PURCHASE_ADJUSTMENT.into()]),
        to: Some(on),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })
}

/// The amount under `key`; a key without movements has none.
fn amount_of<K: std::hash::Hash + Eq>(amounts: &HashMap<K, Amount>, key: &K) -> Amount {
    match amounts.get(key) {
        Some(amount) => *amount,
        None => Amount::ZERO,
    }
}
