//! «Коригування надходження» (`trade.purchase_adjustment`): a change, agreed with the supplier
//! after the goods came, of the price of the goods of a posted receipt: a discount (a decrease) or
//! a price rise.
//!
//! **Basis.** НП(С)БО 9 п. 9: the first cost of the stock is what is paid to the supplier «за
//! вирахуванням непрямих податків та знижок, наданих постачальником (продавцем)» (ред. наказу
//! Мінфіну № 320, from 01.01.2023; before it «суми, що сплачуються згідно з договором», which gives
//! the same numbers, so there is no switch); п. 16 requires one method for the issues, so the
//! change is split between the goods still in stock and the goods gone, by the method of the policy
//! ([`split`]). ПКУ пп. «б» пп. 192.1.1, п. 192.1 абз. 5: the buyer lowers the tax credit by the
//! adjustment he registers himself («Вхідний розрахунок коригування» на підставі this document,
//! `vat`).
//!
//! **The goods already gone** follow the principle «the change of the price follows the cost»: the
//! change corrects the item the cost went to. For goods sold in the year of the adjustment it is a
//! red storno of the cost of sales; for goods issued otherwise in that year, a storno of the
//! account of the issue (a write-off: 92, 93, 949; production: 23; НП(С)БО 9 п. 9 books transport
//! costs the same way, by analogy). Goods transferred to another warehouse are still stock, the
//! stock of that warehouse (Кт 281 of it, and what was sold or written off there follows that
//! issue). Goods gone in an earlier year go to other operating income 719 (expenses 949 for a
//! rise), as does an issue whose account a register keeps (a return to the supplier), with a
//! warning. Other operating income for the goods sold in the year (`OTHER_INCOME`, a retired
//! option) is not recognised («а не визнання іншого операційного доходу»).
//!
//! **A price in the equivalent of a foreign currency** ([`equivalent`]): the difference between the
//! receipt and the payment is no change of the cost of the goods but other operating expenses or
//! income of the payment date (949 / 719).
//!
//! **An item in several rows of the receipt** ([`receipt_lines`]): every row of the adjustment
//! changes a row of the receipt from its own price.
//!
//! **Limits** (the errors of [`commit_errors`]): a contract in a foreign currency is rejected (the
//! exchange differences need a separate decision), and so is a receipt into a shop at sale prices
//! (its value is changed by «Переоцінка» of «Роздріб»).

mod equivalent;
pub mod model;
mod posting;
mod receipt_lines;
pub mod split;

pub mod print {
    pub mod adjustment_note;
}

use crate::ports::retail_pricing;
use chrono::Datelike;
use module_sdk_ledger::caps::BasisDeal;
use module_sdk_ledger::caps::VatSide;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::register_side::RegisterAccounts;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::stock::ItemMethods;
use module_sdk_ledger::typed::{DocDraft, FieldSet, FromBasis, Link, Remainder, Taken, TypedRow};
use module_sdk_ledger::vat::VatRates;

use super::codes::{PURCHASE_ADJUSTMENT, PURCHASE_RECEIPT};
use super::common::{VatMode, counterparty_vat_payer, doc_vat_mode};
use super::purchase_receipt::PurchaseReceipt;
use crate::rules::TradeNotice;
pub use model::{
    AdjustmentRow, PriceChange, PurchaseAdjustment, PurchaseAdjustmentHeader,
    PurchaseAdjustmentTables, PurchaseAdjustmentTotals,
};
use module_sdk_ledger::notice::Notice;
use receipt_lines::ReceiptLines;

pub(super) const H: <PurchaseAdjustmentHeader as FieldSet>::Ids = PurchaseAdjustmentHeader::F;
pub(super) const R: <AdjustmentRow as FieldSet>::Ids = AdjustmentRow::F;
const GOODS: &str = "goods";

/// Registers the document type.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    use crate::documents::legal;
    use module_sdk_ledger::stock::MovesStock;
    m.document(PurchaseAdjustmentType)
        .legal_paths(legal::DEAL)
        .moves_stock()
        .typed::<PurchaseAdjustment>()
        .based_on::<PurchaseReceipt>();
}

