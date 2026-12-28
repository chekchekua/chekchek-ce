//! «Повернення безоплатно отриманих запасів» (`inventory.free_receipt_return`): goods that
//! «Безоплатне отримання запасів» took in go back to the donor (bonus goods of a supplier).
//!
//! * The goods leave at the cost of the inventory method of the policy (НП(С)БО 9 п. 16), as every
//!   other issue does; under FIFO, the batch of the receipt first.
//! * In the year of the receipt the income is reversed in red, Дт 281 Кт 718 with a minus: the cost
//!   of the goods, but not more than the income recognized on the returned units. The cost above it
//!   is an expense, Дт 949 Кт 281. A cost below the income leaves the rest of the income.
//! * A receipt of an earlier year is in the statements of that year (НП(С)БО 6 п. 4): the whole cost
//!   goes to 949.
//! * No VAT: a free receipt gave no tax credit, and a return is not a new supply. The donor
//!   decreases its own liabilities (п. 192.1 ПКУ).
//!
//! The receipt itself does not change.

/// Print forms of the document.
pub mod print {
    pub mod free_receipt_return_act;
}

use module_sdk_ledger::caps::BasisDeal;
use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::Warehouse;
use module_sdk_ledger::document::BasedOnCheck;
use module_sdk_ledger::document::cost_columns;
use module_sdk_ledger::kinds::{Counterparty, ExpenseItem, Item};
use module_sdk_ledger::links::Returns;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::stock::{BATCH, ItemMethods, MovesStock, stock_moment};
use module_sdk_ledger::typed::{
    AnyDocRef, DocDraft, DocFields, DocInvariants, DocTables, FieldSet, FromBasis, Kind, Link, Ref,
    Remainder, TableSet, Taken, TypedRow,
};

use super::common::{GOODS_LABEL, GoodsRow, IssueTotals, check_goods_rows, clear, stock_item};
use super::free_receipt::{FreeReceipt, FreeReceiptHeader, FreeReceiptLine, FreeReceiptTables};
use super::free_returns::{self, BaseWords};
use crate::domain::costing::{ReverseIncome, StockKey};
use crate::model::accounts::{StockAccounts, refuse_sale_store};
use crate::model::items;
use crate::queries::costing_state::preview_batch_issues;

module_sdk_ledger::document_kind!(
    /// «Повернення безоплатно отриманих запасів».
    pub FreeReceiptReturn = "inventory.free_receipt_return"
);
module_sdk_ledger::typed_document!(
    FreeReceiptReturn => header = FreeReceiptReturnHeader, tables = FreeReceiptReturnTables, totals = IssueTotals
);

/// The words of the checks against the receipt.
const WORDS: BaseWords = BaseWords {
    by: "за отриманням",
    moved: "отримано",
};

/// The header of «Повернення безоплатно отриманих запасів».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct FreeReceiptReturnHeader {
    /// The receipt whose goods go back.
    #[field(
        label = "Безоплатне отримання",
        hint = "Документ, яким товар отримано: за ним визначаються дохід і повернута частина",
        choice(
            ChoiceParam::values(super::free_transfer::STATUS_PARAM, &[DocStatus::Posted.code()])
                .message("{value} не проведено. Проведіть документ або оберіть інший.")
        )
    )]
    pub free_receipt: Link<Returns, FreeReceipt>,
    #[field(
        label = "Дарувальник",
        fill_from(Self::F.free_receipt, FreeReceiptHeader::F.donor),
        party(role = crate::model::roles::DONOR, extra)
    )]
    pub donor: Ref<Counterparty>,
    #[field(
        label = "Склад",
        hint = "Звідки повертаються запаси",
        fill_from(Self::F.free_receipt, FreeReceiptHeader::F.warehouse)
    )]
    pub warehouse: Ref<Warehouse>,
    #[field(
        label = "Підтвердний документ",
        hint = "Накладна на повернення, акт, лист постачальника"
    )]
    pub supporting_document: Option<String>,
}

/// A goods row: the item, the quantity and its estimated cost.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct FreeReceiptReturnLine {
    #[field(label = "Номенклатура", meta = stock_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    #[field(
        label = "Сума за собівартістю",
        read_only,
        hint = "Оцінка за даними обліку на дату документа; остаточну собівартість розраховує проведення"
    )]
    pub amount: Option<Amount>,
}

/// The tables of «Повернення безоплатно отриманих запасів».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct FreeReceiptReturnTables {
    #[table(label = GOODS_LABEL)]
    pub goods: Vec<FreeReceiptReturnLine>,
}

