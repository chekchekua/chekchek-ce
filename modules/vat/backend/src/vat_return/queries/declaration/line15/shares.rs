//! The tax invoices of the supplier that a decrease of line 15 takes from.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyDocRef;

use super::{Move, ReturnCredit, TakeUp, credit_by};
use crate::domain::sign::allocate;
use crate::invoices::documents::generator::decrease_order;
use crate::invoices::documents::incoming_tax_adjustment::{
    adjusted_source, returned_purchases, returned_rows,
};
use crate::invoices::documents::incoming_tax_invoice::{
    AssetMark, Unadjusted, asset_mark, drawn_on, of_advance, registrations_of,
    registrations_of_contract, unadjusted,
};
use crate::model::policy::{RefundPastTerm, VatPolicy};
use crate::model::sources::{PRICE_CHANGE, SUPPLIER_RETURN};
use crate::queries::buyer_supply;

/// What a decrease of the credit is of (п. 192.1 абз. 1 ПКУ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decrease {
    /// A return of goods.
    Return,
    /// A decrease of the price of goods already received.
    Price,
    /// A refund of a prepayment (no goods returned).
    Refund,
}

/// A tax invoice's share of the line 15 decrease.
#[derive(Debug, Clone)]
pub(super) struct Share {
    /// The registration of the tax invoice; `None` if no invoice is left for the share.
    pub(super) invoice: Option<Id>,
    /// The period the tax invoice was drawn up in and its non-current-assets flag.
    pub(super) key: (Option<Period>, bool),
    /// The item whose invoice rows the share took; `None` for rows without an item, or a share of
    /// the invoice as a whole.
    pub(super) item: Option<Id>,
    /// With VAT, positive.
    pub(super) gross: Amount,
    /// The day of the return or refund behind the share.
    pub(super) on: Date,
    /// What the share is of.
    pub(super) what: Decrease,
    /// Whether the share is compensated by liabilities under the mechanism of п. 198.5 ПКУ instead
    /// of line 15 ([`SelfInvoiced`]): a prepayment refund on an invoice past the term, with the
    /// option `SELF_INVOICE`.
    pub(super) self_invoice: bool,
    /// The document of the move behind the share.
    pub(super) recorder: Id,
}

/// A registration of the supplier's tax invoice a decrease of the contract may correct.
struct Candidate {
    doc: Document,
    /// The day the supplier drew up the invoice (графа 3.1), used for the order «the latest first».
    drawn: Date,
    /// The non-current-assets flag of its rows (графа 3.2).
    assets: AssetMark,
    /// Whether it is an invoice on an advance (no purchase is its source): a refund of the
    /// prepayment corrects it first.
    advance: bool,
    left: Unadjusted,
    /// The last day an adjustment to it can be registered (п. 192.1 абз. 2 ПКУ).
    last_day: Date,
}

/// How a contract's line 15 decrease is spread over the supplier's tax invoices.
///
/// - **By the goods** (Порядок № 1307 п. 21: the adjustment names the tax invoice it changes;
///   п. 23: the row of the invoice with «−»; ПКУ пп. «б» пп. 192.1.1: the credit «у зв'язку з
///   отриманням таких товарів»): a return to the supplier (or a refund «на підставі» it) takes from
///   the invoices whose rows hold the returned item. An invoice without the nomenclature of its
///   rows (an advance by a generic row) comes after those with the goods, and an invoice of other
///   goods is used only when nothing else is left (unverified).
/// - **Within what is left** of each invoice and of its rows for the item ([`Unadjusted`]: minus
///   the registered adjustments and minus what line 15 of earlier periods reduced and no adjustment
///   has taken up yet).
/// - **The order** among invoices that both hold the goods is
///   [`decrease_order`], the rule of the seller's
///   adjustments: the invoices of the returned supply first, then the contract's other invoices,
///   the latest first; for a prepayment refund, invoices on an advance first, the latest first.
///   Тимчасово (unverified): the norm names no order.
///
/// A return whose decrease a registered adjustment already makes (line 14) takes nothing while
/// other returns of the month are left. The shares are scaled to the line's decrease.
pub(super) fn shares(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    r: &ReturnCredit,
    through: Date,
) -> Result<Vec<Share>> {
    shares_by(ctx, org, r, through, TakeUp::OwnMonthFirst)
}

