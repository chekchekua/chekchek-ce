//! Which document settled which debt within a contract. The group «За розрахунками» of the tree of
//! related documents shows the payments and offsets that have no reference to a document but closed
//! its debt, by the order of settlement within the contract (a payment of 12 000,00 from a bank
//! statement under the sale РН-000040 of 12 000,00).
//!
//! **The order of settlement** is the same as for debts by the term of non-payment
//! ([`super::aging`]): payments settle the oldest debts first (FIFO, П(С)БО 10 п. 8 — the
//! classification of the receivables by the terms of non-payment assumes it). The movements of the
//! register `settlements` of one key (counterparty, contract, side) are taken in the order of their
//! moments, with each document's movements of the key summed. An increase of the debt (a sale, a
//! purchase) first takes the open advances, oldest first, and the rest stays open; a decrease (a
//! payment, an offset, a return) closes the open debts, oldest first, and the rest is an advance. A
//! pair «debt — the document that closed it» with the amount closed is a [`Settlement`]. The open
//! parts left are the debt by its documents, the same parts that [`super::aging::cover_latest`]
//! gives the balance (the test `allocation_leaves_what_aging_covers`).
//!
//! The settlement is computed, not a link stored in a field: it changes when a payment is reposted
//! under another contract or a document is posted back-dated, so the tree marks it. It reads the
//! movements of the document's contracts; no aggregate of the allocation is stored.

use std::collections::{HashMap, VecDeque};

use kernel::{Amount, Date, Id};

use super::invoice::DealKey;
use super::{SettlementRecord, Side};
use crate::accounting::caps::Cap;
use crate::accounting::vat::supply::SupplyTotalsView;
use crate::ctx::ReadCtx;
use crate::document::Document;
use crate::error::Result;
use crate::platform::ledger::registers::{DimFilter, MovementQuery, RegKey, RegRow};
use crate::typed::{AnyDocRef, Ref, Taken};

/// A debt and the document that closed it, with the amount closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settlement {
    /// The document whose movement increased the debt (a sale, a purchase).
    pub debt: Id,
    /// The document whose movement closed it (a payment, an offset, a return, an advance).
    pub by: Id,
    pub amount: Amount,
}

/// Allocates the signed movements of one key, in the order of their moments. Each is
/// `(document, change of the debt)`: positive for an increase, negative for a decrease.
pub fn allocate(movements: &[(Id, Amount)]) -> Vec<Settlement> {
    let mut debts: VecDeque<(Id, Amount)> = VecDeque::new();
    let mut advances: VecDeque<(Id, Amount)> = VecDeque::new();
    let mut out: Vec<Settlement> = Vec::new();
    // Remembers where each pair is in `out`, which keeps one pass over the movements, O(M).
    let mut at: HashMap<(Id, Id), usize> = HashMap::new();
    let mut push =
        |debt: Id, by: Id, amount: Amount, out: &mut Vec<Settlement>| match at.get(&(debt, by)) {
            Some(&i) => out[i].amount += amount,
            None => {
                at.insert((debt, by), out.len());
                out.push(Settlement { debt, by, amount });
            }
        };
    for (doc, change) in movements {
        if change.is_positive() {
            let mut left = *change;
            while left.is_positive() {
                let Some((adv, open)) = advances.front_mut() else {
                    break;
                };
                let take = (*open).min_of(left);
                push(*doc, *adv, take, &mut out);
                *open -= take;
                left -= take;
                if !open.is_positive() {
                    advances.pop_front();
                }
            }
            if left.is_positive() {
                debts.push_back((*doc, left));
            }
        } else if change.is_negative() {
            let mut left = -*change;
            while left.is_positive() {
                let Some((debt, open)) = debts.front_mut() else {
                    break;
                };
                let take = (*open).min_of(left);
                push(*debt, *doc, take, &mut out);
                *open -= take;
                left -= take;
                if !open.is_positive() {
                    debts.pop_front();
                }
            }
            if left.is_positive() {
                advances.push_back((*doc, left));
            }
        }
    }
    out
}