/// «Повернення безоплатно отриманих запасів».
pub struct FreeReceiptReturnType;

/// The quantity and the income of the receipt `base` by item (its rows at the fair value).
fn received(base: &Document) -> Result<BTreeMap<Id, (Qty, Amount)>> {
    let l = FreeReceiptLine::F;
    let mut out: BTreeMap<Id, (Qty, Amount)> = BTreeMap::new();
    for row in base.rows(FreeReceiptTables::F.goods.name()) {
        let (Some(item), Some(qty), Some(price)) =
            (row.read(l.item)?, row.read(l.qty)?, row.read(l.fair_value)?)
        else {
            continue;
        };
        let e = out.entry(item.id()).or_insert((Qty::ZERO, Amount::ZERO));
        e.0 += qty;
        e.1 += price * qty;
    }
    Ok(out)
}

/// Fills the cost of the rows with the estimate of what the posting takes, the units of the receipt
/// first (a row with nothing to estimate is cleared), and returns the total.
fn estimate_from_receipt(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    doc: &mut Document,
) -> Result<Amount> {
    let (h, l) = (FreeReceiptReturnHeader::F, FreeReceiptReturnLine::F);
    let warehouse = doc.header.read(h.warehouse)?;
    let base = doc.header.read(h.free_receipt)?;
    let exclude = (doc.seq > 0).then_some(AnyDocRef(doc.id));
    let (org, at) = (doc.org, stock_moment(doc));
    let rows = doc.rows_mut(FreeReceiptReturnTables::F.goods.name());
    let mut known = Vec::new();
    for (i, row) in rows.iter_mut().enumerate() {
        // The row check of the save refuses a damaged item or quantity; there is no estimate of it.
        match (warehouse, row.read(l.item), row.read(l.qty)) {
            (Some(w), Ok(Some(item)), Ok(Some(qty))) => {
                known.push((i, (StockKey::new(w, item), qty)));
            }
            _ => clear(row, l.amount),
        }
    }
    let (at_rows, lines): (Vec<usize>, Vec<_>) = known.into_iter().unzip();
    let batch = base.map_or_else(String::new, |b| b.id().to_string());
    let costs = preview_batch_issues(ctx, &org, at, &batch, &lines, exclude.as_ref())?;
    let rows = doc.rows_mut(FreeReceiptReturnTables::F.goods.name());
    let mut total = Amount::ZERO;
    for (i, cost) in at_rows.into_iter().zip(costs) {
        if let Some(row) = rows.get_mut(i) {
            row.write(l.amount, cost);
        }
        total += cost;
    }
    Ok(total)
}

/// The income of the receipt on `account` with the income item `item`, reversed up to `limit`.
fn reversed(account: &str, item: Id, limit: Amount) -> ReverseIncome {
    ReverseIncome {
        account: account.to_string(),
        sub: Some(item.to_string()),
        limit,
    }
}

/// The expense item of the cost of the returned stock.
fn expense_item(ctx: &PostingCtx<'_>) -> Result<Ref<ExpenseItem>> {
    items::FREE_RECEIPT_RETURN.find(ctx)?.ok_or_else(|| {
        Error::internal("немає статті витрат «Повернення безоплатно отриманих запасів»")
    })
}

