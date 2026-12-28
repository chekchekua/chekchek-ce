//! The supplies of a contract with a supplier and the tax invoices of each: which part of the debt
//! bore the tax credit.
//!
//! A supply is a document that raised the debt to the supplier, except the money the supplier
//! returned: it opens the debt of the supplies it had been paid for. A return of the goods and a
//! change of the price change the amount of a supply; a payment does not. A registered tax invoice
//! belongs to the supply it names, otherwise to the supply of its day. What it holds above that
//! supply is of the other supplies without an invoice, the nearest earlier ones first: an invoice
//! of the month covers several (п. 201.4 ПКУ). An invoice of a day the contract ends with an advance
//! is that of the prepayment, which is paid money and no debt.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{REGISTER, SettlementKey, SettlementRecord};

use crate::invoices::documents::incoming_tax_adjustment::returned_purchases;
use crate::invoices::documents::incoming_tax_invoice::source_of;
use crate::model::sources::{PRICE_CHANGE, SUPPLIER_RETURN, is_payment, is_purchase};

/// A registered tax invoice of the supplier.
pub(super) struct Invoice {
    pub drawn: Date,
    pub doc: Document,
    /// Its amount with VAT after the adjustments.
    pub left: Amount,
}

/// A part of the supplies of the contract, with VAT: covered by a tax invoice (its place in the
/// list given to [`credits`]), or by none.
pub(super) struct Credit {
    pub left: Amount,
    pub invoice: Option<usize>,
}

/// A supply of the contract.
struct Supply {
    id: Id,
    date: Date,
    /// Its amount with VAT when it was made.
    made: Amount,
    /// The same after the returns and the changes of the price.
    gross: Amount,
    /// The parts that the tax invoices cover.
    covered: Vec<(usize, Amount)>,
}

impl Supply {
    /// The part without a tax invoice yet, of the supply as it is or as it was made: an invoice
    /// not adjusted after a return still covers the whole of its supply.
    fn room(&self, of: Amount) -> Amount {
        let covered: Amount = self.covered.iter().map(|(_, part)| *part).sum();
        (of - covered).max_of(Amount::ZERO)
    }

    fn has_room(&self) -> bool {
        self.room(self.gross).is_positive()
    }

    /// The invoice `at` covers the supply; returns what is left of `amount` of the invoice.
    fn cover(&mut self, at: usize, amount: Amount) -> Amount {
        let part = amount.min_of(self.room(self.made.max_of(self.gross)));
        if part.is_positive() {
            self.covered.push((at, part));
        }
        amount - part
    }

    /// The parts of the supply: first the one without a tax invoice (of a supply taken against a
    /// prepayment it is the prepaid one), then the invoices.
    fn credits(self) -> Vec<Credit> {
        let mut rest = self.gross.max_of(Amount::ZERO);
        let mut out = Vec::new();
        for (at, part) in self.covered {
            let left = part.min_of(rest);
            rest -= left;
            out.push(Credit {
                left,
                invoice: Some(at),
            });
        }
        out.insert(
            0,
            Credit {
                left: rest,
                invoice: None,
            },
        );
        out
    }
}

/// The settlements of the contract with the supplier before the write-off.
struct Settled {
    /// The supplies, the oldest first.
    supplies: Vec<Supply>,
    /// Every change of the debt, in the order of the books.
    changes: Vec<(Date, Amount)>,
}

impl Settled {
    fn load(
        ctx: &dyn PostingReads,
        org: &Id,
        settled: SettlementKey,
        before: Moment,
    ) -> Result<Self> {
        let f = SettlementRecord::F;
        let key = RegKey::of(settled.counterparty)
            .eq(f.contract.name(), settled.contract)
            .eq(f.side.name(), settled.side.code());
        let mut changes = Vec::new();
        let mut by_document: Vec<(Id, Date, Amount)> = Vec::new();
        for m in ctx.key_movements(REGISTER, org, &key, None, Some(MomentBound::Before(before)))? {
            // A revaluation of a debt in a currency changes the hryvnias only and is no supply.
            if m.row.amount(f.cur_amount.name())?.is_zero() {
                continue;
            }
            let amount = m.row.amount(f.amount.name())?;
            let change = if m.sign < 0 { -amount } else { amount };
            changes.push((m.moment.date, change));
            match by_document
                .iter_mut()
                .find(|(id, _, _)| *id == m.recorder_id)
            {
                Some((_, _, sum)) => *sum += change,
                None => by_document.push((m.recorder_id, m.moment.date, change)),
            }
        }
        let mut out = Settled {
            supplies: Vec::new(),
            changes,
        };
        out.add_supplies(ctx, by_document)?;
        Ok(out)
    }