/// A key of the register `settlements` (counterparty, contract, side): its dimensions.
pub type Key = Vec<(String, Option<String>)>;

/// The keys of the register `settlements` the movements of `doc` move (a draft has none).
pub fn keys_of(ctx: &dyn crate::posting::BoundedReads, doc: &Document) -> Result<Vec<Key>> {
    let mut keys: Vec<Key> = Vec::new();
    for m in ctx.recorder_movements(&doc.id)? {
        if m.register == super::REGISTER && !keys.contains(&m.row.dims) {
            keys.push(m.row.dims.clone());
        }
    }
    Ok(keys)
}

/// Returns the allocation of one key of `org`: every pair «debt — the document that closed it» of
/// the key, from the movements of its whole history (read once per key: the caller keeps it for the
/// other documents of the key).
pub fn of_key(ctx: &ReadCtx<'_>, org: &Id, dims: &Key) -> Result<Vec<Settlement>> {
    let mut filter = DimFilter::new();
    for (name, value) in dims {
        filter = match value {
            Some(v) => filter.eq(name, v),
            None => filter.is_null(name),
        };
    }
    let movements = ctx.movements(&MovementQuery {
        register: super::REGISTER.to_string(),
        org: *org,
        filter,
        after: None,
        through: None,
        source: None,
        recorder: None,
        exclude_recorder: None,
        exclude_sources: Vec::new(),
    })?;
    // Sums each document's change of the key's debt, in the order of the documents' first
    // moments.
    let mut changes: Vec<(Id, kernel::Moment, Amount)> = Vec::new();
    let mut at: HashMap<Id, usize> = HashMap::new();
    for m in movements {
        // In the contract currency: a revaluation changes the hryvnias only and is no debt
        // (П(С)БО 21 п. 7).
        let cur = m.row.amount(super::SettlementRecord::F.cur_amount.name())?;
        let change = if m.sign < 0 { -cur } else { cur };
        match at.get(&m.recorder_id) {
            Some(&i) => changes[i].2 += change,
            None => {
                at.insert(m.recorder_id, changes.len());
                changes.push((m.recorder_id, m.moment, change));
            }
        }
    }
    changes.sort_by_key(|a| (a.1, a.0));
    let list: Vec<(Id, Amount)> = changes.into_iter().map(|(d, _, a)| (d, a)).collect();
    Ok(allocate(&list))
}

/// Returns the signed change that one document's movements make to the debt of the key `dims`
/// (positive for an increase), in the currency of the contract.
fn change_of(ctx: &dyn crate::posting::BoundedReads, doc: &Id, dims: &Key) -> Result<Amount> {
    let mut out = Amount::ZERO;
    for m in ctx.recorder_movements(doc)? {
        if m.register == super::REGISTER && m.row.dims == *dims {
            let cur = m.row.amount(super::SettlementRecord::F.cur_amount.name())?;
            out += if m.sign < 0 { -cur } else { cur };
        }
    }
    Ok(out)
}

/// Returns the debt of the key `dims` of `org` through `at` (positive if owed), in the currency of
/// the contract: the balance of that one key. It is a bounded read, because the counterparty is the
/// first dimension of the register.
fn debt_of_key(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    dims: &Key,
    at: kernel::MomentBound,
) -> Result<Amount> {
    let row = ctx.key_balance_total(super::REGISTER, org, at, &reg_key(dims)?)?;
    row.amount(super::SettlementRecord::F.cur_amount.name())
}

/// The [`RegKey`] of a key of the register `settlements` (its dimensions in the order of the
/// register: the counterparty first).
fn reg_key(dims: &Key) -> Result<RegKey> {
    let mut it = dims.iter();
    let Some((_, Some(lead))) = it.next() else {
        return Err(crate::error::Error::internal(
            "a key of the register settlements without the counterparty",
        ));
    };
    let mut key = RegKey::of(lead);
    for (name, value) in it {
        key = match value {
            Some(v) => key.eq(name, v),
            None => key.is_null(name),
        };
    }
    Ok(key)
}

