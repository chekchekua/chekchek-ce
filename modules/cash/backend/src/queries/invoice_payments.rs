//! What money documents have paid on the invoices for payment: receipts on ours to customers
//! (`Cap::InvoiceForPayment`), payments on those of suppliers (`Cap::SupplierInvoiceForPayment`).
//! One convention serves the whole program: the matching of a bank
//! statement (how much of an invoice is left to pay, [`crate::statement::matcher`]) and the port
//! `module_sdk_ledger::ports::InvoicePayments` (the signal and the report «Рахунки покупцям без
//! оплати» of the trade module).
//!
//! A posted «Надходження на банківський рахунок» or «Прибутковий касовий ордер» pays an invoice if
//! its field «Рахунок на оплату» names the invoice or, when the field is blank, if it was entered
//! on the basis of the invoice. Only a receipt from the invoice's payer counts, and only into a
//! bank account or a cash desk in the currency of the invoice's contract, so the hryvnia equivalent
//! of a receipt is never compared with a total in dollars. A payment without a reference, an offset
//! and a refund of a payment pay no invoice: the program does not guess which invoice the money is
//! for.
//!
//! A posted «Списання з банківського рахунку» or «Видатковий касовий ордер» with the operation
//! «Оплата постачальнику» pays the supplier's invoice whose deal it settles
//! (`module_sdk_ledger::settlements::invoice_key_of`): its field «Рахунок постачальника», the invoice
//! it was entered on the basis of, or the invoice of the purchase it was entered on the basis of.
//!
//! What is left to pay of an invoice ([`left_of`]) is its total less the payments and less the
//! returns and the price decreases of its goods that were not supplied again on it
//! (`module_sdk_ledger::settlements::allocation::taken_off_invoices`).

use std::collections::HashMap;

use crate::documents::money_common::shared::{MoneyShared, draft_sum};
use module_sdk_ledger::cash::Holder;
use module_sdk_ledger::cash::HolderRef;
use module_sdk_ledger::cash::PaidDealView;
use module_sdk_ledger::kernel;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocFields, FieldSet, TypedRow};

use module_sdk_ledger::settlements::allocation::{documents_of, taken_off_invoices};
use module_sdk_ledger::settlements::{DealKey, Side, invoice_key_of};

use crate::documents::money_common::{INVOICE_FIELD, MoneyDocSpec};
use crate::documents::{BANK_PAYMENT, BANK_RECEIPT, CASH_EXPENSE, CASH_RECEIPT};
use crate::model::ops::Op;

/// The paper of a supplier behind a document: the number and the date the supplier gave it. The keys
/// are the same in every document of a supplier; a type without them reads blank.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct SupplierPaperFields {
    #[field(no_meta)]
    supplier_number: Option<String>,
    #[field(no_meta)]
    supplier_date: Option<kernel::Date>,
}

/// The total of a supplier's invoice: the key is the same in every document that is one.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct SupplierInvoiceTotals {
    #[field(no_meta)]
    total: Option<Amount>,
}

/// The number and the date of the supplier's own paper ([`SupplierPaperFields`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SupplierPaper {
    pub number: Option<String>,
    pub date: Option<kernel::Date>,
}

impl SupplierPaper {
    pub(crate) fn of(doc: &Document) -> Result<SupplierPaper> {
        let fields = SupplierPaperFields::read_draft(&doc.header).strict()?;
        Ok(SupplierPaper {
            number: fields
                .supplier_number
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty()),
            date: fields.supplier_date,
        })
    }
}

/// The capability of the invoices for payment of `side`.
fn invoice_cap(side: Side) -> Cap {
    match side {
        Side::Customer => Cap::InvoiceForPayment,
        Side::Supplier => Cap::SupplierInvoiceForPayment,
    }
}

/// The money documents that pay the invoices of `side`: the bank document and the cash order.
fn payers(side: Side) -> [&'static MoneyDocSpec; 2] {
    match side {
        Side::Customer => [&BANK_RECEIPT, &CASH_RECEIPT],
        Side::Supplier => [&BANK_PAYMENT, &CASH_EXPENSE],
    }
}

/// An invoice whose payments are counted: its side, its party (the buyer or the supplier) and the
/// currency of its contract.
pub(crate) struct PaidInvoice {
    pub id: Id,
    pub side: Side,
    pub party: Option<Id>,
    pub currency: String,
}

/// What the money documents of `org` dated through `to` (`None` means every date) paid on each of
/// `invoices`, in the invoice currency; an invoice with no payment is absent.
pub(crate) fn paid_of<'a>(
    ctx: &ReadCtx<'_>,
    org: &Id,
    invoices: impl IntoIterator<Item = &'a PaidInvoice>,
    to: Option<Date>,
) -> Result<HashMap<Id, Amount>> {
    let mut paid: HashMap<Id, Amount> = HashMap::new();
    let by_id: HashMap<Id, &PaidInvoice> = invoices.into_iter().map(|i| (i.id, i)).collect();
    if by_id.is_empty() {
        return Ok(paid);
    }
    let types: Vec<String> = [Side::Customer, Side::Supplier]
        .into_iter()
        .filter(|side| by_id.values().any(|i| i.side == *side))
        .flat_map(payers)
        .map(|s| s.code.to_string())
        .collect();
    let payments = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(types),
        to,
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    add_paid(ctx, org, &by_id, payments, &mut paid)?;
    Ok(paid)
}