/// [`shares`] of a line computed by the order `take_up`.
pub(super) fn shares_by(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    r: &ReturnCredit,
    through: Date,
    take_up: TakeUp,
) -> Result<Vec<Share>> {
    let line = r.full_gross();
    if !line.is_positive() {
        return Ok(Vec::new());
    }
    let mut invoices = Candidates {
        ctx,
        through,
        list: Vec::new(),
    };
    for doc in registrations_of_contract(ctx, org, r.key, through)? {
        invoices.add(doc)?;
    }
    invoices.subtract_pending(org, r, take_up)?;

    // With the buyer's-supply option, goods of a tax invoice past the term went back as a supply
    // (`crate::queries::buyer_supply`), so a return takes only from invoices that an adjustment can
    // still be registered to.
    let past_term_is_supply = buyer_supply::is_supply(ctx, org, through)?;
    let mut out: Vec<Share> = Vec::new();
    for m in moves_to_share(ctx, org, r, through)? {
        // The option on the day of the refund.
        let refund_past_term = VatPolicy::load(ctx, org, m.date)?.refund_past_term;
        for part in parts_of(ctx, &m)? {
            let what = part.decrease(ctx);
            let taking = Taking {
                of: &m,
                what,
                skip_past_term: past_term_is_supply && what == Decrease::Return,
                self_invoice: refund_past_term == RefundPastTerm::SelfInvoice
                    && what == Decrease::Refund,
            };
            out.extend(invoices.take(&taking, &part)?);
        }
    }

    // Scales the shares to the line's decrease; the rounding remainder goes to the largest share.
    let taken: Amount = out.iter().map(|s| s.gross).sum();
    if taken.is_positive() && taken != line {
        let by: Vec<Amount> = out.iter().map(|s| s.gross).collect();
        for (share, gross) in out.iter_mut().zip(allocate(line, &by)?) {
            share.gross = gross;
        }
    }
    Ok(out)
}

/// The moves of the line that take from the invoices. Returns whose decrease a registered
/// adjustment already makes take nothing, unless nothing else is left.
fn moves_to_share(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    r: &ReturnCredit,
    through: Date,
) -> Result<Vec<Move>> {
    let mut moves = Vec::new();
    for m in &r.moves {
        if !adjusted_source(ctx, org, &AnyDocRef(m.recorder), through)? {
            moves.push(m.clone());
        }
    }
    Ok(if moves.is_empty() {
        r.moves.clone()
    } else {
        moves
    })
}

/// A part of a move: the goods of one document, or the refund of a prepayment.
struct MovePart {
    /// The return of goods or the decrease of their price; `None` for a refund of a prepayment.
    goods: Option<Document>,
    gross: Amount,
    vat: Amount,
}

impl MovePart {
    fn decrease(&self, ctx: &dyn module_sdk_ledger::PostingReads) -> Decrease {
        match &self.goods {
            None => Decrease::Refund,
            Some(doc) if changes_price(ctx, doc) => Decrease::Price,
            Some(_) => Decrease::Return,
        }
    }
}

fn changes_price(ctx: &dyn module_sdk_ledger::PostingReads, doc: &Document) -> bool {
    ctx.app().document_has(&doc.doc_type, PRICE_CHANGE)
}

/// Whether a document is of the goods of a purchase: a return of them, a decrease of their price.
fn returns_goods(ctx: &dyn module_sdk_ledger::PostingReads, doc: &Document) -> bool {
    ctx.app().document_has(&doc.doc_type, SUPPLIER_RETURN) || changes_price(ctx, doc)
}