/// Returns the debt of the document `base` (a sale, a purchase) left to settle, that is, what a
/// payment «на підставі» it has left to pay (the convention for a document of the debt). It is the
/// change of the debt made by `base` together with the changes of the documents that refer to it
/// (`took`: the payments, the returns and the adjustments entered on its basis or naming it, of any
/// date), in the currency of the contract. It is not below zero and not above the debt of its
/// contract through `at`: an advance, a payment without a reference or an offset has closed it
/// already, and the debt of one document is never more than the debt of the contract.
pub fn debt_left(
    ctx: &dyn crate::posting::BoundedReads,
    base: &Document,
    took: &[Document],
    at: kernel::MomentBound,
) -> Result<Amount> {
    let mut out = Amount::ZERO;
    for dims in keys_of(ctx, base)? {
        let mut by_refs = change_of(ctx, &base.id, &dims)?;
        for d in took {
            by_refs += change_of(ctx, &d.id, &dims)?;
        }
        let contract = debt_of_key(ctx, &base.org, &dims, at)?;
        out += by_refs
            .max_of(Amount::ZERO)
            .min_of(contract.max_of(Amount::ZERO));
    }
    Ok(out)
}

/// Returns the money of the return `base` (of goods to the supplier or from a buyer) left to give
/// back: the decrease of the debt made by `base` less what the documents of `took` gave back of it,
/// in the currency of the contract. It is not above what the contract is overpaid by through `at`:
/// a return of goods that were not paid for only lowers the debt, and there is no money to give
/// back.
pub fn refund_left(
    ctx: &dyn crate::posting::BoundedReads,
    base: &Document,
    took: &[Document],
    at: kernel::MomentBound,
) -> Result<Amount> {
    let mut out = Amount::ZERO;
    for dims in keys_of(ctx, base)? {
        let mut returned = -change_of(ctx, &base.id, &dims)?;
        for d in took {
            returned -= change_of(ctx, &d.id, &dims)?;
        }
        let overpaid = -debt_of_key(ctx, &base.org, &dims, at)?;
        out += returned
            .max_of(Amount::ZERO)
            .min_of(overpaid.max_of(Amount::ZERO));
    }
    Ok(out)
}

/// Returns the posted documents that refer to `base`, without the document `besides`: those that name
/// it in a field or are entered «на підставі» it, and, when `base` is an invoice for payment of
/// `side`, those of the supplies entered on it, because a payment to a supplier and a return of
/// goods name the invoice by its supply.
pub fn documents_of(
    ctx: &dyn crate::posting::BoundedReads,
    base: &Document,
    side: Side,
    besides: &Id,
) -> Result<Vec<Document>> {
    let mut docs = Taken::of(ctx, AnyDocRef(base.id), besides)?
        .docs()?
        .to_vec();
    let invoice = match side {
        Side::Customer => Cap::InvoiceForPayment,
        Side::Supplier => Cap::SupplierInvoiceForPayment,
    };
    if !ctx.app().document_has(&base.doc_type, invoice) {
        return Ok(docs);
    }

    let supplies: Vec<Id> = docs
        .iter()
        .filter(|d| ctx.app().document_has(&d.doc_type, Cap::Supply(side)))
        .map(|d| d.id)
        .collect();
    for supply in supplies {
        for d in Taken::of(ctx, AnyDocRef(supply), besides)?.docs()? {
            if docs.iter().all(|x| x.id != d.id) {
                docs.push(d.clone());
            }
        }
    }
    Ok(docs)
}

