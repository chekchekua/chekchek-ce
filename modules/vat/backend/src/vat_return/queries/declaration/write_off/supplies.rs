//! The supplies of a contract with a supplier and the tax invoices of each: which part of the debt
//! bore the tax credit.
//!
//! A supply is a document that raised the debt to the supplier. A return of its goods and a change
//! of its price change its amount; a payment does not. A registered tax invoice belongs to the
//! supply it names, otherwise to the supply of its day; an invoice of a day the contract ends with an
//! advance is that of the prepayment, which is paid money and no debt.

use engine::prelude::*;
use engine::settlements::{REGISTER, SettlementRecord, Side};

use crate::invoices::documents::incoming_tax_adjustment::returned_purchases;
use crate::invoices::documents::incoming_tax_invoice::source_of;
use crate::model::sources::{PRICE_CHANGE, SUPPLIER_RETURN};

/// A registered tax invoice of the supplier.
pub(super) struct Invoice {
    pub drawn: Date,
    pub doc: Document,
    /// Its amount with VAT after the adjustments.
    pub left: Amount,
}

/// A part of the supplies of the contract, with VAT: covered by a tax invoice, or by none.
pub(super) struct Credit {
    pub left: Amount,
    pub invoice: Option<Document>,
}

/// A supply of the contract.
struct Supply {
    id: Id,
    date: Date,
    /// Its amount with VAT after the returns and the changes of the price.
    gross: Amount,
    invoices: Vec<Invoice>,
}

impl Supply {
    /// Whether a part of the supply has no tax invoice yet.
    fn has_room(&self) -> bool {
        self.invoices.iter().map(|i| i.left).sum::<Amount>() < self.gross
    }

    /// The parts of the supply: first the one without a tax invoice (of a supply taken against a
    /// prepayment it is the prepaid one), then the invoices.
    fn credits(self) -> Vec<Credit> {
        let mut rest = self.gross.max_of(Amount::ZERO);
        let mut out = Vec::new();
        for i in self.invoices {
            let left = i.left.min_of(rest);
            rest -= left;
            out.push(Credit {
                left,
                invoice: Some(i.doc),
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
        (counterparty, contract): (Id, Id),
        before: Moment,
    ) -> Result<Self> {
        let f = SettlementRecord::F;
        let key = RegKey::of(counterparty)
            .eq(f.contract.name(), contract)
            .eq(f.side.name(), Side::Supplier.code());
        let mut out = Settled {
            supplies: Vec::new(),
            changes: Vec::new(),
        };
        let mut by_document: Vec<(Id, Date, Amount)> = Vec::new();
        for m in ctx.key_movements(REGISTER, org, &key, None, Some(MomentBound::Before(before)))? {
            // A revaluation of a debt in a currency changes the hryvnias only and is no supply.
            if m.row.amount(f.cur_amount.name())?.is_zero() {
                continue;
            }
            let amount = m.row.amount(f.amount.name())?;
            let change = if m.sign < 0 { -amount } else { amount };
            out.changes.push((m.moment.date, change));
            match by_document
                .iter_mut()
                .find(|(id, _, _)| *id == m.recorder_id)
            {
                Some((_, _, sum)) => *sum += change,
                None => by_document.push((m.recorder_id, m.moment.date, change)),
            }
        }
        for (id, date, change) in by_document {
            match out.corrected_by(ctx, &id)? {
                Some(supply) => supply.gross += change,
                None if change.is_positive() => out.supplies.push(Supply {
                    id,
                    date,
                    gross: change,
                    invoices: Vec::new(),
                }),
                None => {}
            }
        }
        Ok(out)
    }

    /// The supply whose goods the document returns or whose price it changes.
    fn corrected_by(&mut self, ctx: &dyn PostingReads, id: &Id) -> Result<Option<&mut Supply>> {
        let Some(doc) = ctx.document_opt(id)? else {
            return Ok(None);
        };
        let corrects = [SUPPLIER_RETURN, PRICE_CHANGE]
            .into_iter()
            .any(|cap| ctx.app().document_has(&doc.doc_type, cap));
        if !corrects {
            return Ok(None);
        }
        let of = returned_purchases(&doc)?;
        Ok(self.supplies.iter_mut().find(|s| of.contains(&s.id)))
    }

    /// The supply of an invoice that names none.
    fn supply_of_day(&self, drawn: Date) -> Option<usize> {
        let open = |s: &Supply| s.has_room();
        if let Some(i) = self
            .supplies
            .iter()
            .position(|s| s.date == drawn && open(s))
        {
            return Some(i);
        }
        let balance: Amount = self
            .changes
            .iter()
            .filter(|(date, _)| *date <= drawn)
            .map(|(_, change)| *change)
            .sum();
        if balance.is_negative() {
            return None;
        }
        self.supplies
            .iter()
            .rposition(|s| s.date < drawn && open(s))
            .or_else(|| self.supplies.iter().position(|s| s.date > drawn && open(s)))
    }
}

/// The parts of the supplies of `contract` (the counterparty and the contract) before the write-off, the oldest first, each with its
/// tax invoice of `invoices` (sorted by their days).
pub(super) fn credits(
    ctx: &dyn PostingReads,
    org: &Id,
    contract: (Id, Id),
    before: Moment,
    invoices: Vec<Invoice>,
) -> Result<Vec<Credit>> {
    let mut settled = Settled::load(ctx, org, contract, before)?;
    let mut unnamed = Vec::new();
    for invoice in invoices {
        let named = source_of(ctx, &invoice.doc)?
            .and_then(|s| settled.supplies.iter_mut().find(|x| x.id == s.id));
        match named {
            Some(supply) => supply.invoices.push(invoice),
            None => unnamed.push(invoice),
        }
    }
    for invoice in unnamed {
        if let Some(i) = settled.supply_of_day(invoice.drawn) {
            settled.supplies[i].invoices.push(invoice);
        }
    }
    Ok(settled
        .supplies
        .into_iter()
        .flat_map(Supply::credits)
        .collect())
}
