//! Groups of correction of an adjustment calculation (п. 23 Порядку заповнення ПН, наказ Мінфіну
//! від 31.12.2015 № 1307; added by наказ № 763 від 17.09.2018, amended by наказ № 131 від
//! 01.03.2021):
//!
//! > «показники рядка податкової накладної, що коригується, зазначаються із знаком «-» окремо в
//! > кожній графі; додається(ються) новий(і) рядок(ки) з виправленими показниками (за потреби),
//! > якому(им) присвоюється новий черговий порядковий номер, що не зазначався в податковій
//! > накладній; рядку … із знаком «-», та новому(им) рядку(ам) … присвоюється однаковий порядковий
//! > номер групи коригування … та наводиться однакова причина коригування».
//!
//! A row of the `vat.tax_adjustment` document keeps the **change** (`qty`, `price`, `amount`,
//! `vat`, by which the liabilities change; totals, postings and the open amount of the invoice rest
//! on it). Its group is derived from the **current state** of the tax invoice: the rows of the
//! invoice (numbered from 1) after the groups of the earlier adjustments of the same invoice, so a
//! later adjustment corrects the new row that an earlier one added. The group is
//! * the row being corrected, with a «−» (`qtyBefore`, `priceBefore`, `amountBefore`, `vatBefore`,
//!   number `invoiceLine`);
//! * the new row with the corrected indicators (`newLine`, `qtyAfter`, `priceAfter`, `amountAfter`,
//!   `vatAfter`), absent when nothing is left (a return of the whole row, a refund of the whole
//!   advance).
//!
//! Example: the tax invoice has buckwheat, 2 000 kg × 40,00 = 80 000,00 / 16 000,00; the price
//! becomes 38,00, code 101: row 1 has гр. 9 −40,00, гр. 10 2 000, −80 000,00 / −16 000,00; new row
//! 2 has гр. 9 38,00, гр. 10 2 000, 76 000,00 / 15 200,00; the total is −4 000,00 / −800,00.
//!
//! A row that cannot correct the current row it names (no such row, a decrease larger than the row
//! holds, a change of the quantity at another price) becomes a new row in an increase (a new
//! nomenclature, a supply at another price) or the signed change in a decrease («difference» row,
//! with a warning).

use module_sdk_ledger::kernel::{GrossAmount, NetAmount};
use module_sdk_ledger::meta::derived::is_kept;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldId, FieldName, TypedRow};

use super::model::TaxAdjustmentHeader;
use crate::invoices::documents::TAX_ADJUSTMENT;
use crate::invoices::documents::rows::{
    self as doc_rows, AdjustmentRow, InvoicePrice, InvoiceQty, InvoiceRow, QTY_MAX_SCALE, ROWS,
    TaxInvoiceLine, row_qty,
};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::regforms::unit_of;
use crate::invoices::registers::erpn;
use crate::model::codes::{AdjustmentKind, RowReason};
use module_sdk_ledger::typed::LineRef;

/// The fields of a row of goods (a current row of the invoice, the change of an adjustment).
const R: <InvoiceRow as module_sdk_ledger::typed::FieldSet>::Ids = InvoiceRow::F;
/// The fields of a row of an adjustment.
const A: <AdjustmentRow as module_sdk_ledger::typed::FieldSet>::Ids = AdjustmentRow::F;

/// Number of a current row of a tax invoice (графа 1 розділу Б).
pub const LINE: &str = "line";

/// Fields of a row of the adjustment that describe its group (read-only, recomputed on save).
pub const GROUP_FIELDS: [FieldName; 10] = [
    A.qty_before.erased(),
    A.price_before.erased(),
    A.amount_before.erased(),
    A.vat_before.erased(),
    A.new_line.erased(),
    A.description_after.erased(),
    A.qty_after.erased(),
    A.price_after.erased(),
    A.amount_after.erased(),
    A.vat_after.erased(),
];

/// Descriptive fields a row of the invoice passes to its new row.
const DESCRIPTIVE: [FieldName; 6] = [
    R.item.erased(),
    R.description.erased(),
    R.uktzed.erased(),
    R.unit.erased(),
    R.vat_rate.erased(),
    R.benefit_code.erased(),
];

/// The goods of a new row of a change of the nomenclature (104).
const NOMENCLATURE: [FieldName; 4] = [
    R.item.erased(),
    R.description.erased(),
    R.uktzed.erased(),
    R.unit.erased(),
];

/// The group of correction of one row of an adjustment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    /// The current row of the invoice being corrected (shown with «−»), with its number in
    /// [`LINE`].
    pub before: Option<Row>,
    /// The new row with the corrected indicators, with its new number in [`LINE`].
    pub after: Option<Row>,
}

impl Group {
    /// Neither row: the adjustment row is shown as the signed change («difference» row).
    pub fn is_difference(&self) -> bool {
        self.before.is_none() && self.after.is_none()
    }
}