impl DocumentType for FreeReceiptReturnType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            FreeReceiptReturn::CODE,
            "Повернення безоплатно отриманих запасів",
            "Повернення безоплатно отриманих запасів",
        )
        .total_labels(&[total_labels::TOTAL])
        .moves(&[StockRecord::CODE])
        .number_prefix("ПБО-")
        .printable()
        .based_on_type::<FreeReceipt>()
        .base_date(
            BaseDate::consumes("повертають запаси, отримані цим документом")
                .field(FreeReceiptReturnHeader::F.free_receipt.name())
                .message("Документ «{base}» пізніший за дату повернення {date}. Оберіть отримання не пізніше {date} або змініть дату повернення."),
        )
        .base_side(
            BaseSide::header(FreeReceiptReturnHeader::F.donor.name())
                .base_field(FreeReceiptHeader::F.donor.name())
                .fixed()
                .message("Запаси за документом «{base}» передав «{expected}», а не «{value}»"),
        )
        .capability(module_sdk_ledger::Cap::Basis(BasisDeal::Fills))
        .header_of::<FreeReceiptReturnHeader>()
        .tables_of::<FreeReceiptReturnTables>()
    }

    fn based_on_check(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        src: &Document,
    ) -> Result<BasedOnCheck> {
        Ok(if src.is_posted() {
            BasedOnCheck::available()
        } else {
            BasedOnCheck::available()
                .needs_post()
                .reason("Повернення складається за проведеним безоплатним отриманням")
        })
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let total = estimate_from_receipt(ctx, doc)?;
        doc.totals.write(IssueTotals::F.total, total);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = FreeReceiptReturnHeader::read(&doc.header)?;
        let goods = FreeReceiptReturnTables::read(&doc.tables)?.goods;
        let base = ctx.document(&h.free_receipt.id())?;
        let received = received(&base)?;
        let methods = ItemMethods::of(&ctx.policy()?)?;
        let stock = StockAccounts::for_posting(ctx)?;
        let chart = ctx.chart()?;
        let past = free_returns::of_past_year(&base, doc);
        let (income, income_item) = super::free_receipt::income_of(ctx, &base)?;
        let expense = expense_item(ctx)?;
        let donor = ctx.repr(&h.donor.id().to_string())?;
        let content = format!(
            "Повернення безоплатно отриманих запасів {}: {donor}",
            doc.number
        );
        let mut set = MovementSet::new();
        for (i, row) in goods.iter().enumerate() {
            let debit = acc::OTHER_OPERATING_EXPENSE_ITEMS.account();
            let mut request = CostingRequest::of_stock(h.warehouse, row.item, row.qty, debit)
                .dr_by_kind(&chart, [(ExpenseItem::CODE, expense.id())])
                .cr_account(&stock.of(ctx, &row.item.id())?)
                .content(content.clone())
                .line(cost_columns::cost_line(goods.len(), i, 0)?);
            if methods.of_item(ctx.reads(), row.item)? == InventoryMethod::Fifo {
                request = request.attr_value(BATCH, json!(base.id));
            }
            // The income of the returned units: their share of the income of the receipt.
            if !past && let Some((qty, amount)) = received.get(&row.item.id()) {
                let limit = row.qty.share_of(*qty, *amount);
                request = reversed(income.code(), income_item.id(), limit).on(request);
            }
            set.cost(request);
        }
        Ok(set)
    }
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(FreeReceiptReturnType)
        .print(print::free_receipt_return_act::FreeReceiptReturnAct)
        .moves_stock()
        .typed::<FreeReceiptReturn>()
        .invariants()
        .based_on::<FreeReceipt>();
}

/// Invariants: the goods rows, a warehouse that is not a shop at sale prices, a posted receipt, and
/// no more of an item than the receipt has left.
impl DocInvariants for FreeReceiptReturn {
    type Reading = DocDraft<FreeReceiptReturn>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = FreeReceiptReturnHeader::F;
        let l = FreeReceiptReturnLine::F;
        let goods = FreeReceiptReturnTables::F.goods;
        let rows: Vec<GoodsRow> = doc
            .tables
            .goods
            .iter()
            .map(|r| GoodsRow {
                item: r.item,
                qty: r.qty,
            })
            .collect();
        check_goods_rows(ctx, goods, (l.item, l.qty), &rows, errors)?;
        refuse_sale_store(ctx, &doc.doc.org, f.warehouse, doc.header.warehouse, errors)?;
        let Some(base) = doc.header.free_receipt else {
            return Ok(());
        };
        let base = ctx.document(&base.id())?;
        if !base.is_posted() {
            errors.push(
                f.free_receipt
                    .error("отримання не проведено: проведіть його або оберіть інше"),
            );
            return Ok(());
        }
        free_returns::check_left(ctx, (&doc.doc, &base), goods, l.qty, &rows, &WORDS, errors)
    }
}

/// «Повернення» на підставі «Безоплатного отримання»: what has not been returned yet.
impl FromBasis<FreeReceipt> for FreeReceiptReturn {
    fn from_basis(
        basis: &DocDraft<FreeReceipt>,
        taken: &Taken,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let f = FreeReceiptReturnHeader::F;
        doc.header.write(f.free_receipt, Link::new(basis.doc.id));
        if let Some(d) = basis.header.donor {
            doc.header.write(f.donor, d);
        }
        if let Some(w) = basis.header.warehouse {
            doc.header.write(f.warehouse, w);
        }
        let left =
            taken.rest(|took| free_returns::left(&basis.doc, took, FreeReceiptReturn::CODE))?;
        *doc.rows_mut(FreeReceiptReturnTables::F.goods.name()) =
            free_returns::rows_left(&basis.doc, left.get())?;
        Ok(left.map(|_| ()))
    }
}