/// «Коригування надходження» на підставі «Надходження»: the supplier, the contract, the warehouse
/// and the goods of the receipt, each with its price as the new one to change.
impl FromBasis<PurchaseReceipt> for PurchaseAdjustment {
    fn from_basis(
        basis: &DocDraft<PurchaseReceipt>,
        taken: &Taken,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let b = &basis.header;
        if let Some(cp) = b.counterparty {
            doc.header.write(H.counterparty, cp);
        }
        if let Some(c) = b.contract {
            doc.header.write(H.contract, c);
        }
        if let Some(w) = b.warehouse {
            doc.header.write(H.warehouse, w);
        }
        doc.header.write(H.receipt, Link::new(basis.doc.id));
        // The kind: «Зменшення ціни», the `default_value` of the field `doc.new` put.
        let rows: Vec<Row> = basis
            .tables
            .goods
            .iter()
            .filter_map(|r| {
                let (item, qty, price) = (r.item?, r.line.qty?, r.line.price?);
                let mut row = Row::new();
                row.write(R.item, item);
                row.write(R.qty, qty);
                row.write(R.new_price, price);
                Some(row)
            })
            .collect();
        *doc.rows_mut(GOODS) = rows;
        Ok(taken.whole())
    }
}

/// The adjustment increases the price.
pub(super) fn is_increase(doc: &Document) -> Result<bool> {
    Ok(doc.header.read(H.kind)? == Some(PriceChange::Increase))
}

/// The receipt of the adjustment.
pub(super) fn receipt_of(ctx: &dyn PostingReads, doc: &Document) -> Result<Document> {
    let id = doc.header.read_req(H.receipt)?.id();
    ctx.document(&id)
}

/// Whether the tax credit changes with the price (the VAT entry and the VAT events): the
/// organization is a VAT payer on the date, and the supplier is not known to be a non-payer
/// (п. 198.6 ПКУ: a supplier who is not a payer issues no tax invoice).
pub(super) fn vat_events_apply(ctx: &dyn PostingReads, doc: &Document) -> Result<bool> {
    Ok(ctx.is_vat_payer(&doc.org, doc.date)? && counterparty_vat_payer(ctx, doc)? != Some(false))
}

/// «Коригування надходження» — see the module documentation.
pub struct PurchaseAdjustmentType;

