//! The credit above the supplies it was taken for, supply by supply.
//!
//! The first event of a contract holds every supply and prepayment, also those without a registered
//! tax invoice of the supplier (an invoice not received yet, a debt entered as an opening balance).
//! They bore no credit in the books (п. 198.6 ПКУ), so they cannot make up for the credit of other
//! goods that were returned: the buyer reduces the credit of the invoice of the returned goods
//! (пп. «б» пп. 192.1.1 ПКУ). Here a tax invoice is of the supply it names, otherwise of the supply
//! of its day; the rest of an invoice is of the nearest earlier supplies without one, or, drawn up
//! while the contract is prepaid, of the next supplies. The credit of an invoice above its supplies
//! after the returns is what line 15 reduces, at most by the returns themselves.

use std::collections::BTreeMap;

use engine::prelude::*;
use engine::rule_start::{RULE_START, fixed_through};
use engine::typed::TypedRow;

use super::Registered;
use super::{is_decrease, moves_of};
use crate::invoices::documents::INCOMING_ADJUSTMENT;
use crate::invoices::documents::incoming_tax_adjustment::{
    IncomingTaxAdjustmentHeader, returned_purchases,
};
use crate::invoices::documents::incoming_tax_invoice::{drawn_on, purchase_id_of};
use crate::invoices::queries::first_event::{EventKind, Step};
use crate::model::changed_rules::LINE_15_BY_SUPPLIES;

/// A return of goods or a decrease of the price that lowered the first event.
struct Returned {
    on: Date,
    /// The document that lowered the first event.
    by: Id,
    /// The purchases it corrects.
    of: Vec<Id>,
    gross: Amount,
    /// Whether line 15 is about it ([`is_decrease`]).
    counted: bool,
}

/// A supplier's tax invoice, or another document that gave the credit.
struct Invoice {
    id: Id,
    drawn: Date,
    /// The supply it names.
    source: Option<Id>,
}

/// A supply of the contract on a day.
struct Supply {
    id: Id,
    date: Date,
    /// With VAT: as it was made, and after the returns and the changes of the price.
    made: Amount,
    gross: Amount,
    /// The returns of the months under the rule.
    returned: Amount,
    covered: Amount,
}

impl Supply {
    /// Whether a part of the supply as it is has no tax invoice yet.
    fn has_room(&self) -> bool {
        self.gross > self.covered
    }

    /// An invoice covers the supply as it was made: one not adjusted after a return still covers
    /// the whole of it. Returns what is left of `amount` of the invoice.
    fn cover(&mut self, amount: Amount) -> Amount {
        let room = self.made.max_of(self.gross) - self.covered;
        let part = amount.min_of(room).max_of(Amount::ZERO);
        self.covered += part;
        amount - part
    }

    fn excess(&self) -> Amount {
        (self.covered - self.gross)
            .max_of(Amount::ZERO)
            .min_of(self.returned)
    }
}

/// The supplies of a contract with a decrease beside a supply or a prepayment without a tax
/// invoice, and the documents of its credit.
pub(super) struct Supplies {
    /// The last day of the former rule ([`LINE_15_BY_SUPPLIES`]).
    pub(super) former: Option<Date>,
    /// The end of the last month that needs them; the later documents are not read.
    until: Date,
    /// `(the document, its day, the change of the supply)`.
    made: Vec<(Id, Date, Amount)>,
    returned: Vec<Returned>,
    /// The refunds of prepayments that lowered the first event, with their documents.
    refunded: Vec<(Date, Id, Amount)>,
    /// `(the day, the prepayment left at its end)`.
    prepaid: Vec<(Date, Amount)>,
    invoices: Vec<Invoice>,
    /// The changes of the credit: `(the day, the place in the invoices, with VAT)`.
    credit: Vec<(Date, usize, Amount)>,
}

