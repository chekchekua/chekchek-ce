//! We are the commission agent: the money of the buyers that came before a sale
//! (`module_sdk_ledger::ports::BuyersMoney`).
//!
//! Whose the money is, the documents of the day of the payment tell (ЦКУ ст. 1011, 1020; п. 44.1,
//! 292.4 ПКУ): the paid invoice names goods that are on commission. An advance without such
//! documents is the income of the agent until the sale shows the goods of a committent. The advance
//! stays as it was known on its day; what used it up later is told apart.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::caps::Cap;
use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::kinds::{Contract, Item};
use module_sdk_ledger::ports::{AdvanceInvoice, AdvanceUse, BuyerAdvance, BuyersMoney};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{AnyDocRef, DimValue, Kind, Ref, TypedRow};
use module_sdk_ledger::vat::supply::{self, SupplyLine, SupplyTotalsView};

use super::buyer_account::{self, BuyerAccount};
use super::proceeds_match::{self, BuyerEvent, Matches};
use crate::documents::committent::fee_of;
use crate::documents::held_stock::Held;
use crate::model::COMMITTENT;
use crate::model::contract::AgentContractData;

/// The accounts of our own goods that an invoice may name.
const OWN_GOODS: [&str; 2] = [acc::GOODS.code(), acc::FINISHED_GOODS.code()];

/// The advances of the buyers of `org` and what became of them; empty without contracts of
/// commission.
pub fn read(ctx: &dyn PostingReads, org: &Id) -> Result<BuyersMoney> {
    let mut out = BuyersMoney::default();
    if !sells_for_committents(ctx, org)? {
        return Ok(out);
    }

    let own_supplies = ctx.app().documents_with(Cap::Supply(Side::Customer));
    for account in buyer_account::read(ctx, org, None)? {
        let matches = proceeds_match::matches(&account.events);
        advances(ctx, org, &account, &matches, &mut out.advances)?;
        uses(ctx, &account, &matches, &own_supplies, &mut out.uses)?;
    }
    out.advances
        .sort_by_key(|a| (a.payment.moment, a.payment.document));
    out.uses.sort_by_key(|u| (u.used, u.used_by));
    Ok(out)
}