/// The reason code (графа 2.1) of a row, without failing if it has none: the row's own code,
/// otherwise the one by the reason of the header (see
/// [`crate::invoices::regforms::j1201216::row_reason`]).
fn code_of(
    row: &Row,
    header_reason: Option<crate::model::codes::AdjustmentReason>,
) -> Result<Option<RowReason>> {
    use crate::model::codes::AdjustmentReason;
    // A row without its code under «Інша причина» (or without a reason) has none: the check names
    // it; a damaged code is the error of its field.
    if row.read(A.reason_code)?.is_none()
        && matches!(header_reason, Some(AdjustmentReason::Other) | None)
    {
        return Ok(None);
    }
    crate::invoices::regforms::j1201216::row_reason(row, header_reason).map(Some)
}

/// The price of a row (графа 7), zero when blank.
fn row_price(row: &Row) -> Result<InvoicePrice> {
    row.read_or_default(R.price)
}

pub use crate::invoices::documents::rows::{row_amount, row_vat};

/// The price of a row without VAT: its `price`, else the price that gives its volume
/// ([`InvoicePrice::fit`]).
pub(crate) fn price_of(row: &Row) -> Result<InvoicePrice> {
    let price = row_price(row)?;
    if price.is_positive() {
        return Ok(price);
    }
    // Without a quantity there is no price of a unit.
    match InvoicePrice::fit(row_amount(row)?, row_qty(row)?.value(), None) {
        Some(p) => Ok(p),
        None => Ok(InvoicePrice::ZERO),
    }
}

/// Whether a row of an adjustment changes the value of the invoice row and keeps its quantity
/// (графи 9–10 «коригування вартості»: the price with the sign, the quantity). Such is a change of
/// the price (101), or a change of a consolidated tax invoice without a quantity. Any other row
/// changes the quantity at the price of the row (графи 7–8). The rows of a consolidated tax invoice
/// of п. 198.5 / 199.1 ПКУ by the invoices ([`by_invoices`]) have neither: their adjustment repeats
/// the row as the invoice has it, with the volume and the VAT only.
pub fn value_change(code: Option<RowReason>, change: &Row) -> Result<bool> {
    Ok(match code {
        Some(RowReason::Price) => true,
        // These codes are for adjustments of the consolidated tax invoices (the directory of the
        // conventional codes of ДПС, Порядок № 1307 п. 23): 201 is п. 198.5, 202 is п. 199.1, 203
        // is абз. 11 п. 201.4 ПКУ.
        Some(
            RowReason::Consolidated1985 | RowReason::Consolidated1991 | RowReason::Consolidated2014,
        ) => row_qty(change)?.is_zero(),
        // пп. «а», «б» пп. 97.4 підрозд. 2 розд. XX ПКУ change the quantity or the price under one
        // code: a row without a quantity changes the value.
        Some(RowReason::ExportBeforeDeclaration | RowReason::ExportToDeclaration) => {
            row_qty(change)?.is_zero()
        }
        Some(
            RowReason::Qty
            | RowReason::Return
            | RowReason::Nomenclature
            | RowReason::FreeSupply
            | RowReason::Error
            | RowReason::ExportZeroRate,
        )
        | None => false,
    })
}

/// Whether `invoice` is a consolidated tax invoice of п. 198.5 / 199.1 ПКУ by the invoices (Порядок
/// № 1307 п. 11, 16: графа 2 holds the dates and numbers of the invoices, графа 4 «грн», and графи
/// 3.1–3.3, 5–9 are blank; not type 13). Its adjustment fills the rows the same way: the invoice
/// row with «−» and the new row with the volume and the VAT, without quantity, price or codes («РК
/// повинен відтворювати структуру того рядка, який коригується»).
pub fn by_invoices(invoice: &Document) -> Result<bool> {
    let h = TaxInvoiceHeader::F;
    Ok(crate::model::reasons::by_invoices(
        invoice.header.read(h.consolidated)?,
        invoice.header.read(h.reason_type)?,
    ))
}

fn put_decimal(row: &mut Row, field: FieldId<InvoiceQty, impl Sized>, value: Decimal) {
    doc_rows::set(row, field, InvoiceQty::of(value));
}

/// Where the description of the new row («+») comes from, when it is not that of the row of the
/// invoice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewDescription {
    /// `descriptionAfter`, as the adjustment was saved: the file and the print form of a document
    /// saved without it stay as they were.
    Saved,
    /// The description the accountant changed in the row of the adjustment, on its save.
    Typed,
}

impl NewDescription {
    /// The description of the new row that corrects `before`; `None`: that of `before`.
    fn of(self, before: &Row, change: &Row) -> Result<Option<String>> {
        let text = match self {
            NewDescription::Saved => change.read_or_default(A.description_after)?,
            NewDescription::Typed => {
                // The words of the program about the reason stand in a row without an item.
                let item = change.read(R.item)?;
                if item.is_none()
                    || item != before.read(R.item)?
                    || !is_kept(change, R.description.name())
                {
                    return Ok(None);
                }
                change.read_or_default(R.description)?
            }
        };
        let text = text.trim();
        let same = text == before.read_or_default(R.description)?.trim();
        Ok((!text.is_empty() && !same).then(|| text.to_string()))
    }
}