/// Splits a move into its parts: returns of goods (the return itself, the returns of paid goods
/// that a refund pays back, or the return that a refund is entered «на підставі») and the refund of
/// a prepayment.
fn parts_of(ctx: &dyn module_sdk_ledger::PostingReads, m: &Move) -> Result<Vec<MovePart>> {
    let whole = |goods: Document| {
        vec![MovePart {
            goods: Some(goods),
            gross: m.gross,
            vat: m.vat,
        }]
    };
    let doc = ctx.document_opt(&m.recorder)?;
    let based_on = match doc.as_ref().and_then(|d| d.based_on) {
        Some(id) => ctx.document_opt(&id)?,
        None => None,
    };
    if let Some(doc) = doc.filter(|d| returns_goods(ctx, d)) {
        return Ok(whole(doc));
    }
    if let Some(doc) = based_on.filter(|d| returns_goods(ctx, d)) {
        return Ok(whole(doc));
    }

    let vat_of = |part: Amount| {
        if part == m.gross || m.gross.is_zero() {
            m.vat
        } else {
            Amount::new(m.vat.decimal() * part.decimal() / m.gross.decimal())
        }
    };
    let mut parts = Vec::new();
    let mut rest = m.gross;
    for (id, gross) in &m.returns {
        if let Some(doc) = ctx.document_opt(id)? {
            parts.push(MovePart {
                goods: Some(doc),
                gross: *gross,
                vat: vat_of(*gross),
            });
            rest -= *gross;
        }
    }
    if rest.is_positive() {
        parts.push(MovePart {
            goods: None,
            gross: rest,
            vat: vat_of(rest),
        });
    }
    Ok(parts)
}

/// How a part of a move takes from the invoices.
struct Taking<'m> {
    of: &'m Move,
    what: Decrease,
    /// The invoices past the term of registration of an adjustment give nothing.
    skip_past_term: bool,
    /// The part taken from an invoice past the term is compensated by liabilities
    /// ([`Share::self_invoice`]).
    self_invoice: bool,
}

impl Taking<'_> {
    /// The share of the part of `item` taken from `invoice`, or left without an invoice.
    fn share(&self, invoice: Option<&Candidate>, item: Option<Id>, gross: Amount) -> Share {
        let past_term = invoice.is_some_and(|c| c.last_day < self.of.date);
        Share {
            invoice: invoice.map(|c| c.doc.id),
            key: match invoice {
                Some(c) => (Some(Period::of(c.drawn)), c.assets.of_item(item)),
                None => (None, false),
            },
            item,
            gross,
            on: self.of.date,
            what: self.what,
            self_invoice: self.self_invoice && past_term,
            recorder: self.of.recorder,
        }
    }
}

/// Which invoices a returned item takes from, in turn.
#[derive(Clone, Copy)]
enum Pass {
    /// The invoices with rows of the item; for a part without an item, any invoice in the order.
    WithItem,
    /// The invoices without nomenclature.
    WithoutItems,
    /// The rest (unverified).
    Rest,
}

/// The registrations of the supplier's tax invoices a decrease may correct.
struct Candidates<'a> {
    ctx: &'a dyn module_sdk_ledger::PostingReads,
    through: Date,
    list: Vec<Candidate>,
}