/// Whether the organization has a contract of commission as the agent.
fn sells_for_committents(ctx: &dyn PostingReads, org: &Id) -> Result<bool> {
    for card in ctx.catalog_items(Contract::CODE, Some(org))? {
        if card.data.read_or_default(ContractData::F.kind)? == COMMITTENT {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The advances under a contract, each as the documents of its day show it. An invoice paid in parts
/// gives each payment its share, and nothing to what is paid over its total.
fn advances(
    ctx: &dyn PostingReads,
    org: &Id,
    account: &BuyerAccount,
    matches: &Matches,
    out: &mut Vec<BuyerAdvance>,
) -> Result<()> {
    let mut paid_before: BTreeMap<Id, Amount> = BTreeMap::new();
    for (event, what) in account.events.iter().enumerate() {
        let BuyerEvent::Settled(whole) = *what else {
            continue;
        };
        let invoice = account.invoice(event);
        let mut paid = Amount::ZERO..whole;
        if let Some(invoice) = invoice {
            let sum = paid_before.entry(invoice.id()).or_default();
            paid = *sum..*sum + whole;
            *sum = paid.end;
        }

        let advance = matches.advance(event);
        if !advance.is_positive() {
            continue;
        }
        let mut told = None;
        if let Some(invoice) = invoice {
            let goods = InvoiceGoods::on(ctx, org, invoice, account.moment(event))?;
            let part = proceeds_match::committents_part(
                goods.of_payments(paid.end) - goods.of_payments(paid.start),
                matches.committents_at_once(event),
                advance,
            );
            told = part.is_positive().then(|| AdvanceInvoice {
                invoice,
                committents: part,
                fee: goods.fee_in(part),
            });
        }
        out.push(BuyerAdvance {
            payment: account.payment(ctx, event, advance)?,
            told,
        });
    }
    Ok(())
}

/// The parts of the advances under a contract that something other than the goods of committents
/// used up.
fn uses(
    ctx: &dyn PostingReads,
    account: &BuyerAccount,
    matches: &Matches,
    own_supplies: &[String],
    out: &mut Vec<AdvanceUse>,
) -> Result<()> {
    for part in matches.used_later().filter(|p| p.sale.is_none()) {
        let used_by = account.document(part.matched);
        let doc_type = ctx.document_type_of(&used_by)?;
        out.push(AdvanceUse {
            payment: account.payment(ctx, part.settled, part.amount)?,
            used_by,
            used: account.moment(part.matched),
            own_sale: doc_type.is_some_and(|t| own_supplies.contains(&t)),
        });
    }
    Ok(())
}

/// The goods of committents in an invoice for payment, VAT included.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct InvoiceGoods {
    total: Amount,
    committents: Amount,
    /// The fee in `committents`.
    fee: Amount,
}

impl InvoiceGoods {
    /// The goods of the invoice that are on 024 at the moment of its payment. An invoice of a later
    /// day tells nothing: the documents of the day of the payment decide.
    fn on(ctx: &dyn PostingReads, org: &Id, invoice: AnyDocRef, at: Moment) -> Result<Self> {
        let Some(doc) = ctx.document_opt(&invoice.id())? else {
            return Ok(InvoiceGoods::default());
        };
        if doc.date > at.date {
            return Ok(InvoiceGoods::default());
        }

        let mut out = InvoiceGoods {
            total: SupplyTotalsView::of(&doc)?.total,
            ..InvoiceGoods::default()
        };
        for line in supply::item_lines(ctx, &doc, &[])? {
            out.add(ctx, org, &line, MomentBound::Before(at))?;
        }
        Ok(out)
    }

    /// Adds the part of a line held for committents. Goods that we have of our own as well are not
    /// told apart: they count as our own.
    fn add(
        &mut self,
        ctx: &dyn PostingReads,
        org: &Id,
        line: &SupplyLine,
        at: MomentBound,
    ) -> Result<()> {
        let Some(item) = line.item.map(Ref::<Item>::new) else {
            return Ok(());
        };
        for account in OWN_GOODS {
            let own = ctx.account_net_of(org, &SubcontoKey::new(account, item.id()), at)?;
            if own.is_positive() {
                return Ok(());
            }
        }

        let amount = line.weight.round(Rounding::Kopeck);
        let mut wanted = line.qty;
        let held = AccountQuery::new(Held::Goods.account())
            .sub(0, item.id())
            .by_subconto(3);
        for row in ctx.account_balance(org, &held, at)? {
            let qty = row.qty.min_of(wanted);
            let contract = Ref::<Contract>::from_dim("contract", row.sub[2].as_deref())?;
            let (Some(contract), true) = (contract, qty.is_positive()) else {
                continue;
            };
            let part = qty.share_of(line.qty, amount);
            let card = ctx.catalog_item_of(Contract::CODE, &contract.id())?;
            self.committents += part;
            self.fee += fee_of(part, AgentContractData::of(&card)?.withheld_fee());
            wanted -= qty;
        }
        Ok(())
    }

    /// The goods of committents in the payments of the invoice that make `paid` together; what is
    /// paid over its total is not for them.
    fn of_payments(&self, paid: Amount) -> Amount {
        if paid >= self.total {
            return self.committents;
        }
        let Some(share) = paid.exact().checked_div(self.total.exact()) else {
            return Amount::ZERO;
        };
        self.committents.pro_rata(share, Rounding::Kopeck)
    }

    /// The fee in `part` of the goods of committents.
    fn fee_in(&self, part: Amount) -> Amount {
        let Some(share) = part.exact().checked_div(self.committents.exact()) else {
            return Amount::ZERO;
        };
        self.fee.pro_rata(share, Rounding::Kopeck)
    }
}