/// What the posted returns of goods and price decreases of `org` took off each invoice of `side`, in
/// its currency; an invoice without them is absent.
pub(crate) fn returned_of(ctx: &ReadCtx<'_>, org: &Id, side: Side) -> Result<HashMap<Id, Amount>> {
    let types = ctx.app().documents_with_any(&[
        Cap::SupplyReturn(side).into(),
        Cap::SupplyPriceChange(side).into(),
    ]);
    if types.is_empty() {
        return Ok(HashMap::new());
    }
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(types),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    taken_off_invoices(ctx, side, &docs, None)
}

/// The invoice that the money document `d` of the type `s` pays, by the accepted convention.
fn invoice_paid_by(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    d: &Document,
) -> Result<Option<Id>> {
    match s.pays() {
        // The invoice of the header, otherwise the document it was entered on the basis of.
        Side::Customer => Ok(d.header.get_id(INVOICE_FIELD)?.or(d.based_on)),
        Side::Supplier => {
            if s.op_of(d)? != Some(Op::SupplierPayment) {
                return Ok(None);
            }
            let Some(supplier) = d.header.read(MoneyShared::F.counterparty)? else {
                return Ok(None);
            };
            Ok(match invoice_key_of(ctx, d, Side::Supplier, supplier)? {
                DealKey::Invoice(id) => Some(id),
                DealKey::Unassigned | DealKey::Contract => None,
            })
        }
    }
}

/// Adds to `paid` what each of `payments` paid on the invoices `by_id` ([`invoice_paid_by`]): the
/// counterparty must be the party of the invoice, and the holder must be in the invoice currency.
fn add_paid(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    by_id: &HashMap<Id, &PaidInvoice>,
    payments: Vec<Document>,
    paid: &mut HashMap<Id, Amount>,
) -> Result<()> {
    let mut holder_currency: HashMap<Id, String> = HashMap::new();
    for d in payments {
        let Some(spec) = [Side::Customer, Side::Supplier]
            .into_iter()
            .flat_map(payers)
            .find(|s| s.code == d.doc_type)
        else {
            continue;
        };
        let invoice = invoice_paid_by(ctx, spec, &d)?;
        let Some(inv) = invoice.as_ref().and_then(|id| by_id.get(id)) else {
            continue;
        };
        let payer = d.header.read(MoneyShared::F.counterparty)?.map(|r| r.id());
        if inv.side != spec.pays() || inv.party.is_some() && inv.party != payer {
            continue;
        }
        let kind = spec.holder;
        let Some(holder) = d.header.get_id(kind.field())? else {
            continue;
        };
        let currency = match holder_currency.get(&holder) {
            Some(c) => c.clone(),
            None => {
                let c = Holder::load(ctx, kind, org, HolderRef::new(holder))?.currency;
                holder_currency.insert(holder, c.clone());
                c
            }
        };
        if currency != inv.currency {
            continue;
        }
        let amount = match d.header.get("amount") {
            Some(Value::String(s)) => stored_amount(s, "сума оплати рахунку")?,
            _ => continue,
        };
        // The commission an intermediary withheld is paid by the buyer too.
        let withheld = draft_sum(&d, MoneyShared::F.withheld_amount)?;
        *paid.entry(inv.id).or_insert(Amount::ZERO) += amount + withheld;
    }
    Ok(())
}

/// The invoices for payment of `org` on `side` (without the deletion mark), each with its party and
/// the currency of its contract (UAH if there is no contract).
pub(crate) fn invoices(
    ctx: &ReadCtx<'_>,
    org: &Id,
    side: Side,
) -> Result<Vec<(Document, PaidInvoice)>> {
    let types = ctx.app().documents_with(invoice_cap(side));
    if types.is_empty() {
        return Ok(Vec::new());
    }
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(types),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    let mut contract_currency: HashMap<Id, String> = HashMap::new();
    let mut out = Vec::with_capacity(docs.len());
    for d in docs {
        let paid = paid_invoice(ctx, &d, side, &mut contract_currency)?;
        out.push((d, paid));
    }
    Ok(out)
}

/// The invoice `d` of `side` whose payments are counted: its party and the currency of its contract (UAH
/// without one). `contract_currency` caches the currencies of the contracts read so far.
fn paid_invoice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    d: &Document,
    side: Side,
    contract_currency: &mut HashMap<Id, String>,
) -> Result<PaidInvoice> {
    // The deal party and the contract of an invoice of any module: the keys of the capability
    // (`module_sdk_ledger::cash::PaidDealView`).
    let deal = PaidDealView::F;
    let currency = match d.header.read(deal.contract)?.map(|r| r.id()) {
        None => module_sdk_ledger::info::UAH.to_string(),
        Some(c) => match contract_currency.get(&c) {
            Some(code) => code.clone(),
            None => {
                let code = module_sdk_ledger::fx::contract_currency(ctx, &c)?;
                contract_currency.insert(c, code.clone());
                code
            }
        },
    };
    Ok(PaidInvoice {
        id: d.id,
        side,
        party: d.header.read(deal.counterparty)?.map(|r| r.id()),
        currency,
    })
}

