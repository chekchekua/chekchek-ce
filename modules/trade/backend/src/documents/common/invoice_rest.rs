//! What is left of an invoice for the next document entered «на підставі» of it: the rows of the
//! invoice without the quantities that the posted documents of the same invoice have taken (a sale
//! of «Рахунок покупцю», a purchase of «Рахунок постачальника»).

use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};

use super::{LineDraft, VatMode, lines_from, vat_forced_none};
use crate::documents::model::{GoodsRow, LineFields};

/// The «Ціни» and the rates that the next document has from the invoice.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InvoiceVat {
    /// As the invoice says.
    Taken,
    /// The invoice singled out no VAT only because the seller (or the organization) was registered
    /// as a VAT payer after it: the price stands and includes the VAT of the item (ЦКУ ст. 632
    /// ч. 2, п. 188.1 ПКУ), as in the advance for the same invoice.
    OfTheItems,
}

impl InvoiceVat {
    /// `doc` already has the counterparty of `invoice`.
    pub(crate) fn of(
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        invoice: &Document,
        doc: &Document,
    ) -> Result<Self> {
        Ok(
            if vat_forced_none(ctx, invoice)? && !vat_forced_none(ctx, doc)? {
                Self::OfTheItems
            } else {
                Self::Taken
            },
        )
    }

    pub(crate) fn mode(self, invoiced: Option<VatMode>) -> Option<VatMode> {
        match self {
            Self::Taken => invoiced,
            Self::OfTheItems => Some(VatMode::Included),
        }
    }

    pub(crate) fn rows(self, mut rows: Vec<Row>) -> Vec<Row> {
        if self == Self::OfTheItems {
            for row in &mut rows {
                row.unset(LineFields::F.vat_rate);
            }
        }
        rows
    }
}

/// What a document of the invoice took: a row's item, price and quantity.
struct Took {
    item: Ref<Item>,
    price: Option<Price>,
    qty: Qty,
}

/// The rows of a table of the invoice for the next document, each with the quantity that `docs`
/// have not taken. A document takes the row of the invoice with its item and price first (an
/// invoice may offer one item at two prices), then the other rows of that item: the price may have
/// been agreed anew.
pub(crate) fn not_taken<R: LineDraft>(
    invoiced: &[R],
    docs: &[&Document],
    table: &str,
) -> Result<Vec<Row>> {
    let l = LineFields::F;
    let mut taken = Vec::new();
    for row in docs.iter().flat_map(|d| d.rows(table)) {
        if let (Some(item), Some(qty)) = (row.read(GoodsRow::F.item)?, row.read(l.qty)?) {
            let price = row.read(l.price)?;
            taken.push(Took { item, price, qty });
        }
    }

    let mut left: Vec<Option<Qty>> = invoiced.iter().map(|r| r.line().qty).collect();
    for same_price in [true, false] {
        for took in &mut taken {
            for (row, left) in invoiced.iter().zip(&mut left) {
                let matches = row.item() == Some(took.item)
                    && (!same_price || row.line().price == took.price);
                if matches && let Some(rest) = left {
                    let part = rest.min_of(took.qty);
                    *rest -= part;
                    took.qty -= part;
                }
            }
        }
    }

    let mut rows = Vec::new();
    for (mut row, left) in lines_from(invoiced).into_iter().zip(left) {
        // A row without a quantity is one the accountant has not filled: it goes on as it is.
        if left.is_none_or(Qty::is_positive) {
            row.write_opt(l.qty, left);
            rows.push(row);
        }
    }
    Ok(rows)
}