impl Supplies {
    /// Reads the documents of a contract; `None` when the first event of the contract alone gives
    /// line 15 of each month with a decrease ([`hides_return`]).
    /// `price_former` — the last day of the former rule on a decrease of the price.
    pub(super) fn load(
        ctx: &dyn PostingReads,
        org: &Id,
        steps: &[Step],
        registered: &[Registered],
        price_former: Option<Date>,
    ) -> Result<Option<Self>> {
        let mut ends: Vec<Date> = steps
            .iter()
            .filter(|s| is_decrease(s, price_former))
            .map(|s| Period::of(s.group.moment.date).last_day())
            .collect();
        ends.dedup();
        ends.retain(|end| hides_return(steps, registered, *end));
        let (Some(first), Some(last)) = (ends.first(), ends.last()) else {
            return Ok(None);
        };
        // The invoice of the returned goods may come later ([`Self::late`]).
        let until = registered
            .iter()
            .filter(|r| r.date > *first && r.gross.is_positive())
            .map(|r| Period::of(r.date).last_day())
            .fold(*last, Date::max);
        let mut out = Supplies {
            former: fixed_through(ctx, org, &LINE_15_BY_SUPPLIES)?,
            until,
            made: made(steps),
            returned: Vec::new(),
            refunded: Vec::new(),
            prepaid: steps
                .iter()
                .map(|s| (s.group.moment.date, s.payments - s.shipments))
                .collect(),
            invoices: Vec::new(),
            credit: Vec::new(),
        };
        out.add_decreases(ctx, steps, price_former)?;
        out.add_credit(ctx, registered)?;
        Ok(Some(out))
    }

    fn add_decreases(
        &mut self,
        ctx: &dyn PostingReads,
        steps: &[Step],
        price_former: Option<Date>,
    ) -> Result<()> {
        let falls: Vec<&Step> = steps
            .iter()
            .filter(|s| s.group.moment.date <= self.until && s.delta().is_negative())
            .collect();
        for (step, fall) in falls.iter().zip(moves_of(steps, &falls)) {
            let counted = is_decrease(step, price_former);
            let mut money = fall.gross;
            for (id, gross) in fall.returns {
                money -= gross;
                self.returned.push(Returned {
                    on: fall.date,
                    by: fall.recorder,
                    of: match ctx.document_opt(&id)? {
                        Some(doc) => returned_purchases(&doc)?,
                        None => Vec::new(),
                    },
                    gross,
                    counted,
                });
            }
            if counted && money.is_positive() {
                self.refunded.push((fall.date, fall.recorder, money));
            }
        }
        Ok(())
    }

    fn add_credit(&mut self, ctx: &dyn PostingReads, registered: &[Registered]) -> Result<()> {
        // The place of the invoice of each document, which may have several movements.
        let mut places: BTreeMap<Id, usize> = BTreeMap::new();
        let until = self.until;
        for r in registered.iter().filter(|r| r.date <= until) {
            let at = match places.get(&r.recorder) {
                Some(at) => *at,
                None => {
                    let invoice = self.invoice_of(ctx, r)?;
                    let at = self.place_of(invoice, r.date);
                    places.insert(r.recorder, at);
                    at
                }
            };
            self.credit.push((r.date, at, r.gross));
        }
        Ok(())
    }

    fn place_of(&mut self, invoice: Id, date: Date) -> usize {
        if let Some(at) = self.invoices.iter().position(|i| i.id == invoice) {
            return at;
        }
        self.invoices.push(Invoice {
            id: invoice,
            drawn: date,
            source: None,
        });
        self.invoices.len() - 1
    }

    /// The invoice whose credit the document of `r` gave or changed: an adjustment is of the
    /// invoice it corrects.
    fn invoice_of(&mut self, ctx: &dyn PostingReads, r: &Registered) -> Result<Id> {
        let Some(doc) = ctx.document_opt(&r.recorder)? else {
            return Ok(r.recorder);
        };
        if doc.doc_type == INCOMING_ADJUSTMENT {
            let of = doc
                .header
                .read_req(IncomingTaxAdjustmentHeader::F.tax_invoice)?;
            return Ok(of.id());
        }
        let invoice = Invoice {
            id: doc.id,
            drawn: drawn_on(&doc)?,
            source: purchase_id_of(&doc).or(doc.based_on),
        };
        match self.invoices.iter_mut().find(|i| i.id == doc.id) {
            Some(known) => *known = invoice,
            None => self.invoices.push(invoice),
        }
        Ok(doc.id)
    }

    /// The credit above the supplies at the end of `day` that the returns and the refunds dated
    /// after `former` made; zero when the first event of the contract gives the whole of line 15.
    pub(super) fn excess(&self, day: Date, former: Option<Date>) -> Amount {
        if day > self.until {
            return Amount::ZERO;
        }
        let counts = |on: Date| former.is_none_or(|last| on > last);
        self.above(day, &counts)
            .iter()
            .map(|(_, gross)| *gross)
            .sum()
    }

