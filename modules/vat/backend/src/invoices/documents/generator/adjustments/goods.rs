//! Which tax invoices a decrease of goods or services takes: an adjustment corrects the rows of the
//! tax invoice (п. 192.1 ПКУ, Порядок № 1307 п. 21–23), so every row of the decrease goes to an
//! invoice that has these goods at the same rate and still holds the quantity. A day of a shop may
//! have an invoice of the taxed goods and one of the exempt (п. 17), and so may one sale.
//!
//! What no invoice holds is not adjusted: the run names the goods ([`Unplaced`]).

use chrono::NaiveDate;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::super::templates::Template;
use crate::domain::rows::tolerance;
use crate::invoices::documents::rows::{InvoiceQty, InvoiceRow, row_amount, row_qty, row_vat};
use crate::invoices::documents::tax_adjustment::groups::current_lines_without;

/// A current row of a tax invoice (after its adjustments).
struct Line {
    item: Option<Id>,
    rate: String,
    qty: Exact,
    /// Its amount with VAT.
    gross: Amount,
}

/// What the rows of a tax invoice still hold.
pub(super) struct Goods(Vec<Line>);

/// A part of a row of the decrease that no tax invoice holds.
pub(super) struct Unplaced {
    pub(super) template: Template,
    pub(super) gross: Amount,
}

/// What is left of a row of the decrease.
pub(super) struct Wanted {
    template: Template,
    qty: Exact,
    gross: Amount,
    by: TakeBy,
}

/// What the decrease takes of the rows of a tax invoice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TakeBy {
    /// The goods returned: the quantity with its amount.
    Goods,
    /// The goods returned under a contract in a foreign currency. The return is booked at the rate
    /// of its day and the invoice states the prices at its own, so only the quantities compare.
    Quantity,
    /// A change of the price: the amount of the invoice row, not its quantity.
    Price,
}

impl Goods {
    /// The rows of `invoice` as if its adjustments `without` did not exist.
    pub(super) fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        invoice: &Document,
        without: &[Id],
    ) -> Result<Goods> {
        let f = InvoiceRow::F;
        let rows = current_lines_without(ctx, invoice, without)?;
        let mut lines = Vec::new();
        for row in &rows {
            let Some(rate) = row.read(f.vat_rate)? else {
                continue;
            };
            lines.push(Line {
                item: row.read(f.item)?.map(|item| item.id()),
                rate: rate.code().to_string(),
                qty: Exact::new(row_qty(row)?.value()),
                gross: row_amount(row)? + row_vat(row)?,
            });
        }
        Ok(Goods(lines))
    }
}

impl Line {
    /// The row states these goods at this rate. An invoice of an advance may state its goods without
    /// the nomenclature: such a row holds any goods of the rate.
    fn holds(&self, template: &Template) -> bool {
        self.rate == template.rate
            && self.gross.is_positive()
            && (self.item.is_none() || self.item == template.item)
    }
}

impl Wanted {
    /// The row `template` of the decrease that lowers the first event by `gross`; `share` is the part
    /// of the document that lowers it.
    pub(super) fn new(template: Template, gross: Amount, share: Exact, by: TakeBy) -> Wanted {
        Wanted {
            qty: Exact::new(template.qty.decimal() * share.decimal()),
            template,
            gross,
            by,
        }
    }

    pub(super) fn day(&self) -> Option<NaiveDate> {
        self.template.day
    }

    pub(super) fn is_done(&self) -> bool {
        !self.gross.is_positive()
    }

    /// Takes the row from the rows of an invoice within `open`, its amount with VAT not yet
    /// adjusted. Returns the rows of the adjustment.
    pub(super) fn take(&mut self, goods: &mut Goods, open: Amount) -> Vec<Template> {
        let mut open = open;
        let mut out = Vec::new();
        for line in &mut goods.0 {
            if self.is_done() || !open.is_positive() {
                break;
            }
            if !line.holds(&self.template) {
                continue;
            }
            let (gross, qty, counted) = self.part_of(line, open);
            if !gross.is_positive() {
                continue;
            }
            line.gross = (line.gross - gross).max_of(Amount::ZERO);
            if self.by != TakeBy::Price && line.qty > Exact::ZERO {
                line.qty = (line.qty - qty).max_of(Exact::ZERO);
                if line.qty == Exact::ZERO {
                    // A row returned in full holds nothing, whatever kopecks of it are left.
                    line.gross = Amount::ZERO;
                }
            }
            self.gross -= gross;
            self.qty = Exact::new(self.qty.decimal() - qty.decimal());
            open -= gross;
            if self.by == TakeBy::Quantity && counted && self.qty == Exact::ZERO {
                self.gross = Amount::ZERO;
            }
            out.push(self.taken(gross, qty, counted));
        }
        out
    }

    /// The row of the adjustment for the part taken. A quantity that is not `counted` (a share of the
    /// amount) is stated as the part of the row, at the price of the row. So is the rest after such a
    /// share when it has more decimals than графа 7 takes: 1 − 100,00 / 300,00.
    fn taken(&self, gross: Amount, qty: Exact, counted: bool) -> Template {
        let mut out = self.template.clone();
        out.weight = Exact::from(gross);
        if counted && InvoiceQty::of(qty.decimal()).fits_the_form() {
            out.qty = qty;
        } else if out.qty > Exact::ZERO {
            out.part = Some(Exact::new(qty.decimal() / out.qty.decimal()));
        }
        out
    }

    /// The amount and the quantity that `line` takes: up to its quantity and its amount, within
    /// `open`; whether the quantity is one of the rows, not a share by the amount.
    fn part_of(&self, line: &Line, open: Amount) -> (Amount, Exact, bool) {
        let counted = self.by != TakeBy::Price && self.qty > Exact::ZERO && line.qty > Exact::ZERO;
        let held = self.held(line, open);
        if counted && line.qty < self.qty {
            let share = line.qty.decimal() / self.qty.decimal();
            let gross = Exact::new(self.gross.decimal() * share).round(Rounding::Kopeck);
            if gross <= held || self.by == TakeBy::Quantity {
                return (gross.min_of(open), line.qty, true);
            }
        }
        if counted && self.by == TakeBy::Quantity {
            return (self.gross.min_of(open), self.qty, true);
        }
        if self.gross <= held {
            return (self.gross, self.qty, true);
        }
        let share = held.decimal() / self.gross.decimal();
        (held, Exact::new(self.qty.decimal() * share), false)
    }

    /// The amount that `line` may lose within `open`. A return dearer than the row takes the amount
    /// of the row and no more, or it would take the amount of the other goods of the invoice; a
    /// kopeck above it is the rounding of the parts of the row.
    fn held(&self, line: &Line, open: Amount) -> Amount {
        if self.by != TakeBy::Price && self.gross <= line.gross + tolerance() {
            open
        } else {
            open.min_of(line.gross)
        }
    }

    pub(super) fn left(self) -> Option<Unplaced> {
        (!self.is_done()).then_some(Unplaced {
            template: self.template,
            gross: self.gross,
        })
    }
}