/// Applies the rows of one adjustment to the current rows of its invoice: every row gets its
/// group, the corrected rows leave `lines`, the new rows join them with numbers after `last`.
pub fn expand(
    lines: &mut Vec<Row>,
    last: &mut i64,
    adjustment: &Document,
    description: NewDescription,
) -> Result<Vec<Group>> {
    let h = TaxAdjustmentHeader::F;
    let kind = adjustment.header.read(h.kind)?;
    let header_reason = adjustment.header.read(h.reason)?;
    let adds_rows = adds_rows(kind);

    let mut groups = Vec::new();
    for change in adjustment.rows(ROWS) {
        let reason = code_of(change, header_reason)?;
        let Some(pos) = corrected_line(lines, change)? else {
            groups.push(lone_group(lines, last, change, adds_rows));
            continue;
        };
        // п. 192.1 абз. 6 ПКУ, п. 23 Порядку № 1307: the correction of an error without a change of
        // the compensation gives the row with «−» and the new row with the corrected goods (the
        // code, the unit, the description) and the same quantity, price and amounts.
        // A return of goods supplied free of charge (204) keeps the zero sums, but changes the
        // quantity: it goes the way of a return below.
        if kind == Some(AdjustmentKind::NoChange) && reason != Some(RowReason::FreeSupply) {
            let before = lines.remove(pos);
            let mut after = before.clone();
            copy_nomenclature(change, &mut after);
            groups.push(Group {
                before: Some(before),
                after: Some(numbered(lines, last, after)),
            });
            continue;
        }
        let Some(values) = Corrected::of(&lines[pos], change, reason, adds_rows)? else {
            // The change is larger than what the row holds, or does not fit it.
            groups.push(lone_group(lines, last, change, adds_rows));
            continue;
        };

        let before = lines.remove(pos);
        let after = if values.is_blank(reason) {
            None
        } else {
            let mut row = values.row(&before, change, reason)?;
            if reason != Some(RowReason::Nomenclature)
                && let Some(text) = description.of(&before, change)?
            {
                doc_rows::set(&mut row, R.description, text);
            }
            Some(numbered(lines, last, row))
        };
        groups.push(Group {
            before: Some(before),
            after,
        });
    }
    Ok(groups)
}

/// Whether a row that names no row of the invoice is a new row: in an increase (a new nomenclature,
/// a supply at another price) and in a change of the nomenclature (the goods shipped against an
/// advance, code 104; the rows hold their own signs).
fn adds_rows(kind: Option<AdjustmentKind>) -> bool {
    matches!(
        kind,
        Some(AdjustmentKind::Increase | AdjustmentKind::Nomenclature)
    )
}