    /// The part of [`Self::excess`] at the end of `day` that the invoices registered after `before`
    /// gave for goods and prepayments returned by `before`, and the documents of those returns: they
    /// had no credit to reduce when they were made.
    pub(super) fn late(&self, before: Date, day: Date) -> (Amount, Vec<Id>) {
        let returned = |on: Date| on <= before;
        let was = self.above(before, &returned);
        // An invoice on a prepayment names no supply: one drawn up later is not of the refund.
        let fresh: Amount = self
            .credit
            .iter()
            .filter(|(on, at, _)| *on > before && *on <= day && self.invoices[*at].drawn <= before)
            .map(|(_, _, gross)| gross.max_of(Amount::ZERO))
            .sum();

        let mut out = Amount::ZERO;
        let mut by = Vec::new();
        for (supply, now) in self.above(day, &returned) {
            let mut grown = match was.iter().find(|(s, _)| *s == supply) {
                Some((_, was)) => now - *was,
                None => now,
            };
            if supply.is_none() {
                grown = grown.min_of(fresh);
            }
            if !grown.is_positive() {
                continue;
            }
            out += grown;
            match supply {
                Some(id) => by.extend(
                    self.returned
                        .iter()
                        .filter(|r| returned(r.on) && r.of.contains(&id))
                        .map(|r| r.by),
                ),
                None => by.extend(
                    self.refunded
                        .iter()
                        .filter(|(on, _, _)| returned(*on))
                        .map(|(_, by, _)| *by),
                ),
            }
        }
        (out, by)
    }

    /// The credit above each supply at the end of `day` and, with `None`, above the prepayments, at
    /// most by the returns and the refunds of the days that `counts` takes.
    fn above(&self, day: Date, counts: &dyn Fn(Date) -> bool) -> Vec<(Option<Id>, Amount)> {
        let mut supplies = self.supplies_on(day);
        for r in self.returned.iter().filter(|r| r.on <= day) {
            if let Some(s) = supplies.iter_mut().find(|s| r.of.contains(&s.id)) {
                s.gross -= r.gross;
                if r.counted && counts(r.on) {
                    s.returned += r.gross;
                }
            }
        }
        let spare = self.cover(&mut supplies, day);
        let refunded: Amount = self
            .refunded
            .iter()
            .filter(|(on, _, _)| *on <= day && counts(*on))
            .map(|(_, _, gross)| *gross)
            .sum();
        let advances = (spare - self.prepaid_on(day)).max_of(Amount::ZERO);

        supplies
            .iter()
            .map(|s| (Some(s.id), s.excess()))
            .chain([(None, advances.min_of(refunded))])
            .collect()
    }

    fn supplies_on(&self, day: Date) -> Vec<Supply> {
        let mut out: Vec<Supply> = Vec::new();
        for (id, date, gross) in self.made.iter().filter(|(_, date, _)| *date <= day) {
            match out.iter_mut().find(|s| s.id == *id) {
                Some(s) => {
                    s.made += *gross;
                    s.gross += *gross;
                }
                None => out.push(Supply {
                    id: *id,
                    date: *date,
                    made: *gross,
                    gross: *gross,
                    returned: Amount::ZERO,
                    covered: Amount::ZERO,
                }),
            }
        }
        out
    }

    /// The prepayment left at the end of `day`.
    fn prepaid_on(&self, day: Date) -> Amount {
        match self.prepaid.iter().rev().find(|(date, _)| *date <= day) {
            Some((_, left)) => left.max_of(Amount::ZERO),
            None => Amount::ZERO,
        }
    }

    /// Covers the supplies with the invoices as they are on `day`: first each with those that name
    /// it, then with the rest. Returns what no supply takes: the invoices of prepayments.
    fn cover(&self, supplies: &mut [Supply], day: Date) -> Amount {
        let mut left: Vec<(usize, Amount)> = Vec::new();
        for (_, at, gross) in self.credit.iter().filter(|(on, _, _)| *on <= day) {
            match left.iter_mut().find(|(i, _)| i == at) {
                Some((_, sum)) => *sum += *gross,
                None => left.push((*at, *gross)),
            }
        }
        left.sort_by_key(|(at, _)| self.invoices[*at].drawn);
        for (at, amount) in &mut left {
            let of = self.invoices[*at].source;
            if let Some(s) = supplies.iter_mut().find(|s| Some(s.id) == of) {
                *amount = s.cover(*amount);
            }
        }
        for (at, amount) in &mut left {
            let drawn = self.invoices[*at].drawn;
            while amount.is_positive()
                && let Some(i) = self.next_supply(supplies, drawn)
            {
                *amount = supplies[i].cover(*amount);
            }
        }
        left.iter()
            .map(|(_, amount)| amount.max_of(Amount::ZERO))
            .sum()
    }