/// Returns what the posted `docs` took off the debts of the invoices for payment of `side`, by
/// invoice, in the currency of the contract: the returns of the goods of an invoice and the
/// decreases of their price ([`Cap::SupplyReturn`], [`Cap::SupplyPriceChange`]). The buyer owes the
/// price of what is accepted and kept (ЦКУ ст. 678 ч. 1, 692), so that much of the invoice is no
/// longer to be paid. The invoice is the one whose deal the document settles
/// ([`super::invoice::invoice_key_of`]); an increase of the price offsets the decreases and never
/// raises the invoice. Other documents take nothing.
///
/// What the seller supplied again on the invoice in place of the goods returned is still to be paid
/// ([`not_replaced`]); `through` is the last day of the supplies counted.
pub fn taken_off_invoices<'d>(
    ctx: &dyn crate::posting::BoundedReads,
    side: Side,
    docs: impl IntoIterator<Item = &'d Document>,
    through: Option<Date>,
) -> Result<HashMap<Id, Amount>> {
    let caps = [
        Cap::SupplyReturn(side).into(),
        Cap::SupplyPriceChange(side).into(),
    ];
    let types = ctx.app().documents_with_any(&caps);

    let mut taken: HashMap<Id, Amount> = HashMap::new();
    for doc in docs.into_iter().filter(|d| types.contains(&d.doc_type)) {
        for dims in keys_of(ctx, doc)? {
            let key = RegRow {
                dims,
                values: Vec::new(),
            };
            let Some(party) = key.dim_id(SettlementRecord::F.counterparty.name())? else {
                continue;
            };
            let deal = super::invoice::invoice_key_of(ctx, doc, side, Ref::new(party))?;
            let DealKey::Invoice(invoice) = deal else {
                continue;
            };
            let change = change_of(ctx, &doc.id, &key.dims)?;
            *taken.entry(invoice).or_insert(Amount::ZERO) -= change;
        }
    }
    for (invoice, taken) in &mut taken {
        if let Some(invoice) = ctx.document_opt(invoice)? {
            let supplied = supplied_on(ctx, &invoice, side, through)?;
            let total = SupplyTotalsView::of(&invoice)?.total;
            *taken = not_replaced(total, supplied, *taken);
        }
    }
    taken.retain(|_, taken| taken.is_positive());
    Ok(taken)
}

/// The total of the posted supplies of `side` entered on `invoice`, dated by `through`.
fn supplied_on(
    ctx: &dyn crate::posting::BoundedReads,
    invoice: &Document,
    side: Side,
    through: Option<Date>,
) -> Result<Amount> {
    let mut supplied = Amount::ZERO;
    for doc in Taken::of(ctx, AnyDocRef(invoice.id), &invoice.id)?.docs()? {
        if ctx.app().document_has(&doc.doc_type, Cap::Supply(side))
            && through.is_none_or(|day| doc.date <= day)
        {
            supplied += SupplyTotalsView::of(doc)?.total;
        }
    }
    Ok(supplied)
}

/// The part of `returned` that lowers an invoice of `total` when `supplied` was supplied on it: the
/// goods supplied again in place of the returned ones do not.
fn not_replaced(total: Amount, supplied: Amount, returned: Amount) -> Amount {
    let kept = supplied - returned;
    returned.min_of((total - kept).max_of(Amount::ZERO))
}