impl DocumentType for PurchaseAdjustmentType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            PURCHASE_ADJUSTMENT,
            "Коригування надходження",
            "Коригування надходжень",
        )
        .total_labels(&total_labels::WITH_VAT)
        .moves(&["stock", "settlements", "vat_events"])
        .capability(Cap::SupplyPriceChange(Side::Supplier))
        .capability(Cap::VatSide(VatSide::SUPPLIER))
        .number_prefix("КН-")
        .printable()
        .based_on(&[PURCHASE_RECEIPT])
        // An adjustment changes the deal price of its receipt.
        .capability(module_sdk_ledger::Cap::Basis(BasisDeal::Sets))
        // The adjustment changes the price of the goods the receipt brought: not before them.
        .base_date(
            BaseDate::consumes("змінюють ціну товарів, отриманих цим надходженням")
                .field("receipt")
                .message("Документ «{base}» пізніший за дату коригування {date}. Оберіть документ надходження не пізніше {date} або змініть дату коригування."),
        )
        // The price change applies to that very supply: of its supplier under its contract.
        .base_side(
            BaseSide::header(H.counterparty)
                .fixed()
                .message("Коригування введено на підставі «{base}», де постачальник — «{expected}»: воно змінює ціну саме цієї поставки, а не «{value}»"),
        )
        .base_side(
            BaseSide::header(H.contract)
                .fixed()
                .message("Коригування має бути за тим самим договором, що й {base}: «{expected}», а не «{value}»"),
        )
        .header_of::<PurchaseAdjustmentHeader>()
        .facet("Підстава", &[H.receipt.name(), H.supplier_number.name(), H.supplier_date.name()])
        .tables_of::<PurchaseAdjustmentTables>()
        .totals_of::<PurchaseAdjustmentTotals>()
    }

    /// Fills the price before (from the receipt or from its last adjustment) and, for each row, the
    /// change without VAT, its VAT and total by the VAT mode of the receipt (negative for a
    /// decrease). The totals are the sizes of the change (the journal shows a decrease with «−»).
    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let receipt = match doc.header.read(H.receipt)? {
            Some(r) => ctx.document_opt(&r.id())?,
            None => None,
        };
        let mode = match &receipt {
            Some(r) => doc_vat_mode(ctx, r)?,
            None => VatMode::Excluded,
        };
        // The price after and the direction of a difference of the equivalent follow its rates.
        let difference = match &receipt {
            Some(r) if equivalent::is_difference(&doc.header)? => {
                equivalent::difference(ctx, doc, r)?
            }
            Some(_) | None => None,
        };
        if let Some(d) = &difference {
            let kind = if d.raises {
                PriceChange::Increase
            } else {
                PriceChange::Decrease
            };
            doc.header.write(H.kind, kind);
        }
        let snapshot = doc.clone();
        // The percent of a rate code comes from the `vat_rates` norm on the date of the adjustment.
        let rates = VatRates::on(ctx, doc.date)?;
        let (mut amount, mut vat, mut total) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
        let lines = match &receipt {
            Some(r) => Some(ReceiptLines::before(ctx, &snapshot, r)?),
            None => None,
        };
        let matched = match &lines {
            Some(lines) => lines.matched(&snapshot)?,
            None => Vec::new(),
        };
        for (row, matched) in doc.rows_mut(GOODS).iter_mut().zip(matched) {
            let (Some(lines), Some(item), Some(matched)) = (&lines, row.read(R.item)?, matched)
            else {
                continue;
            };
            let old = matched.price();
            if let Some(d) = &difference {
                row.write(R.new_price, (Exact::from(old) * d.factor).to_price());
            }
            // The new price tells which row of the receipt a new row changes, so the price before
            // stays blank until it is entered.
            if row.read(R.new_price)?.is_none() && lines.several_prices(item.id()) {
                continue;
            }
            row.write(R.old_price, old);
            // A draft row without its quantity or new price has no change yet.
            let (Some(_), Some(new)) = (row.read(R.qty)?, row.read(R.new_price)?) else {
                continue;
            };
            let changes = matched.change(&rates, new, mode);
            let net: Amount = changes.iter().map(|c| c.net).sum();
            let v: Amount = changes.iter().map(|c| c.vat).sum();
            row.write(R.amount, net);
            row.write(R.vat, v);
            row.write(R.total, net + v);
            amount += net;
            vat += v;
            total += net + v;
        }
        let t = PurchaseAdjustmentTotals::F;
        doc.totals.write(t.amount, amount.abs());
        doc.totals.write(t.vat, vat.abs());
        doc.totals.write(t.total, total.abs());
        Ok(())
    }

    /// On [`Phase::Commit`] checks the limits and the rows against the receipt and its earlier
    /// adjustments ([`commit_errors`]) before the movements are written. The goods gone in an
    /// earlier year or by an issue that is not a sale ([`posting_warnings`]) give warnings of the
    /// posting (they follow the batch through other documents).
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            // The cost of the goods does not move with the equivalent of the price.
            Phase::Commit if out.shows_warnings() && equivalent::is_difference(&doc.header)? => {
                Ok(())
            }
            Phase::Commit if out.shows_warnings() => posting_warnings(ctx, doc, out),
            Phase::Commit => commit_errors(ctx, doc, out),
            Phase::Edit | Phase::Withdraw => Ok(()),
        }
    }

    /// A decrease shows its total with «−» in the journal.
    fn journal_sign(&self, doc: &Document) -> Result<i32> {
        Ok(if is_increase(doc)? { 1 } else { -1 })
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// The errors that refuse the adjustment: the limits of the type and the rows against the receipt.
fn commit_errors(ctx: &dyn PostingReads, doc: &Document, out: &mut DocChecks) -> Result<()> {
    let Some(receipt_ref) = doc.header.read(H.receipt)? else {
        return Ok(());
    };
    let receipt = ctx.document(&receipt_ref.id())?;
    if let Some(c) = doc.header.read(H.contract)? {
        let card = ctx.catalog_item(&c.id())?;
        if module_sdk_ledger::fx::is_foreign(&module_sdk_ledger::fx::currency_of(ctx, &card)?) {
            out.error(H.contract.error(
                "Коригування надходження за договором у валюті поки не підтримується (курсові різниці — окреме рішення)",
            ));
        }
    }
    if let Some(w) = doc.header.read(H.warehouse)?
        && retail_pricing::sale_store(ctx, &doc.org, &w)?.is_some()
    {
        out.error(H.warehouse.error(
            "Коригування надходження в магазин у цінах продажу не підтримується: змініть вартість через «Переоцінку» (модуль «Роздріб») і ручною операцією",
        ));
    }
    if equivalent::is_difference(&doc.header)? {
        let errors = equivalent::check(ctx, doc, &receipt)?;
        if !errors.is_empty() {
            out.errors(errors);
            return Ok(());
        }
    }
    let rows = doc.rows(GOODS);
    if rows.is_empty() {
        out.error(super::common::no_rows(
            PurchaseAdjustmentTables::F.goods,
            false,
        ));
    }
    let increase = is_increase(doc)?;
    let t = PurchaseAdjustmentTables::F;
    let lines = ReceiptLines::before(ctx, doc, &receipt)?;
    let changes = price_changes(&lines, doc)?;
    // A row left as «на підставі» filled it, beside one with a new price, changes nothing.
    let changed = changes.iter().flatten().any(|(old, new)| old != new);
    for (i, row) in rows.iter().enumerate() {
        let Some(item) = row.read(R.item)? else {
            continue;
        };
        if lines.of_item(item.id()).is_empty() {
            out.error(t.goods.row_error(
                i,
                R.item,
                format!(
                    "Товару немає в надходженні «{}»",
                    ctx.repr(&receipt.id.to_string())?
                ),
            ));
            continue;
        }
        let Some(qty) = row.read(R.qty)? else {
            continue;
        };
        let received = lines.qty(item.id());
        if !qty.is_positive() || qty > received {
            out.error(t.goods.row_error(
                i,
                R.qty,
                format!(
                    "Кількість має бути більшою за нуль і не більшою за кількість у надходженні ({})",
                    format::qty(received)
                ),
            ));
        }
        let Some((old, new)) = changes[i] else {
            continue;
        };
        if old == new && changed {
            continue;
        }
        if let Some(refusal) = price_refusal(increase, old, new, qty) {
            out.error(t.goods.row_error(i, R.new_price, refusal));
        }
    }
    Ok(())
}

/// The change of the price of an adjustment, without VAT and its VAT, with the sign of the change.
pub(crate) struct OwnPriceChange {
    /// As stored in the rows, and posted.
    pub stored: (Amount, Amount),
    /// By the price of the rows of the receipt that the document changes.
    pub own: (Amount, Amount),
}

/// The change of the price of `doc` as stored and as its rows of the receipt give it; `None`
/// without the receipt.
pub(crate) fn own_price_change(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<OwnPriceChange>> {
    let Some(receipt) = doc.header.read(H.receipt)? else {
        return Ok(None);
    };
    let Some(receipt) = ctx.document_opt(&receipt.id())? else {
        return Ok(None);
    };
    let mode = doc_vat_mode(ctx, &receipt)?;
    let rates = VatRates::on(ctx, doc.date)?;
    let matched = ReceiptLines::before(ctx, doc, &receipt)?.matched(doc)?;
    let mut out = OwnPriceChange {
        stored: (Amount::ZERO, Amount::ZERO),
        own: (Amount::ZERO, Amount::ZERO),
    };
    for (row, matched) in doc.rows(GOODS).iter().zip(matched) {
        let (Some(new), Some(matched)) = (row.read(R.new_price)?, matched) else {
            continue;
        };
        out.stored.0 += row.read_or_default(R.amount)?;
        out.stored.1 += row.read_or_default(R.vat)?;
        for change in matched.change(&rates, new, mode) {
            out.own.0 += change.net;
            out.own.1 += change.vat;
        }
    }
    Ok(Some(out))
}

/// The price before and after of every goods row. The price before is the one the row was saved
/// with, so a document posted earlier reposts by its own rows.
fn price_changes(lines: &ReceiptLines, doc: &Document) -> Result<Vec<Option<(Price, Price)>>> {
    let matched = lines.matched(doc)?;
    let mut out = Vec::with_capacity(matched.len());
    for (row, matched) in doc.rows(GOODS).iter().zip(matched) {
        let old = match row.read(R.old_price)? {
            Some(old) => Some(old),
            None => matched.map(|m| m.price()),
        };
        out.push(old.zip(row.read(R.new_price)?));
    }
    Ok(out)
}

/// Why the new price of a row is refused: a negative one, or a change against the kind of the
/// adjustment.
fn price_refusal(increase: bool, old: Price, new: Price, qty: Qty) -> Option<String> {
    if new.is_negative() {
        let before = old * qty;
        Some(format!(
            "Нова сума не може бути від'ємною (було {}, зміна {})",
            format::amount(before),
            format::amount(new * qty - before)
        ))
    } else if increase && new <= old {
        Some(format!(
            "Для збільшення ціни нова ціна має бути більшою за ціну до коригування ({})",
            format::price(old)
        ))
    } else if !increase && new >= old {
        Some(format!(
            "Для зменшення ціни нова ціна має бути меншою за ціну до коригування ({})",
            format::price(old)
        ))
    } else {
        None
    }
}

/// Warnings on posting about goods already gone: in an earlier year (other income, a possible event
/// after the balance date, НП(С)БО 6) and by an issue that is not a sale.
fn posting_warnings(ctx: &dyn PostingReads, doc: &Document, out: &mut DocChecks) -> Result<()> {
    let (Some(receipt_ref), Some(warehouse)) =
        (doc.header.read(H.receipt)?, doc.header.read(H.warehouse)?)
    else {
        return Ok(());
    };
    let Some(receipt) = ctx.document_opt(&receipt_ref.id())? else {
        return Ok(());
    };
    let methods = ItemMethods::on(ctx, &doc.org, doc.date)?;
    let registers = RegisterAccounts::load(ctx, &doc.org, doc.date)?;
    let increase = is_increase(doc)?;
    let (account, side) = if increase {
        ("інші операційні витрати (949)", "збільшення ціни")
    } else {
        ("інші операційні доходи (719)", "знижки")
    };
    let receipt_title = ctx.repr(&receipt.id.to_string())?;
    let t = PurchaseAdjustmentTables::F;
    for (i, row) in doc.rows(GOODS).iter().enumerate() {
        let Some(item) = row.read(R.item)? else {
            continue;
        };
        let (Some(qty), Some(change)) = (row.read(R.qty)?, row.read(R.amount)?) else {
            continue;
        };
        let method = methods.of_item(ctx, item)?;
        let parts = split::follow(
            ctx, &registers, doc, &receipt, method, warehouse, item, qty, change,
        )?;
        let (mut earlier, mut other) = (Amount::ZERO, Amount::ZERO);
        for p in &parts {
            match p {
                split::Lies::Earlier(a) => earlier += *a,
                split::Lies::Other(a) => other += *a,
                split::Lies::Stock { .. }
                | split::Lies::Sales { .. }
                | split::Lies::Account { .. } => {}
            }
        }
        let name = ctx.repr(&item.id().to_string())?;
        if !earlier.is_zero() {
            let year = doc.date.year() - 1;
            out.notice(Notice::on(TradeNotice::PurchaseAdjustmentEarlierYear, t.goods.row_error(
                i,
                R.amount,
                format!(
                    "Частину товару «{name}» з {receipt_title} продано в попередніх роках: {} {side} віднесено на {account}. Якщо зміну ціни погоджено до затвердження річної звітності за {year} рік і вона стосується поставок {year} року, перевірте, чи не є вона подією після дати балансу (НП(С)БО 6)",
                    format::amount(earlier.abs())
                ),
            )));
        }
        if !other.is_zero() {
            out.notice(Notice::on(TradeNotice::PurchaseAdjustmentOtherIssue, t.goods.row_error(
                i,
                R.amount,
                format!(
                    "Частина товару «{name}» з {receipt_title} вибула не реалізацією й не на витрати (повернення постачальнику, передача на комісію чи в переробку тощо): {} {side} віднесено на {account}, а не на рахунок того вибуття",
                    format::amount(other.abs())
                ),
            )));
        }
    }
    Ok(())
}