/// The provider of the port `module_sdk_ledger::ports::InvoicePayments`.
pub struct InvoicePaymentsPort;

impl module_sdk_ledger::ports::InvoicePayments for InvoicePaymentsPort {
    fn paid(&self, ctx: &ReadCtx<'_>, org: &Id, to: Date) -> Result<HashMap<Id, Amount>> {
        let mut all = invoices(ctx, org, Side::Customer)?;
        all.extend(invoices(ctx, org, Side::Supplier)?);
        paid_of(ctx, org, all.iter().map(|(_, i)| i), Some(to))
    }

    /// Sums what the money documents that name the invoice paid, by the same convention
    /// ([`documents_of`]).
    fn paid_for(&self, ctx: &ReadCtx<'_>, invoice: &Document) -> Result<Amount> {
        let docs = documents_of(ctx, invoice, side_of(ctx, invoice), &invoice.id)?;
        paid_in(ctx, invoice, &docs)
    }
}

/// What is left to pay of `invoice` without the document `besides`, in its currency: `total` less
/// the payments and less the returns and the price decreases of its goods; never below zero.
pub(crate) fn left_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
    total: Amount,
    besides: &Id,
) -> Result<Amount> {
    let side = side_of(ctx, invoice);
    let docs = documents_of(ctx, invoice, side, besides)?;
    let paid = paid_in(ctx, invoice, &docs)?;
    let left = match taken_off_invoices(ctx, side, &docs, None)?.get(&invoice.id) {
        Some(returned) => total - paid - *returned,
        None => total - paid,
    };
    Ok(left.max_of(Amount::ZERO))
}

/// A payment to a supplier of more than was left to pay on the invoice it settles.
pub(crate) struct AboveInvoice {
    /// The number and the date of the supplier's paper; without them, those of the document.
    pub number: String,
    pub date: Date,
    /// The currency of the invoice, in which the amounts are.
    pub currency: String,
    /// What was left to pay without this payment.
    pub left: Amount,
    /// By how much the payment is more.
    pub above: Amount,
}

/// What the payment `doc` to a supplier is above the rest of its invoice; `None` if it is within the
/// invoice, settles none or the invoice has no total yet.
pub(crate) fn above_supplier_invoice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &Document,
) -> Result<Option<AboveInvoice>> {
    if s.pays() != Side::Supplier {
        return Ok(None);
    }
    let Some(id) = invoice_paid_by(ctx, s, doc)? else {
        return Ok(None);
    };
    let Some(invoice) = ctx.document_opt(&id)? else {
        return Ok(None);
    };
    let total = invoice
        .totals
        .read_or_default(SupplierInvoiceTotals::F.total)?;
    if !total.is_positive() {
        return Ok(None);
    }
    let left = left_of(ctx, &invoice, total, &doc.id)?;
    // A payment in another currency than the invoice's pays none of it: zero here.
    let above = paid_in(ctx, &invoice, std::slice::from_ref(doc))? - left;
    if !above.is_positive() {
        return Ok(None);
    }
    let paper = SupplierPaper::of(&invoice)?;
    let currency = paid_invoice(ctx, &invoice, Side::Supplier, &mut HashMap::new())?.currency;
    // A blank date of the paper is the date of the document (the hint of its field).
    let date = match paper.date {
        Some(date) => date,
        None => invoice.date,
    };
    Ok(Some(AboveInvoice {
        number: paper.number.unwrap_or_else(|| invoice.number.clone()),
        date,
        currency,
        left,
        above,
    }))
}

/// The side of an invoice for payment: a supplier's to us, otherwise ours to a customer.
fn side_of(ctx: &dyn module_sdk_ledger::BoundedReads, invoice: &Document) -> Side {
    let supplier = ctx
        .app()
        .document_has(&invoice.doc_type, Cap::SupplierInvoiceForPayment);
    if supplier {
        Side::Supplier
    } else {
        Side::Customer
    }
}

/// What the money documents among `docs` (the posted documents that refer to the invoice) paid on it, by
/// the accepted convention. The port and a payment «на підставі» the invoice ([`left_of`]) share this
/// one calculation.
fn paid_in(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
    docs: &[Document],
) -> Result<Amount> {
    let side = side_of(ctx, invoice);
    let inv = paid_invoice(ctx, invoice, side, &mut HashMap::new())?;
    let by_id: HashMap<Id, &PaidInvoice> = HashMap::from([(inv.id, &inv)]);
    let payments: Vec<Document> = docs
        .iter()
        .filter(|d| {
            d.org == invoice.org && payers(side).iter().any(|s| s.code == d.doc_type.as_str())
        })
        .cloned()
        .collect();
    let mut paid = HashMap::new();
    add_paid(ctx, &invoice.org, &by_id, payments, &mut paid)?;
    // The map holds only the invoice that `by_id` names, once that invoice has a payment.
    Ok(paid.into_values().sum())
}
