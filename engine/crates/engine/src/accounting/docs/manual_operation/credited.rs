//! The money of returned goods credited by a «Ручна операція» as the payment for the next supply
//! under the same contract: Дт 681 Кт 681 after a return, Дт 361 (362) Кт 681 after a decrease of
//! the price.
//!
//! A return or a discount of a paid supply leaves the seller owing the buyer
//! ([`crate::accounting::vat::cover::Cover::owed`]). When the parties agree by a letter to credit
//! that money to goods still to be supplied, it becomes an advance: the first event of п. 187.1
//! «а» ПКУ on the date of the document of the crediting. The operation then books Дт 643 «ПДВ
//! авансу» Кт 641 at the rates of the returned goods, and the next shipment closes 643 instead of
//! being charged again. It is the same crediting that «Повернення від покупця» and «Коригування
//! реалізації» make on their own date by «Переплату зараховано в аванс».
//!
//! Only the money of returned goods is credited here. An advance that is already a first event, a
//! netting (not money, [`crate::accounting::vat::cover::NettingKind::IntoAdvance`]) and the money a
//! payment agent still holds change nothing.

use std::collections::BTreeMap;

use kernel::{Amount, Id, MomentBound};

use super::advance::{Regime, buyer_deal, regime};
use super::{EntryLineDraft, EntrySide};
use crate::accounting::registers::vat_events::{VatEventKind, VatEventRecord};
use crate::accounting::rule_start::acts_on;
use crate::accounting::settlements::invoice::{DealKey, dim};
use crate::accounting::settlements::{BuyerDeal, SettlementAccounts, Side, contract_side};
use crate::accounting::vat::advance_lots::{AdvanceRate, vat_in_gross};
use crate::accounting::vat::attrs::VatEventAttrs;
use crate::accounting::vat::payment::OVERPAYMENT_CREDITED_BY_HAND;
use crate::accounting::vat::{
    self, Kind643, VatEvent, VatRate, VatRates, balance_kind, cover, liability,
};
use crate::document::{Document, MovementSet};
use crate::error::Result;
use crate::fields::Row;
use crate::gl::GlEntry;
use crate::posting::{BoundedReads, PostingCtx};
use crate::register_side::RegisterAccounts;
use crate::registers::RegMovement;
use crate::typed::Currencies;

/// The money of returned goods credited under one contract.
#[derive(Debug, Clone)]
pub struct Credited {
    pub deal: BuyerDeal,
    /// What leaves the money owed and what is paid instead, by the invoice and the rate.
    freed: Vec<Part>,
    paid: Vec<Part>,
    /// The VAT of the advance that the crediting makes.
    pub vat: Amount,
}

impl Credited {
    /// The credited money with VAT.
    pub fn gross(&self) -> Amount {
        self.freed.iter().map(|p| p.gross).sum()
    }
}

#[derive(Debug, Clone, Copy)]
struct Part {
    invoice: Option<Id>,
    rate: VatRate,
    gross: Amount,
    vat: Amount,
}

/// The amounts that the rows credit within one contract, by the contract: a debit of the buyer's
/// settlements against the credit of the advance account under the same contract.
fn amounts(
    ctx: &dyn BoundedReads,
    doc: &Document,
    accounts: &RegisterAccounts,
    lines: &[(&Row, EntryLineDraft)],
) -> Result<BTreeMap<BuyerDeal, Amount>> {
    use crate::accounting::policy::PolicyReadExt;
    let mut out: BTreeMap<BuyerDeal, Amount> = BTreeMap::new();
    let advance = SettlementAccounts::from_policy(&ctx.policy(&doc.org, doc.date)?)?
        .advance(Side::Customer)
        .to_string();
    for (_, line) in lines {
        let (dr, cr) = (EntrySide::Dr.account(line), EntrySide::Cr.account(line));
        let Some(amount) = line.amount.filter(|a| a.is_positive() && cr == advance) else {
            continue;
        };
        let (Some(from), Some(to)) = (
            contract_side(ctx, accounts, dr, &EntrySide::Dr.subs(line))?,
            contract_side(ctx, accounts, cr, &EntrySide::Cr.subs(line))?,
        ) else {
            continue;
        };
        let deal = buyer_deal(&to);
        if from.side == Side::Customer
            && to.side == Side::Customer
            && from.in_register
            && to.in_register
            && buyer_deal(&from) == deal
        {
            *out.entry(deal).or_default() += amount;
        }
    }
    Ok(out)
}