    /// The supply that an invoice drawn up on `drawn` covers next.
    fn next_supply(&self, supplies: &[Supply], drawn: Date) -> Option<usize> {
        let find =
            |of: &dyn Fn(Date) -> bool| supplies.iter().position(|s| of(s.date) && s.has_room());
        if let Some(i) = find(&|date| date == drawn) {
            return Some(i);
        }
        let later = find(&|date| date > drawn);
        if self.prepaid_on(drawn).is_positive() {
            return later;
        }
        supplies
            .iter()
            .rposition(|s| s.date < drawn && s.has_room())
            .or(later)
    }
}

/// The supplies the documents of a contract made, in the order of the books. An increase of the
/// price is of the supply it changes.
fn made(steps: &[Step]) -> Vec<(Id, Date, Amount)> {
    steps
        .iter()
        .filter(|s| !s.released)
        .flat_map(|s| &s.group.events)
        .filter(|e| e.kind == EventKind::Shipment)
        .map(|e| {
            let supply = match e.adjusts {
                Some(raised) => raised,
                None => e.recorder,
            };
            (supply, e.moment.date, e.gross)
        })
        .collect()
}

/// The registered credit above the first event of the contract through `day`.
pub(super) fn excess_credit(steps: &[Step], registered: &[Registered], day: Date) -> Amount {
    let cover = match steps.iter().rev().find(|s| s.group.moment.date <= day) {
        Some(step) => step.after,
        None => Amount::ZERO,
    };
    let credit: Amount = registered
        .iter()
        .filter(|r| r.date <= day)
        .map(|r| r.gross)
        .sum();
    (credit - cover).max_of(Amount::ZERO)
}

/// Whether a supply or a prepayment without a tax invoice may hide a return through `day`: the
/// credit above the first event of the contract is less than the returns without an adjustment.
fn hides_return(steps: &[Step], registered: &[Registered], day: Date) -> bool {
    without_invoice(steps, registered, day).is_positive()
        && excess_credit(steps, registered, day) < without_adjustment(steps, registered, day)
}

/// The decreases of the first event through `day`, except those with a registered adjustment of the
/// same sum.
fn without_adjustment(steps: &[Step], registered: &[Registered], day: Date) -> Amount {
    let mut adjusted: BTreeMap<Id, Amount> = BTreeMap::new();
    for r in registered.iter().filter(|r| r.decrease && r.date <= day) {
        *adjusted.entry(r.recorder).or_insert(Amount::ZERO) += r.gross.abs();
    }
    let mut adjusted: Vec<Amount> = adjusted.into_values().collect();

    let mut out = Amount::ZERO;
    for s in steps
        .iter()
        .filter(|s| s.group.moment.date <= day && s.delta().is_negative())
    {
        let fall = s.delta().abs();
        out += fall;
        if let Some(i) = adjusted.iter().position(|a| *a == fall) {
            out -= adjusted.swap_remove(i);
        }
    }
    out
}

/// The supplies and prepayments of a contract through `day` without a registered tax invoice.
fn without_invoice(steps: &[Step], registered: &[Registered], day: Date) -> Amount {
    let covered: Amount = steps
        .iter()
        .filter(|s| s.group.moment.date <= day)
        .map(|s| s.delta().max_of(Amount::ZERO))
        .sum();
    let invoiced: Amount = registered
        .iter()
        .filter(|r| r.date <= day)
        .map(|r| r.gross.max_of(Amount::ZERO))
        .sum();
    covered - invoiced
}

/// Whether the books of `org` were kept in a release with the former rule.
pub(super) fn kept_before(ctx: &dyn PostingReads, org: &Id) -> Result<bool> {
    Ok(!ctx
        .info_history(RULE_START, Some(org), &[LINE_15_BY_SUPPLIES.code])?
        .is_empty())
}
