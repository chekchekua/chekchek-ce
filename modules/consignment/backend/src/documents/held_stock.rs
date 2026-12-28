//! The inventories of another party that we hold, off the balance: the customer's raw materials on
//! 022 (we are the processor) and the committent's goods on 024 (we are the commission agent). They
//! stay the property of their owner (ЦКУ ст. 840, 1011; пп. 14.1.41 ПКУ), so they never reach
//! accounts 20 and 28. Інструкція № 291, рах. 02: such values are kept «за цінами, що передбачені в
//! договорах», by one-sided entries.
//!
//! [`HeldStock`] reads what a contract still has on the account before a document and gives the
//! contract value of the part taken: the balance of an item in proportion to the quantity, and the
//! whole balance with the last unit, so nothing is left without a quantity.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::{Contract, Counterparty, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::remainder::ItemQty;

/// Whose inventories an account holds; the subconto of both are the item, the owner and the
/// contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// The raw materials of a customer (Інструкція № 291, субрах. 022).
    Materials,
    /// The goods of a committent (Інструкція № 291, субрах. 024).
    Goods,
}

impl Held {
    pub const fn account(self) -> &'static str {
        match self {
            Held::Materials => acc::MATERIALS_FOR_PROCESSING.code(),
            Held::Goods => acc::GOODS_ON_CONSIGNMENT_RECEIVED.code(),
        }
    }
}

/// The owner of the inventories and the contract they were taken under: the second and the third
/// subconto of the account.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Owner {
    pub counterparty: Ref<Counterparty>,
    pub contract: Ref<Contract>,
}

impl Owner {
    /// The subconto of the account for an item of the owner.
    fn subs(self, item: Ref<Item>) -> [String; 3] {
        [
            item.id().to_string(),
            self.counterparty.id().to_string(),
            self.contract.id().to_string(),
        ]
    }

    /// The receipt of an item on the account.
    pub fn received(self, held: Held, item: Ref<Item>, qty: Qty, amount: Amount) -> GlEntry {
        GlEntry::debit_only(held.account(), amount)
            .dr_subs(self.subs(item))
            .dr_qty(qty)
    }

    /// The disposal of an item from the account.
    pub fn released(self, held: Held, item: Ref<Item>, qty: Qty, amount: Amount) -> GlEntry {
        GlEntry::credit_only(held.account(), amount)
            .cr_subs(self.subs(item))
            .cr_qty(qty)
    }
}

/// What the owner still has on the account just before a document, per item, less what the rows of
/// the document have taken.
pub(crate) struct HeldStock<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    doc: &'a Document,
    held: Held,
    owner: Owner,
    items: BTreeMap<Id, (Qty, Amount)>,
}