/// The money owed for returned goods of one key of the first event, by the rate of the returned
/// goods, the oldest first. A refund and a shipment take the oldest money owed.
fn owed_by_rate(
    events: &cover::Loaded,
    rates: &VatRates,
    key: Option<Id>,
) -> Result<Vec<(VatRate, Amount)>> {
    // `None`: money that is not of returned goods (a netting, the money of a payment agent).
    let mut lots: Vec<(Option<VatRate>, Amount)> = Vec::new();
    let mut failed = None;
    events.walk(key, |_, before, after, moved| {
        let change = after.owed - before.owed;
        if change.is_positive() {
            let rate = match moved.filter(|m| m.kind == VatEventKind::Return) {
                None => Ok(None),
                Some(m) => match AdvanceRate::of_event(rates, m.rate, m.rate_bp) {
                    Ok(AdvanceRate::Of(rate)) => Ok(Some(rate)),
                    Ok(AdvanceRate::Unknown) => rates.standard().map(Some),
                    Err(e) => Err(e),
                },
            };
            match rate {
                Ok(rate) => lots.push((rate, change)),
                Err(e) => failed = Some(e),
            }
        } else {
            let mut left = -change;
            for (_, open) in &mut lots {
                let take = (*open).min_of(left);
                *open -= take;
                left -= take;
            }
        }
    });
    match failed {
        Some(e) => Err(e),
        None => Ok(lots
            .into_iter()
            .filter_map(|(rate, open)| Some((rate?, open)))
            .filter(|(_, open)| open.is_positive())
            .collect()),
    }
}

/// The crediting of `amount` under `deal` before the operation; `None` when nothing is owed for
/// returned goods or the contract has no first event.
fn credit(
    ctx: &dyn BoundedReads,
    doc: &Document,
    rates: &VatRates,
    deal: BuyerDeal,
    amount: Amount,
) -> Result<Option<Credited>> {
    if regime(ctx, &doc.org, doc.date, deal)? == Regime::NoEvent {
        return Ok(None);
    }
    let before = MomentBound::Before(doc.moment());
    let of = (&deal.counterparty.id(), &deal.contract.id());
    let events = cover::Loaded::read(ctx, &doc.org, vat::OUT, of, before)?;

    let mut freed = Vec::new();
    let mut left = amount;
    for invoice in events.keys() {
        for (rate, open) in owed_by_rate(&events, rates, invoice)? {
            let gross = open.min_of(left);
            if gross.is_positive() {
                left -= gross;
                freed.push(Part {
                    invoice,
                    rate,
                    gross,
                    vat: vat_in_gross(rates, gross, rate)?,
                });
            }
        }
    }
    if freed.is_empty() {
        return Ok(None);
    }

    // The money comes back as a payment of the contract: it pays what is shipped and not paid, and
    // the rest is the advance.
    let mut cover = events.covers();
    let mut paid = Vec::new();
    let mut advance_vat = Amount::ZERO;
    for part in &freed {
        let was = cover.advance();
        let mut parts = cover.credit_return(&[(part.invoice, part.gross)], DealKey::Contract);
        let last = parts.pop();
        let mut rest = part.vat;
        for (invoice, gross) in parts {
            let vat = vat_in_gross(rates, gross, part.rate)?;
            rest -= vat;
            paid.push(Part {
                invoice,
                rate: part.rate,
                gross,
                vat,
            });
        }
        if let Some((invoice, gross)) = last {
            paid.push(Part {
                invoice,
                rate: part.rate,
                gross,
                vat: rest,
            });
        }
        let advance = cover.advance() - was;
        advance_vat += if advance == part.gross {
            part.vat
        } else {
            vat_in_gross(rates, advance, part.rate)?
        };
    }
    Ok(Some(Credited {
        deal,
        freed,
        paid,
        vat: advance_vat,
    }))
}

/// What the rows of the operation credit, by the contract, whether or not the operation books it.
pub fn credited(
    ctx: &dyn BoundedReads,
    doc: &Document,
    accounts: &RegisterAccounts,
    lines: &[(&Row, EntryLineDraft)],
) -> Result<Vec<Credited>> {
    let amounts = amounts(ctx, doc, accounts, lines)?;
    if amounts.is_empty() {
        return Ok(Vec::new());
    }
    let rates = VatRates::on(ctx, doc.date)?;
    let mut out = Vec::new();
    for (deal, amount) in amounts {
        out.extend(credit(ctx, doc, &rates, deal, amount)?);
    }
    Ok(out)
}