/// The index in `lines` of the row of the invoice that the row `change` of an adjustment names.
fn corrected_line(lines: &[Row], change: &Row) -> Result<Option<usize>> {
    let Some(number) = change.read(A.invoice_line)? else {
        return Ok(None);
    };
    for (i, line) in lines.iter().enumerate() {
        if line.get_i64(LINE)? == number.as_i64() {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// The group of a row that cannot correct a current row of the invoice: an increase adds a new row
/// (a new nomenclature, a supply at another price), a decrease is the difference row.
fn lone_group(lines: &mut Vec<Row>, last: &mut i64, change: &Row, adds_rows: bool) -> Group {
    if !adds_rows {
        return Group::default();
    }
    let mut after = change.clone();
    for f in GROUP_FIELDS {
        after.remove(f.as_ref());
    }
    after.unset(A.invoice_line);
    after.unset(A.reason_code);
    Group {
        before: None,
        after: Some(numbered(lines, last, after)),
    }
}

/// Adds `row` to the rows of the invoice under the next number.
fn numbered(lines: &mut Vec<Row>, last: &mut i64, mut row: Row) -> Row {
    *last += 1;
    row.put(LINE, *last);
    lines.push(row.clone());
    row
}

/// Copies the goods that the row of an adjustment names.
fn copy_nomenclature(change: &Row, to: &mut Row) {
    for f in NOMENCLATURE {
        if !change.is_blank(f.as_ref()) {
            doc_rows::copy_field(change, to, f);
        }
    }
}

/// The values of a row of the invoice after a change.
struct Corrected {
    qty: InvoiceQty,
    price: InvoicePrice,
    amount: Amount,
    vat: Amount,
}

impl Corrected {
    /// Applies the row `change` of an adjustment to the row `before`; `None` when the change is
    /// larger than what the row holds or does not fit it.
    fn of(
        before: &Row,
        change: &Row,
        reason: Option<RowReason>,
        adds_rows: bool,
    ) -> Result<Option<Corrected>> {
        let sign = if adds_rows {
            Decimal::ONE
        } else {
            -Decimal::ONE
        };
        let amount = row_amount(before)? + row_amount(change)?.mul_dec(sign);
        let vat = row_vat(before)? + row_vat(change)?.mul_dec(sign);
        let qty_before = row_qty(before)?.value();
        let price_before = price_of(before)?;
        let of_value = value_change(reason, change)?;

        let (qty, price) = if of_value {
            // зміна ціни (вартості): the quantity stays; the new price is the price of the row less
            // (plus) its change when it gives the new volume — the price the parties agreed on
            // (0,125 кг × 200,03 = 25,00), — else the new volume per unit (25,00 / 0,125 = 200,00)
            let change = row_price(change)?;
            let agreed = (price_before.is_positive() && change.is_positive())
                .then(|| InvoicePrice::of(price_before.value() + change.value() * sign))
                .filter(|p| p.is_positive());
            let price = match InvoicePrice::fit(amount, qty_before, agreed) {
                Some(p) => p,
                None => InvoicePrice::ZERO,
            };
            (qty_before, price)
        } else {
            // A change of the quantity or a return: the price stays, and the quantity changes.
            let changed = row_qty(change)?.value();
            let qty = if changed > Decimal::ZERO && qty_before > Decimal::ZERO {
                qty_before + changed * sign
            } else if qty_before > Decimal::ZERO && price_before.is_positive() {
                (amount.decimal() / price_before.value())
                    .round_dp_with_strategy(QTY_MAX_SCALE, module_sdk_ledger::kernel::ROUNDING)
                    .normalize()
            } else {
                Decimal::ZERO
            };
            (qty, price_before)
        };

        // The corrected row must still be a row: quantity × price = volume (a change of the
        // quantity at a price other than the row's is not a correction of that row).
        let consistent = if qty.is_zero() {
            // If nothing is left of the quantity, nothing may be left of the volume.
            qty_before.is_zero() || amount.is_zero()
        } else {
            of_value || !price.is_positive() || price.gives(amount, qty)
        };
        if amount.is_negative() || vat.is_negative() || qty < Decimal::ZERO || !consistent {
            return Ok(None);
        }
        Ok(Some(Corrected {
            qty: InvoiceQty::of(qty),
            price,
            amount,
            vat,
        }))
    }

    /// Whether a quantity is left.
    fn has_qty(&self) -> bool {
        self.qty.value() > Decimal::ZERO
    }

    /// Nothing is left of the row. A row of a free supply has zero sums, so only its quantity
    /// tells.
    fn is_blank(&self, reason: Option<RowReason>) -> bool {
        let goods_left = reason == Some(RowReason::FreeSupply) && self.has_qty();
        self.amount.is_zero() && self.vat.is_zero() && !goods_left
    }

    /// The new row of the group: the goods of `before` with these values.
    fn row(&self, before: &Row, change: &Row, reason: Option<RowReason>) -> Result<Row> {
        let mut row = Row::new();
        for f in DESCRIPTIVE {
            doc_rows::copy_field(before, &mut row, f);
        }
        // зміна номенклатури (104): the new row describes the new goods
        if reason == Some(RowReason::Nomenclature) {
            copy_nomenclature(change, &mut row);
        }
        if self.has_qty() {
            doc_rows::set(&mut row, R.qty, self.qty);
        }
        if self.price.is_positive() {
            doc_rows::set(&mut row, R.price, self.price);
        }
        doc_rows::set(&mut row, R.amount, NetAmount::from_amount(self.amount));
        doc_rows::set(&mut row, R.vat, self.vat);
        doc_rows::set(
            &mut row,
            R.total,
            GrossAmount::from_amount(self.amount + self.vat),
        );
        Ok(row)
    }
}

/// The numbers of the groups of correction (графа 2.2) of the rows of an adjustment, one per row.
/// Each row is its own group, except a new row of a change of the nomenclature (code 104): it joins
/// the group of the invoice row with «−» above it, as п. 23 Порядку № 1307 says: «рядку із знаком
/// «-», та новому (им) рядку(ам) … присвоюється однаковий порядковий номер групи». For example, an
/// advance at 20 % with «−» and medicines at 7 % form one group.
pub fn numbers(kind: Option<AdjustmentKind>, groups: &[Group]) -> Vec<u32> {
    let mut out = Vec::with_capacity(groups.len());
    let mut last = 0u32;
    for g in groups {
        let joins = kind == Some(AdjustmentKind::Nomenclature)
            && g.before.is_none()
            && g.after.is_some()
            && last > 0;
        if !joins {
            last += 1;
        }
        out.push(last);
    }
    out
}

/// The ordering key of the adjustments of one invoice: by date, then by the sequence of the
/// timeline (a new document comes after the others of its day).
fn order_key(doc: &Document) -> (chrono::NaiveDate, i64) {
    (doc.date, if doc.seq > 0 { doc.seq } else { i64::MAX })
}

/// The current rows of a tax invoice before `upto` (after all its adjustments if `None`): the rows
/// of the invoice numbered from 1 (`line`), after the groups of its other non-deleted adjustments
/// dated earlier (of the same date: those earlier in the timeline). Returns the rows and the last
/// number used (removed rows keep their numbers, so a new row never reuses one).
pub fn current_lines(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
    upto: Option<&Document>,
) -> Result<(Vec<Row>, i64)> {
    lines_after(ctx, invoice, upto, &[])
}

/// The current rows of a tax invoice ([`current_lines`]) as if its adjustments `without` did not
/// exist.
pub fn current_lines_without(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
    without: &[Id],
) -> Result<Vec<Row>> {
    Ok(lines_after(ctx, invoice, None, without)?.0)
}

fn lines_after(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
    upto: Option<&Document>,
    without: &[Id],
) -> Result<(Vec<Row>, i64)> {
    // The rows of the invoice are lines 1, 2, …; `last` is the last number used.
    let mut last = 0i64;
    let mut lines: Vec<Row> = invoice
        .rows(ROWS)
        .iter()
        .map(|r| {
            last += 1;
            let mut l = r.clone();
            l.put(LINE, last);
            l
        })
        .collect();
    // A row of a consolidated invoice by the invoices has no quantity and price.
    if by_invoices(invoice)? {
        for l in lines.iter_mut() {
            l.unset(R.qty);
            l.unset(R.price);
        }
    }
    // Finds the adjustments of the invoice, posted or not, through the index of the links.
    let mut others = ctx.documents_referring(
        &invoice.id,
        TAX_ADJUSTMENT,
        TaxAdjustmentHeader::F.tax_invoice.name(),
    )?;
    others.retain(|d| d.org == invoice.org && !without.contains(&d.id));
    if let Some(doc) = upto {
        let key = order_key(doc);
        others.retain(|d| d.id != doc.id && order_key(d) < key);
    }
    others.sort_by_key(order_key);
    for adj in &others {
        expand(&mut lines, &mut last, adj, NewDescription::Saved)?;
    }
    Ok((lines, last))
}

/// The groups of the rows of an adjustment (one per row, in order) against the current rows of its
/// invoice. If there is no invoice, every row is a difference row.
pub fn groups_of(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Vec<Group>> {
    groups_with(ctx, doc, NewDescription::Saved)
}

fn groups_with(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    description: NewDescription,
) -> Result<Vec<Group>> {
    // The tax invoice of the program or of the previous program.
    let Some(invoice) = super::adjusted_document(ctx, doc)? else {
        return Ok(vec![Group::default(); doc.rows(ROWS).len()]);
    };
    let (mut lines, mut last) = current_lines(ctx, &invoice, Some(doc))?;
    expand(&mut lines, &mut last, doc, description)
}

/// A row of an adjustment that changes the quantity of a row of the tax invoice at a price other
/// than the price of that row ([`price_mismatches`]).
#[derive(Debug, Clone, PartialEq)]
pub struct PriceMismatch {
    /// The index of the row of the adjustment.
    pub index: usize,
    /// Its price.
    pub price: InvoicePrice,
    /// The row of the tax invoice it names and its price.
    pub line: LineRef<TaxInvoiceLine>,
    pub line_price: InvoicePrice,
}

/// The rows of a decrease that lower the quantity of a current row of its tax invoice at another
/// price. A change of the quantity or a return corrects the invoice row with «−» and the new row of
/// the same price (Порядок № 1307 п. 23; графи 7–8 РК are the quantity and the price). An increase
/// at another price is a new row. Not checked: a change of the value (101, a consolidated invoice),
/// a correction without a change of the amount, a row without a price and a row that names no
/// current row of the invoice.
pub fn price_mismatches(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<PriceMismatch>> {
    let h = TaxAdjustmentHeader::F;
    // An increase at another price is a new row of the invoice, not a change of a row. An
    // adjustment made by the generator follows the change of the compensation that its source
    // document made (п. 192.1 ПКУ): a return at a price other than the sale price is shown by the
    // warning of its group ([`warnings`]) until the generator splits it into a change of the
    // quantity at the price of the invoice and a change of the price.
    if doc.header.read(h.kind)? != Some(crate::model::codes::AdjustmentKind::Decrease)
        || !doc.header.blank_at(h.source_document)
    {
        return Ok(Vec::new());
    }
    let Some(invoice) = (match doc.header.read(h.tax_invoice)? {
        Some(id) => ctx.document_opt(&id.id())?,
        None => None,
    }) else {
        return Ok(Vec::new());
    };
    let (lines, _) = current_lines(ctx, &invoice, Some(doc))?;
    let header_reason = doc.header.read(h.reason)?;
    let mut out = Vec::new();
    for (index, row) in doc.rows(ROWS).iter().enumerate() {
        // A change of the quantity or a return (102, 103); a row without a code is checked by the
        // form, the other codes change the value or the nomenclature.
        if !matches!(
            code_of(row, header_reason)?,
            Some(RowReason::Qty | RowReason::Return)
        ) {
            continue;
        }
        let price = row_price(row)?;
        let Some(line) = row.read(A.invoice_line)? else {
            continue;
        };
        if !price.is_positive() {
            continue;
        }
        let mut before = None;
        for l in &lines {
            if l.get_i64(LINE)? == line.as_i64() {
                before = Some(l);
                break;
            }
        }
        let Some(before) = before else {
            continue;
        };
        let line_price = price_of(before)?;
        if line_price.is_positive() && line_price != price {
            out.push(PriceMismatch {
                index,
                price,
                line,
                line_price,
            });
        }
    }
    Ok(out)
}

/// The description of the new row of a group when it is not that of the row of the invoice.
fn own_description(g: &Group) -> Result<Option<String>> {
    let (Some(before), Some(after)) = (&g.before, &g.after) else {
        return Ok(None);
    };
    let text = after.read_or_default(R.description)?;
    let same = text.trim() == before.read_or_default(R.description)?.trim();
    Ok((!same).then_some(text))
}

/// Where the description of the new rows of a document being saved comes from: a document that ЄРПН
/// has keeps the one it was submitted with.
fn description_on_save(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<NewDescription> {
    Ok(if erpn::status_of(ctx, &doc.id)?.freezes_document() {
        NewDescription::Saved
    } else {
        NewDescription::Typed
    })
}

/// Stores the groups in the rows of the adjustment (the read-only fields of [`GROUP_FIELDS`]):
/// the form shows the row being corrected and the new row.
pub fn store(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    let groups = groups_with(ctx, doc, description_on_save(ctx, doc)?)?;
    let header_reason = doc.header.read(TaxAdjustmentHeader::F.reason)?;
    let no_change = doc.header.read(TaxAdjustmentHeader::F.kind)? == Some(AdjustmentKind::NoChange);
    for (row, g) in doc.rows_mut(ROWS).iter_mut().zip(groups) {
        // A change of the goods themselves takes the whole new row from the row of the adjustment.
        let names_goods =
            no_change || code_of(row, header_reason)? == Some(RowReason::Nomenclature);
        let own_description = if names_goods {
            None
        } else {
            own_description(&g)?
        };
        for f in GROUP_FIELDS {
            row.remove(f.as_ref());
        }
        if let Some(b) = &g.before {
            store_before(row, b)?;
        }
        if let Some(text) = own_description {
            doc_rows::set(row, A.description_after, text);
        }
        if let Some(a) = &g.after {
            store_after(row, a)?;
        }
    }
    Ok(())
}

/// The row of the invoice with «−».
fn store_before(row: &mut Row, b: &Row) -> Result<()> {
    let qty = row_qty(b)?;
    if qty.is_positive() {
        put_decimal(row, A.qty_before, qty.value());
    }
    let price = price_of(b)?;
    if price.is_positive() {
        doc_rows::set(row, A.price_before, price);
    }
    doc_rows::set(row, A.amount_before, row_amount(b)?);
    doc_rows::set(row, A.vat_before, row_vat(b)?);
    Ok(())
}

/// The new row with the corrected indicators.
fn store_after(row: &mut Row, a: &Row) -> Result<()> {
    doc_rows::set(row, A.new_line, a.get_i64(LINE)?);
    let qty = row_qty(a)?;
    if qty.is_positive() {
        put_decimal(row, A.qty_after, qty.value());
    }
    let price = row_price(a)?;
    if price.is_positive() {
        doc_rows::set(row, A.price_after, price);
    }
    doc_rows::set(row, A.amount_after, row_amount(a)?);
    doc_rows::set(row, A.vat_after, row_vat(a)?);
    Ok(())
}

/// Warns about the rows of a decrease whose change cannot be shown by п. 23 against the current row
/// of the invoice they name (the invoice has no such row, the decrease is larger than the row
/// holds, the quantity changes at another price). Such a row is printed as the signed change.
pub fn warnings(
    ctx: &dyn PostingReads,
    doc: &Document,
) -> Result<Vec<module_sdk_ledger::notice::Notice>> {
    if doc
        .header
        .read(TaxAdjustmentHeader::F.tax_invoice)?
        .is_none()
    {
        return Ok(Vec::new());
    }
    let groups = groups_of(ctx, doc)?;
    let mut out = Vec::new();
    for (i, (row, g)) in doc.rows(ROWS).iter().zip(groups).enumerate() {
        if g.is_difference() && row_amount(row)?.is_positive() {
            let units = different_units(ctx, doc, row)?;
            out.push(module_sdk_ledger::notice::Notice::on(
                crate::rules::VatNotice::AdjustmentRowAsDifference,
                FieldError::new(
                format!("{ROWS}[{i}].{}", A.invoice_line.name()),
                format!(
                    "Товари / послуги, рядок {}: зменшення не вдається показати рядком ПН зі знаком «−» і новим рядком (п. 23 Порядку № 1307) — у податковій накладній з урахуванням попередніх розрахунків коригування немає рядка № {}, зменшення більше за його обсяг або кількість змінюється за іншою ціною; рядок буде показано однією різницею. {units}Перевірте «№ рядка ПН, що коригується», кількість і ціну",
                    i + 1,
                    // saturate: a row that names no line of the invoice shows line 0
                    row.read(A.invoice_line)?.map_or(0, |l| l.as_i64())
                ),
            )));
        }
    }
    Ok(out)
}

/// Why a decrease does not fit the row of the invoice it names when the two have different units:
/// goods sold and returned in tonnes under a tax invoice in kilograms (пп. 97.2 п. 97 підрозд. 2
/// розд. XX ПКУ). Empty when the units are the same.
fn different_units(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    change: &Row,
) -> Result<String> {
    let Some(invoice) = super::adjusted_document(ctx, doc)? else {
        return Ok(String::new());
    };
    let (lines, _) = current_lines(ctx, &invoice, Some(doc))?;
    let Some(pos) = corrected_line(&lines, change)? else {
        return Ok(String::new());
    };
    let (of_invoice, _) = unit_of(ctx, &lines[pos])?;
    let (own, _) = unit_of(ctx, change)?;
    if of_invoice == own || of_invoice.is_empty() || own.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(
        "Причина — різні одиниці: у накладній «{of_invoice}», у розрахунку «{own}». Укажіть у рядку одиницю, кількість і ціну, як у накладній. "
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use NewDescription::{Saved, Typed};
    use module_sdk_ledger::meta::derived::release;
    use module_sdk_ledger::typed::Ref;

    fn row(v: Value) -> Row {
        v.as_object().cloned().unwrap()
    }

    fn adjustment(kind: &str, reason: &str, rows: Vec<Value>) -> Document {
        let mut doc = Document::new(
            TAX_ADJUSTMENT,
            Id::new(),
            chrono::NaiveDate::from_ymd_opt(2026, 8, 20).unwrap(),
        );
        doc.header.put("kind", kind);
        doc.header.put("reason", reason);
        *doc.rows_mut(ROWS) = rows.into_iter().map(row).collect();
        doc
    }

    /// The current rows of an invoice with one row of 3 phones, and an adjustment of its rows: a
    /// return of one phone by each row, with the number of the row it corrects and its description.
    fn phones(rows: &[(i64, &str)]) -> (Vec<Row>, Document) {
        let item = Ref::new(Id::new());
        let mut l = line(1, "3", "10000", "30000", "6000");
        doc_rows::set(&mut l, R.item, item);
        doc_rows::set(&mut l, R.description, "Смартфон; IMEI: 1, 2, 3".to_string());
        let returned = |&(corrected, description): &(i64, &str)| {
            let mut r = line(1, "1", "10000", "10000", "2000");
            r.remove(LINE);
            doc_rows::set(&mut r, A.invoice_line, LineRef::new(corrected).unwrap());
            doc_rows::set(&mut r, R.item, item);
            doc_rows::set_taken(&mut r, R.description, description.to_string());
            Value::Object(r)
        };
        let rows = rows.iter().map(returned).collect();
        (vec![l], adjustment("DECREASE", "RETURN", rows))
    }

    /// The descriptions of the row with «−» and of the new row of each group.
    fn descriptions(groups: &[Group]) -> Vec<(String, String)> {
        let of = |r: &Option<Row>| {
            let row = r.as_ref().expect("a row of the group");
            row.read(R.description).unwrap().expect("a description")
        };
        groups
            .iter()
            .map(|g| (of(&g.before), of(&g.after)))
            .collect()
    }

    fn pair(before: &str, after: &str) -> (String, String) {
        (before.to_string(), after.to_string())
    }

    /// The new row has the description typed in the row of the adjustment; the next row corrects
    /// that new row, so it starts with that description and may have its own.
    #[test]
    fn a_typed_description_goes_to_the_new_row() {
        let (mut lines, doc) = phones(&[(1, "Смартфон; IMEI: 2, 3"), (2, "Смартфон; IMEI: 3")]);
        let groups = expand(&mut lines, &mut 1, &doc, Typed).unwrap();
        assert_eq!(
            descriptions(&groups),
            [
                pair("Смартфон; IMEI: 1, 2, 3", "Смартфон; IMEI: 2, 3"),
                pair("Смартфон; IMEI: 2, 3", "Смартфон; IMEI: 3"),
            ]
        );
    }

    /// A second row of the adjustment to the same row of the invoice finds it corrected already: it
    /// is the difference row, whose own description is printed.
    #[test]
    fn two_rows_to_one_row_of_the_invoice() {
        let (mut lines, doc) = phones(&[(1, "Смартфон; IMEI: 2, 3"), (1, "Смартфон; IMEI: 3")]);
        let groups = expand(&mut lines, &mut 1, &doc, Typed).unwrap();
        assert_eq!(descriptions(&groups[..1])[0].1, "Смартфон; IMEI: 2, 3");
        assert!(groups[1].is_difference());
    }

    /// An adjustment saved before the new row had a description of its own gives the same rows.
    #[test]
    fn a_saved_adjustment_without_a_description_of_the_new_row_stays() {
        let (lines, mut doc) = phones(&[(1, "Смартфон; IMEI: 2, 3")]);
        let groups = expand(&mut lines.clone(), &mut 1, &doc, Saved).unwrap();
        let of_invoice = "Смартфон; IMEI: 1, 2, 3";
        assert_eq!(descriptions(&groups), [pair(of_invoice, of_invoice)]);
        // Not typed: the description a rule gave, and the very words of the invoice.
        release(&mut doc.rows_mut(ROWS)[0], R.description.name());
        assert_eq!(
            expand(&mut lines.clone(), &mut 1, &doc, Typed).unwrap(),
            groups
        );
        doc_rows::set_taken(
            &mut doc.rows_mut(ROWS)[0],
            R.description,
            "Смартфон; IMEI: 1, 2, 3".to_string(),
        );
        assert_eq!(
            expand(&mut lines.clone(), &mut 1, &doc, Typed).unwrap(),
            groups
        );
    }

    fn line(n: i64, qty: &str, price: &str, amount: &str, vat: &str) -> Row {
        row(
            json!({"line": n, "description": "Гречка", "uktzed": "1008100000", "vatRate": "20",
            "qty": qty, "price": price, "amount": amount, "vat": vat}),
        )
    }

    #[test]
    fn price_decrease_gives_the_minus_row_and_a_new_row() {
        // ПН: 2 000 кг × 40,00 = 80 000,00 / 16 000,00; ціна → 38,00: зменшення 2 000 × 2,00 =
        // 4 000,00 / 800,00
        let mut lines = vec![line(1, "2000", "40", "80000", "16000")];
        let mut last = 1;
        let rk = adjustment(
            "DECREASE",
            "PRICE",
            vec![
                json!({"invoiceLine": 1, "qty": "2000", "price": "2", "amount": "4000", "vat": "800"}),
            ],
        );
        let groups = expand(&mut lines, &mut last, &rk, NewDescription::Typed).unwrap();
        let b = groups[0].before.as_ref().unwrap();
        assert_eq!(b.get_i64(LINE).unwrap(), 1);
        let a = groups[0].after.as_ref().unwrap();
        // 76 000,00 / 2 000 = 38,00; 16 000 − 800 = 15 200,00
        assert_eq!(a.get_i64(LINE).unwrap(), 2);
        assert_eq!(row_price(a).unwrap(), InvoicePrice::of(Decimal::from(38)));
        assert_eq!(row_qty(a).unwrap().value(), Decimal::from(2000));
        assert_eq!(row_amount(a).unwrap(), Amount::from_int(76000));
        assert_eq!(row_vat(a).unwrap(), Amount::from_int(15200));
        // The next adjustment corrects row 2: return of 500 кг at 38,00 = 19 000,00 / 3 800,00.
        let rk2 = adjustment(
            "DECREASE",
            "RETURN",
            vec![
                json!({"invoiceLine": 2, "qty": "500", "price": "38", "amount": "19000", "vat": "3800"}),
            ],
        );
        let groups = expand(&mut lines, &mut last, &rk2, NewDescription::Typed).unwrap();
        assert_eq!(groups[0].before.as_ref().unwrap().get_i64(LINE).unwrap(), 2);
        let a = groups[0].after.as_ref().unwrap();
        // 2 000 − 500 = 1 500 кг × 38,00 = 57 000,00 / 11 400,00, row 3
        assert_eq!(a.get_i64(LINE).unwrap(), 3);
        assert_eq!(row_qty(a).unwrap().value(), Decimal::from(1500));
        assert_eq!(row_amount(a).unwrap(), Amount::from_int(57000));
        assert_eq!(lines.len(), 1);
    }

    #[test]
    fn return_of_the_whole_row_has_no_new_row() {
        let mut lines = vec![line(1, "10", "100", "1000", "200")];
        let mut last = 1;
        let rk = adjustment(
            "DECREASE",
            "RETURN",
            vec![
                json!({"invoiceLine": 1, "qty": "10", "price": "100", "amount": "1000", "vat": "200"}),
            ],
        );
        let groups = expand(&mut lines, &mut last, &rk, NewDescription::Typed).unwrap();
        assert!(groups[0].before.is_some());
        assert!(groups[0].after.is_none());
        assert!(lines.is_empty());
        // A decrease of a row that is gone is a difference row.
        let groups = expand(&mut lines, &mut last, &rk, NewDescription::Typed).unwrap();
        assert!(groups[0].is_difference());
    }

    #[test]
    fn increase_by_a_new_nomenclature_is_a_new_row() {
        let mut lines = vec![line(1, "10", "100", "1000", "200")];
        let mut last = 1;
        let rk = adjustment(
            "INCREASE",
            "QTY",
            vec![json!({"invoiceLine": 5, "description": "Доставка", "amount": "50", "vat": "10"})],
        );
        let groups = expand(&mut lines, &mut last, &rk, NewDescription::Typed).unwrap();
        assert!(groups[0].before.is_none());
        assert_eq!(groups[0].after.as_ref().unwrap().get_i64(LINE).unwrap(), 2);
    }
}