impl<'a> HeldStock<'a> {
    pub fn before(
        ctx: &'a dyn module_sdk_ledger::BoundedReads,
        doc: &'a Document,
        held: Held,
        owner: Owner,
    ) -> HeldStock<'a> {
        HeldStock {
            ctx,
            doc,
            held,
            owner,
            items: BTreeMap::new(),
        }
    }

    /// The balance of an item before the document, without the entries of the document itself (a
    /// repost, a change of the date).
    fn read(&self, item: Ref<Item>) -> Result<(Qty, Amount)> {
        let subs = self.owner.subs(item);
        let key = SubcontoKey::new(self.held.account(), &subs[0])
            .sub2(&subs[1])
            .sub3(&subs[2]);
        let at = module_sdk_ledger::stock::stock_moment(self.doc);
        let (mut qty, mut amount) = (Qty::ZERO, Amount::ZERO);
        for row in
            self.ctx
                .account_balance_of(&self.doc.org, &key, false, MomentBound::Before(at))?
        {
            qty += row.qty;
            amount += row.net();
        }
        let subs = subs.map(Some);
        for e in self.ctx.recorder_entries(&self.doc.id)? {
            if e.moment >= at {
                continue;
            }
            let g = &e.entry;
            if g.dr.as_str() == self.held.account() && g.dr_sub == subs {
                qty -= quantity(g.dr_qty)?;
                amount -= g.amount;
            }
            if g.cr.as_str() == self.held.account() && g.cr_sub == subs {
                qty += quantity(g.cr_qty)?;
                amount += g.amount;
            }
        }
        Ok((qty, amount))
    }

    /// The quantity of an item received from the owner under the contract by the end of the day of
    /// the document.
    pub fn received(&self, reads: &ReadCtx<'_>, item: Ref<Item>) -> Result<Qty> {
        let mut query = AccountQuery::new(self.held.account());
        for (i, sub) in self.owner.subs(item).into_iter().enumerate() {
            query = query.sub(i, sub);
        }
        Ok(reads
            .account_turnovers(&self.doc.org, &query, Date::MIN, self.doc.date)?
            .iter()
            .map(|r| r.qty_dr)
            .sum())
    }

    fn item(&mut self, item: Ref<Item>) -> Result<&mut (Qty, Amount)> {
        if !self.items.contains_key(&item.id()) {
            let read = self.read(item)?;
            self.items.insert(item.id(), read);
        }
        self.items
            .get_mut(&item.id())
            .ok_or_else(|| Error::internal("залишок чужих запасів не прочитано"))
    }

    /// The quantity of an item that is left.
    pub fn qty(&mut self, item: Ref<Item>) -> Result<Qty> {
        Ok(self.item(item)?.0)
    }

    /// Takes a quantity of an item and returns its contract value. The caller has checked that so
    /// much is left ([`HeldStock::qty`]).
    pub fn take(&mut self, item: Ref<Item>, qty: Qty) -> Result<Amount> {
        let held = self.item(item)?;
        let amount = qty.share_of(held.0, held.1);
        held.0 -= qty;
        held.1 -= amount;
        Ok(amount)
    }
}

/// The quantity of an entry of the account that a document of the module made: it always has one.
fn quantity(qty: Option<Qty>) -> Result<Qty> {
    qty.ok_or_else(|| Error::internal("запис чужих запасів без кількості"))
}

/// The quantity of each of `items` the account has under the contract just before `doc`; `None` when
/// the deal (the owner and the contract of a base read as a draft) is not named in full.
pub(crate) fn held_of_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    held: Held,
    deal: (Option<Ref<Counterparty>>, Option<Ref<Contract>>),
    items: impl IntoIterator<Item = Ref<Item>>,
) -> Result<Option<Vec<ItemQty>>> {
    let (Some(counterparty), Some(contract)) = deal else {
        return Ok(None);
    };
    let owner = Owner {
        counterparty,
        contract,
    };
    let mut stock = HeldStock::before(ctx, doc, held, owner);
    let mut out: Vec<ItemQty> = Vec::new();
    for item in items {
        if !out.iter().any(|(i, _)| *i == item) {
            out.push((item, stock.qty(item)?));
        }
    }
    Ok(Some(out))
}

/// The items of the owner on the account just before a document, by name: `(item, quantity)`.
pub(crate) fn held_items(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    held: Held,
    owner: Owner,
) -> Result<Vec<(Ref<Item>, Qty)>> {
    let mut items = BTreeSet::new();
    for e in ctx.gl_entries(&EntryQuery {
        org: Some(doc.org),
        to: Some(doc.date),
        account: Some(held.account().into()),
        sub_filter: [
            None,
            Some(owner.counterparty.id().to_string()),
            Some(owner.contract.id().to_string()),
        ],
        ..Default::default()
    })? {
        if e.entry.dr.as_str() == held.account()
            && let Some(item) = e.entry.dr_sub[0].as_deref()
        {
            items.insert(Id::parse(item)?);
        }
    }
    let mut stock = HeldStock::before(ctx, doc, held, owner);
    let names = ctx.names();
    let mut out = Vec::new();
    for item in items {
        let qty = stock.qty(Ref::new(item))?;
        if qty.is_positive() {
            out.push((names.sort_key(&item.to_string()), Ref::new(item), qty));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out.into_iter().map(|(_, item, qty)| (item, qty)).collect())
}