impl Candidates<'_> {
    /// The candidate of the registration `doc`, added if new.
    fn add(&mut self, doc: Document) -> Result<&mut Candidate> {
        let known = self.list.iter().position(|c| c.doc.id == doc.id);
        let i = match known {
            Some(i) => i,
            None => {
                self.list.push(Candidate {
                    drawn: drawn_on(&doc)?,
                    assets: asset_mark(self.ctx, &doc)?,
                    advance: of_advance(self.ctx, &doc)?,
                    left: unadjusted(self.ctx, &doc, self.through)?,
                    last_day: buyer_supply::last_adjustment_day(self.ctx, &doc)?,
                    doc,
                });
                self.list.len() - 1
            }
        };
        Ok(&mut self.list[i])
    }

    /// Subtracts what line 15 of earlier periods reduced and no adjustment has taken up yet.
    fn subtract_pending(&mut self, org: &Id, r: &ReturnCredit, take_up: TakeUp) -> Result<()> {
        for (period, waiting) in &r.pending {
            let earlier = credit_by(self.ctx, org, *period, take_up, Some(r.key))?
                .into_iter()
                .find(|e| e.key == r.key);
            let Some(earlier) = earlier else {
                continue;
            };
            let whole = earlier.full_gross();
            if !whole.is_positive() {
                continue;
            }
            for s in shares_by(self.ctx, org, &earlier, period.last_day(), take_up)? {
                let Some(id) = s.invoice else {
                    continue;
                };
                let Some(doc) = self.ctx.document_opt(&id)? else {
                    continue;
                };
                let part = Amount::new(s.gross.decimal() * waiting.decimal() / whole.decimal());
                self.add(doc)?.left.take(s.item, part);
            }
        }
        Ok(())
    }

    /// Takes a part of a move from the invoices.
    fn take(&mut self, taking: &Taking<'_>, part: &MovePart) -> Result<Vec<Share>> {
        let mut related: Vec<Id> = Vec::new();
        let wants = match &part.goods {
            Some(doc) => {
                related = self.invoices_of_goods(doc)?;
                returned_rows(self.ctx, doc, part.gross, part.vat)?
            }
            // A refund of a prepayment: no goods.
            None => vec![(None, part.gross)],
        };
        let mut order: Vec<usize> = (0..self.list.len()).collect();
        decrease_order(
            &mut order,
            |&i| match taking.what {
                Decrease::Refund => self.list[i].advance,
                Decrease::Return | Decrease::Price => related.contains(&self.list[i].doc.id),
            },
            |&i| (self.list[i].drawn, self.list[i].doc.moment()),
        );

        let mut out = Vec::new();
        for (item, want) in wants {
            let mut left = want;
            for pass in [Pass::WithItem, Pass::WithoutItems, Pass::Rest] {
                for &i in &order {
                    if !left.is_positive() {
                        break;
                    }
                    let candidate = &mut self.list[i];
                    if taking.skip_past_term && candidate.last_day < taking.of.date {
                        continue;
                    }
                    let Some((of, gross)) = candidate.take(pass, item, left) else {
                        continue;
                    };
                    out.push(taking.share(Some(candidate), of, gross));
                    left -= gross;
                }
            }
            if left.is_positive() {
                out.push(taking.share(None, item, left));
            }
        }
        Ok(out)
    }

    /// Adds the invoices of the purchases that the goods of `doc` come from.
    fn invoices_of_goods(&mut self, doc: &Document) -> Result<Vec<Id>> {
        let mut out = Vec::new();
        for purchase in returned_purchases(doc)? {
            let Some(purchase) = self.ctx.document_opt(&purchase)? else {
                continue;
            };
            for invoice in registrations_of(self.ctx, &purchase)? {
                if invoice.date <= self.through {
                    out.push(invoice.id);
                    self.add(invoice)?;
                }
            }
        }
        Ok(out)
    }
}

impl Candidate {
    /// Takes up to `want` of `item` in a pass; returns the item whose rows it took (`None`: of the
    /// invoice as a whole) and the amount.
    fn take(&mut self, pass: Pass, item: Option<Id>, want: Amount) -> Option<(Option<Id>, Amount)> {
        let (room, of) = match (pass, item) {
            (Pass::WithItem, Some(_)) => (self.left.of_item(item), item),
            (Pass::WithItem, None) => (self.left.gross, None),
            (Pass::WithoutItems, Some(_)) if !self.left.has_items() => (self.left.gross, None),
            (Pass::Rest, Some(_)) => (self.left.gross, item),
            (Pass::WithoutItems | Pass::Rest, _) => return None,
        };
        let taken = want.min_of(room);
        if !taken.is_positive() {
            return None;
        }
        self.left.take(of, taken);
        Some((of, taken))
    }
}