/// [`credited`] by the rows of the stored operation `doc`, each with the VAT of its advance that the
/// accountant entered in the same operation.
pub fn of_operation(ctx: &dyn BoundedReads, doc: &Document) -> Result<Vec<(Credited, Amount)>> {
    let accounts = RegisterAccounts::load(ctx, &doc.org, doc.date)?;
    let drafts = doc
        .table_draft_in(super::ENTRIES, &Currencies::of(ctx))
        .value;
    let lines = super::lines(doc, drafts);
    Ok(credited(ctx, doc, &accounts, &lines)?
        .into_iter()
        .map(|c| {
            let by_hand = entered_by_hand(&lines, c.deal);
            (c, by_hand)
        })
        .collect())
}

/// The VAT of the advance of `deal` that the operation `doc`, which credits nothing under the deal,
/// enters by hand.
pub fn vat_apart(ctx: &dyn BoundedReads, doc: &Document, deal: BuyerDeal) -> Result<Amount> {
    if of_operation(ctx, doc)?.iter().any(|(c, _)| c.deal == deal) {
        return Ok(Amount::ZERO);
    }
    let drafts = doc
        .table_draft_in(super::ENTRIES, &Currencies::of(ctx))
        .value;
    Ok(entered_by_hand(&super::lines(doc, drafts), deal))
}

/// The VAT of the advance that the accountant entered in the rows for `deal`: Дт 643 Кт 641.
fn entered_by_hand(lines: &[(&Row, EntryLineDraft)], deal: BuyerDeal) -> Amount {
    let party = [
        Some(deal.counterparty.to_string()),
        Some(deal.contract.to_string()),
    ];
    lines
        .iter()
        .filter(|(_, line)| {
            EntrySide::Dr.account(line) == liability::ADVANCE_VAT
                && EntrySide::Cr
                    .account(line)
                    .starts_with(crate::acc::TAXES.code())
                && EntrySide::Dr.subs(line)[..2] == party
        })
        // A row without an amount enters nothing.
        .filter_map(|(_, line)| line.amount)
        .sum()
}

/// The entries and the events of the crediting, into `set`.
pub fn post(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    accounts: &RegisterAccounts,
    lines: &[(&Row, EntryLineDraft)],
    set: &mut MovementSet,
) -> Result<()> {
    if !acts_on(ctx, &doc.org, &OVERPAYMENT_CREDITED_BY_HAND, doc.date)? {
        return Ok(());
    }
    let credited = credited(ctx, doc, accounts, lines)?;
    if credited.is_empty() {
        return Ok(());
    }
    let rates = VatRates::on(ctx, doc.date)?;
    let tax = liability::vat_tax_id(ctx)?;
    let kind = balance_kind::kind_id(ctx, Kind643::Advance)?;
    for c in credited {
        let (party, contract) = (c.deal.counterparty.id(), c.deal.contract.id());
        for (sign, parts) in [(-1, &c.freed), (1, &c.paid)] {
            for p in parts {
                set.movement(event(&rates, sign, c.deal, p));
            }
        }
        let vat = (c.vat - entered_by_hand(lines, c.deal)).max_of(Amount::ZERO);
        let entry: Option<GlEntry> = liability::advance(
            balance_kind::subs(party, contract, &kind),
            vat,
            tax.as_deref(),
            format!(
                "Податкові зобов'язання з ПДВ із переплати, зарахованої в оплату майбутньої поставки, {}",
                doc.number
            ),
        );
        if let Some(entry) = entry {
            set.entry(entry);
        }
    }
    Ok(())
}

/// The event of a part: a refund of the money owed or its payment for the goods to come, marked
/// [`cover::CREDIT_AS_ADVANCE`] as those of a return, so that the invoice named here stays.
fn event(rates: &VatRates, sign: i8, deal: BuyerDeal, p: &Part) -> RegMovement {
    VatEvent::out(VatEventKind::Payment.code())
        .sign(sign)
        .party(deal.counterparty.id(), deal.contract.id())
        .amounts(p.gross, p.vat)
        .rate(rates, p.rate.code())
        .attrs(VatEventAttrs {
            credit_as_advance: Some(true),
            ..VatEventAttrs::default()
        })
        .movement()
        .dim_opt(dim(), p.invoice)
}

/// Whether the movement is an event of a crediting that the operation booked ([`post`]).
pub fn is_booked(m: &crate::registers::StoredMovement) -> Result<bool> {
    Ok(m.register == vat::VAT_EVENTS
        && m.row.dim(VatEventRecord::F.event.name()) == Some(VatEventKind::Payment.code())
        && cover::credits_as_advance(m.attrs.as_ref())?)
}