    /// Tells the supplies among the documents that changed the debt from the payments; a return and
    /// a change of the price belong to the supply they correct.
    fn add_supplies(
        &mut self,
        ctx: &dyn PostingReads,
        by_document: Vec<(Id, Date, Amount)>,
    ) -> Result<()> {
        for (id, date, change) in by_document {
            let doc = ctx.document_opt(&id)?;
            if let Some(supply) = self.corrected_by(ctx, doc.as_ref())? {
                supply.gross += change;
                continue;
            }
            let money = doc.is_some_and(|d| {
                is_payment(ctx.app(), &d.doc_type) && !is_purchase(ctx.app(), &d.doc_type)
            });
            if change.is_positive() && !money {
                self.supplies.push(Supply {
                    id,
                    date,
                    made: change,
                    gross: change,
                    covered: Vec::new(),
                });
            }
        }
        Ok(())
    }

    /// The supply whose goods the document returns or whose price it changes.
    fn corrected_by(
        &mut self,
        ctx: &dyn PostingReads,
        doc: Option<&Document>,
    ) -> Result<Option<&mut Supply>> {
        let Some(doc) = doc else {
            return Ok(None);
        };
        let corrects = [SUPPLIER_RETURN, PRICE_CHANGE]
            .into_iter()
            .any(|cap| ctx.app().document_has(&doc.doc_type, cap));
        if !corrects {
            return Ok(None);
        }
        let of = returned_purchases(doc)?;
        Ok(self.supplies.iter_mut().find(|s| of.contains(&s.id)))
    }

    /// The contract ends the day `drawn` with an advance.
    fn prepaid_on(&self, drawn: Date) -> bool {
        let balance: Amount = self
            .changes
            .iter()
            .filter(|(date, _)| *date <= drawn)
            .map(|(_, change)| *change)
            .sum();
        balance.is_negative()
    }

    /// The supply that an invoice drawn up on `drawn` covers next: of its day, the nearest earlier
    /// one, the nearest later one.
    fn next_supply(&self, drawn: Date) -> Option<usize> {
        let open = |s: &Supply| s.has_room();
        if let Some(i) = self
            .supplies
            .iter()
            .position(|s| s.date == drawn && open(s))
        {
            return Some(i);
        }
        if self.prepaid_on(drawn) {
            return None;
        }
        self.supplies
            .iter()
            .rposition(|s| s.date < drawn && open(s))
            .or_else(|| self.supplies.iter().position(|s| s.date > drawn && open(s)))
    }
}

/// The parts of the supplies of the contract before the write-off, the oldest first, each with its
/// tax invoice of `invoices` (sorted by their days).
pub(super) fn credits(
    ctx: &dyn PostingReads,
    org: &Id,
    contract: SettlementKey,
    before: Moment,
    invoices: &[Invoice],
) -> Result<Vec<Credit>> {
    let mut settled = Settled::load(ctx, org, contract, before)?;
    let mut left: Vec<Amount> = invoices.iter().map(|i| i.left).collect();
    let mut unnamed = Vec::new();
    for (at, invoice) in invoices.iter().enumerate() {
        let named = source_of(ctx, &invoice.doc)?
            .and_then(|s| settled.supplies.iter_mut().find(|x| x.id == s.id));
        match named {
            Some(supply) => left[at] = supply.cover(at, left[at]),
            None => unnamed.push(at),
        }
    }
    // First every invoice covers its own supply, then what they hold above goes to the others.
    for at in unnamed {
        if let Some(i) = settled.next_supply(invoices[at].drawn) {
            left[at] = settled.supplies[i].cover(at, left[at]);
        }
    }
    for (at, invoice) in invoices.iter().enumerate() {
        while left[at].is_positive() {
            let Some(i) = settled.next_supply(invoice.drawn) else {
                break;
            };
            left[at] = settled.supplies[i].cover(at, left[at]);
        }
    }
    Ok(settled
        .supplies
        .into_iter()
        .flat_map(Supply::credits)
        .collect())
}
