//! The credit of goods returned before their tax invoice was registered: the month of the return
//! had nothing to reduce, and the invoice registered later gives the credit of the whole supply
//! (п. 198.6 ПКУ). The month that takes this credit reduces it by the returned part (пп. «б»
//! пп. 192.1.1 ПКУ); the law names no month for it directly (unverified).

use module_sdk_ledger::prelude::*;

use super::ReturnCredit;
use super::months::{Books, excess_credit, is_decrease, moves_of};
use crate::invoices::queries::first_event::Step;

/// The decrease of a month for the returns and the refunds of the earlier ones.
pub(super) struct Late<'a> {
    base: Amount,
    vat: Amount,
    /// The returns and the refunds.
    steps: Vec<&'a Step>,
    /// The last document that gave the credit in the month.
    invoice: Id,
    /// What line 15 of the earlier months has reduced ([`ReturnCredit::pending`]).
    pending: Vec<(Period, Amount)>,
}

impl<'a> Books<'a> {
    /// What `month` reduces for the returns of the earlier months whose invoice it registers, added
    /// to what line 15 has `reduced`, the returns of the month included. A month under the former
    /// rule reduces nothing.
    pub(super) fn late(
        &self,
        month: Period,
        reduced: &mut Vec<(Period, Amount)>,
    ) -> Option<Late<'a>> {
        let day = month.last_day();
        let supplies = self.supplies.as_ref()?;
        if self.former.is_some_and(|last| day <= last) {
            return None;
        }
        let invoice = self
            .registered
            .iter()
            .rfind(|r| month.contains(r.date) && r.gross.is_positive())?;

        let before = month.prev().last_day();
        let (late, by) = supplies.late(before, day);
        let done: Amount = reduced.iter().map(|(_, gross)| *gross).sum();
        let whole = excess_credit(self.steps, self.registered, day);
        let left = whole.max_of(supplies.excess(day, None)) - done;
        let gross = late.min_of(left);

        let steps: Vec<&Step> = self
            .steps
            .iter()
            .filter(|s| s.group.moment.date <= before && by.contains(&s.group.recorder))
            .filter(|s| is_decrease(s, self.price_former))
            .collect();
        let of: Amount = steps.iter().map(|s| s.delta().abs()).sum();
        if !gross.is_positive() || !of.is_positive() {
            return None;
        }

        let vat: Amount = steps.iter().map(|s| s.delta_vat().abs()).sum();
        let vat = Amount::new(gross.decimal() * vat.decimal() / of.decimal());
        let pending = reduced
            .iter()
            .filter(|(p, _)| *p != month)
            .copied()
            .collect();
        match reduced.last_mut().filter(|(p, _)| *p == month) {
            Some((_, own)) => *own += gross,
            None => reduced.push((month, gross)),
        }
        Some(Late {
            base: gross - vat,
            vat,
            steps,
            invoice: invoice.recorder,
            pending,
        })
    }
}

impl Late<'_> {
    /// Line 15 of the month with the decrease; `own` — of the returns of the month.
    pub(super) fn added_to(self, own: Option<ReturnCredit>, books: &Books<'_>) -> ReturnCredit {
        let mut out = own.unwrap_or_else(|| ReturnCredit {
            key: books.key,
            pending: self.pending,
            ..Default::default()
        });
        if !(out.base + out.vat).is_positive() {
            out.invoice = Some(self.invoice);
        }
        out.base += self.base;
        out.vat += self.vat;
        out.moves.splice(0..0, moves_of(books.steps, &self.steps));
        out
    }
}

impl ReturnCredit {
    /// The document the decrease is booked and shown by: the last return of the period, else the
    /// tax invoice.
    pub fn document(&self) -> Option<Id> {
        self.invoice.or(self.moves.last().map(|m| m.recorder))
    }
}