/// Returns the settlements `doc` takes part in, as the debt or as the document that closed one, by
/// the movements of the register `settlements` of its keys.
pub fn of_document(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Vec<Settlement>> {
    let mut out = Vec::new();
    for dims in keys_of(ctx, doc)? {
        out.extend(
            of_key(ctx, &doc.org, &dims)?
                .into_iter()
                .filter(|s| s.debt == doc.id || s.by == doc.id),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &str) -> Amount {
        v.parse().unwrap()
    }

    #[test]
    fn goods_supplied_again_do_not_lower_the_invoice() {
        let taken = |supplied: &str, returned: &str| {
            not_replaced(a("10000"), a(supplied), a(returned)).to_string()
        };
        // Returned and not replaced: 10 000 − (10 000 − 2 400) = 2 400.
        assert_eq!(taken("10000", "2400"), a("2400").to_string());
        // Replaced in full, in part, and only a part of the invoice supplied so far.
        assert_eq!(taken("12000", "2000"), a("0").to_string());
        assert_eq!(taken("11500", "2000"), a("500").to_string());
        assert_eq!(taken("5000", "2000"), a("2000").to_string());
        // The supply does not name the invoice.
        assert_eq!(taken("0", "2000"), a("2000").to_string());
    }

    #[test]
    fn a_payment_closes_the_oldest_debt_first() {
        let (s1, s2, p) = (Id::new(), Id::new(), Id::new());
        // Sales 1 000,00 and 500,00, then a payment of 1 200,00: 1 000,00 of the first, 200,00 of
        // the second.
        let out = allocate(&[(s1, a("1000")), (s2, a("500")), (p, a("-1200"))]);
        assert_eq!(
            out,
            vec![
                Settlement {
                    debt: s1,
                    by: p,
                    amount: a("1000")
                },
                Settlement {
                    debt: s2,
                    by: p,
                    amount: a("200")
                },
            ]
        );
    }

    #[test]
    fn a_sale_takes_the_advance_paid_before_it() {
        let (p, s) = (Id::new(), Id::new());
        // The advance 12 000,00, then the sale 12 000,00: the sale is settled by the advance.
        let out = allocate(&[(p, a("-12000")), (s, a("12000"))]);
        assert_eq!(
            out,
            vec![Settlement {
                debt: s,
                by: p,
                amount: a("12000")
            }]
        );
    }

    /// The open parts left by the allocation are the same parts of the balance that aging gives
    /// (the same order of settlement: the balance is covered by the latest increases).
    #[test]
    fn allocation_leaves_what_aging_covers() {
        let (s1, s2, s3, p1, p2) = (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
        let moves = [
            (s1, a("300")),
            (p1, a("-100")),
            (s2, a("400")),
            (s3, a("250")),
            (p2, a("-450")),
        ];
        let settled = allocate(&moves);
        let open = |d: Id| -> Amount {
            let raised: Amount = moves
                .iter()
                .filter(|(x, c)| *x == d && c.is_positive())
                .map(|(_, c)| *c)
                .sum();
            let closed: Amount = settled
                .iter()
                .filter(|s| s.debt == d)
                .map(|s| s.amount)
                .sum();
            raised - closed
        };
        let balance: Amount = moves.iter().map(|(_, c)| *c).sum();
        let items: Vec<(usize, Amount, Id)> = moves
            .iter()
            .enumerate()
            .filter(|(_, (_, c))| c.is_positive())
            .map(|(i, (d, c))| (i, *c, *d))
            .collect();
        let aged = super::super::aging::cover_latest(balance, items, s1);
        for (d, part) in aged {
            assert_eq!(open(d), part, "the open part of the debt of a document");
        }
        assert_eq!(open(s1), Amount::ZERO);
    }

    proptest::proptest! {
        /// Whatever the order of the debts and the payments, a pair is one row with a positive
        /// amount, no document closes or is closed by more than it moved, and nothing that could be
        /// closed stays open: the total closed is the smaller of the debts and the payments.
        #[test]
        fn the_allocation_closes_all_it_can_and_no_more(
            changes in proptest::collection::vec(-1_000_000i64..1_000_000, 0..16),
        ) {
            let moves: Vec<(Id, Amount)> = changes
                .into_iter()
                .map(|c| (Id::new(), Amount::from_scaled(c)))
                .collect();
            let settled = allocate(&moves);

            let mut pairs = std::collections::BTreeSet::new();
            for s in &settled {
                proptest::prop_assert!(s.amount.is_positive());
                proptest::prop_assert!(pairs.insert((s.debt, s.by)));
            }
            let (mut debts, mut payments) = (Amount::ZERO, Amount::ZERO);
            for (doc, change) in &moves {
                let taken: Amount = settled
                    .iter()
                    .filter(|s| if change.is_positive() { s.debt == *doc } else { s.by == *doc })
                    .map(|s| s.amount)
                    .sum();
                proptest::prop_assert!(taken <= change.abs());
                if change.is_positive() {
                    debts += *change;
                } else {
                    payments += change.abs();
                }
            }
            let closed: Amount = settled.iter().map(|s| s.amount).sum();
            proptest::prop_assert_eq!(closed, debts.min_of(payments));
        }
    }
}
