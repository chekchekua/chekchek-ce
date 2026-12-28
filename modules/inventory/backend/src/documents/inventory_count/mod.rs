//! «Інвентаризація товарів» (`inventory.count`): book quantities against counted ones. The
//! document has no movements; shortages are written off and surpluses are taken into stock by
//! documents entered «на підставі» it (`inventory.stock_writeoff`, `inventory.stock_surplus`).

/// Print forms of the document.
pub mod print {
    pub mod count_comparison;
    pub(crate) mod count_rows;
    pub mod inventory_list;
}

mod book_changes;
mod fill;
mod over_recorded;

pub(crate) use book_changes::{changed_notice, check_results, refuse_changed, results_warning};
pub use fill::fill_count;
pub(crate) use over_recorded::excess_notice;

use std::collections::HashMap;

use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kinds::{Employee, Item, Warehouse};
use module_sdk_ledger::meta::{PartyMeta, PartyRole};
use module_sdk_ledger::people::{CommissionMember, MVO_ON, check_commission};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, Kind, Ref, TypedRow,
};

use super::common::{GOODS_LABEL, clear, path, row_msg, stock_item};
use crate::model::accounts::refuse_sale_store;
use crate::queries::book_balances::WarehouseBooks;

module_sdk_ledger::document_kind!(
    /// «Інвентаризація товарів».
    pub InventoryCount = "inventory.count"
);
module_sdk_ledger::typed_document!(
    InventoryCount => header = InventoryCountHeader, tables = InventoryCountTables, totals = CountTotals
);

/// RPC method of the form command «Заповнити за обліковими залишками».
pub const FILL_COUNT: &str = "inventory.count.fill";
/// RPC method of the form command «Оновити облікову кількість».
pub const REFRESH_COUNT: &str = "inventory.count.refresh";

/// The person whose stock is counted. The condition is soft: a count is due when the person changes
/// (Положення № 879 розд. I п. 7), and what a dismissed employee had is still recorded on them.
fn counted_person(f: FieldMeta) -> FieldMeta {
    f.worded(
        module_sdk_ledger::Visibility::fop(),
        None,
        Some("Порожньо — відповідає працівник з картки складу, а без нього сам підприємець"),
    )
    .party(PartyMeta::of(PartyRole::MATERIALLY_RESPONSIBLE).extra()).choice(
        MVO_ON
            .by_context(ChoiceContextKey::Date)
            .soft()
            .message("«{value}» не працює в організації на дату документа за трудовим договором чи гіг-контрактом: перевірте, чи запаси справді обліковуються за цією особою"),
    )
}

/// The header of «Інвентаризація товарів»: the warehouse being counted and its materially
/// responsible person (Положення № 879: the commission signs the list, and this person gives the
/// receipts), [`counted_person`]; if blank, the person on the warehouse card is used. The order of the
/// count is printed in the list and in the acts of its results. The commission is the table of the core ([`InventoryCountTables::commission`]).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct InventoryCountHeader {
    #[field(key, label = "Склад")]
    pub warehouse: Ref<Warehouse>,
    #[field(label = "Матеріально відповідальна особа", meta = counted_person)]
    pub responsible: Option<Ref<Employee>>,
    #[field(
        label = "Номер наказу про інвентаризацію",
        hint = "Розпорядчий документ керівника про інвентаризацію (Положення № 879, розд. II п. 1)",
        facet = "Підстава"
    )]
    pub order_number: Option<String>,
    #[field(label = "Дата наказу", facet = "Підстава")]
    pub order_date: Option<Date>,
}

/// A row of a count: the item, the counted quantity and what the recalculation shows of the
/// book balance.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CountRow {
    #[field(label = "Номенклатура", meta = stock_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість за обліком", read_only)]
    pub book_qty: Option<Qty>,
    #[field(label = "Кількість фактична")]
    pub actual_qty: Qty,
    #[field(label = "Відхилення", read_only)]
    pub diff_qty: Option<Qty>,
    /// The unit cost of the book balance. Without one it is the last unit cost the item had in the
    /// warehouse, as a hint for the value of the surplus (never the sale price of the card), or
    /// zero for an item that never had one.
    #[field(
        label = "Собівартість одиниці",
        read_only,
        hint = "За обліковим залишком складу; без залишку — остання облікова собівартість одиниці (підказка для оцінки лишку), 0 — товар у складі не обліковувався"
    )]
    pub price: Option<Price>,
    #[field(label = "Сума за обліком", read_only)]
    pub book_amount: Option<Amount>,
    #[field(label = "Сума відхилення", read_only)]
    pub diff_amount: Option<Amount>,
}

/// The table parts of «Інвентаризація товарів».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct InventoryCountTables {
    #[table(label = GOODS_LABEL)]
    pub goods: Vec<CountRow>,
    /// The commission that counts and signs the list: employee records with the chairman
    /// (`people::commission`; Положення № 879).
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<CommissionMember>,
}

/// The totals of a count: the book value, the shortages and the surpluses.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct CountTotals {
    #[field(no_meta)]
    pub book_amount: Option<Amount>,
    #[field(no_meta)]
    pub shortage_amount: Option<Amount>,
    #[field(no_meta)]
    pub surplus_amount: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// «Інвентаризація товарів».
pub struct InventoryCountType;

/// A validated line of a count.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CountLine {
    pub item: Ref<Item>,
    pub book_qty: Qty,
    pub actual_qty: Qty,
    /// `actual − book`: negative is a shortage, positive a surplus.
    pub diff: Qty,
    /// The value of a unit in the comparison sheet: the unit cost of the book balance, or the last
    /// one the item had there ([`WarehouseBooks::unit_cost`]; zero for an item that never had one).
    pub price: Price,
}

/// The materially responsible person of a count: the one in its field, otherwise of the warehouse.
/// The list and the acts on its basis print this person, and it is never on the commission.
pub(crate) fn responsible_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
    warehouse: Option<Ref<Warehouse>>,
) -> Result<Option<Ref<Employee>>> {
    match count.header.read(InventoryCountHeader::F.responsible)? {
        Some(own) => Ok(Some(own)),
        None => module_sdk_ledger::people::warehouse_mvo(ctx, warehouse),
    }
}

/// Validated lines of a count (used when entering documents on its basis).
pub(crate) fn count_lines(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
) -> Result<Vec<CountLine>> {
    let f = InventoryCountHeader::F;
    let warehouse = count
        .header
        .read(f.warehouse)?
        .ok_or_else(|| Error::field(f.warehouse.name(), "В інвентаризації не вказано склад"))?;
    let goods = InventoryCountTables::F.goods;
    let rows = count.table_draft(goods).strict()?;
    let r = CountRow::F;
    let mut errors = Vec::new();
    let mut seen: HashMap<Ref<Item>, usize> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(item) = row.item else {
            errors.push(FieldError::new(
                path(goods, i, r.item),
                row_msg(i, "не заповнено поле «Номенклатура»"),
            ));
            continue;
        };
        if let Some(first) = seen.insert(item, i) {
            errors.push(FieldError::new(
                path(goods, i, r.item),
                row_msg(
                    i,
                    &format!(
                        "номенклатура «{}» уже є в рядку {}",
                        ctx.repr(&item.id().to_string())?,
                        first + 1
                    ),
                ),
            ));
        }
        match row.actual_qty {
            None => errors.push(FieldError::new(
                path(goods, i, r.actual_qty),
                row_msg(i, "не заповнено фактичну кількість"),
            )),
            Some(q) if q.is_negative() => errors.push(FieldError::new(
                path(goods, i, r.actual_qty),
                row_msg(i, "фактична кількість не може бути від'ємною"),
            )),
            Some(_) => {}
        }
    }
    // The commission signs the results. A count is never posted, so the rules of the commission are
    // checked here, where the count becomes the basis of the acts, together with the goods rows.
    // The materially responsible person, who gives the receipt (Положення № 879 розд. II п. 2.4),
    // must never be on it: the one named in the count, or else the warehouse's (as the list
    // prints).
    let commission = InventoryCountTables::F.commission;
    let mvo = responsible_of(ctx, count, Some(warehouse))?;
    check_commission(
        commission,
        &count.table_draft(commission).strict()?,
        mvo,
        &mut errors,
    );
    Error::check(errors)?;
    let stock = WarehouseBooks::of(count, warehouse);
    let books = stock.balances(ctx)?;
    let mut out = Vec::new();
    for row in count.table(goods)? {
        // saturate: an item with no book stock: zero book quantity and amount, so the count is all surplus
        let book = books.get(&row.item).copied().unwrap_or_default();
        out.push(CountLine {
            item: row.item,
            book_qty: book.0,
            actual_qty: row.actual_qty,
            diff: row.actual_qty - book.0,
            price: match row.price {
                // The value of the approved sheet (розд. II п. 20 абз. 2).
                Some(price) if book.0.is_positive() => price,
                Some(_) | None => stock.unit_cost(ctx, row.item, book)?,
            },
        });
    }
    Ok(out)
}

impl DocumentType for InventoryCountType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            InventoryCount::CODE,
            "Інвентаризація товарів",
            "Інвентаризації товарів")
.total_labels(&[("bookAmount", "За обліком"), ("shortageAmount", "Нестача"), ("surplusAmount", "Надлишок")])
.total_duplicate("total", "Усього", "bookAmount")
        .number_prefix("ІН-")
        .not_postable()
        .printable()
        .command(
            DocumentCommand::new(FILL_COUNT, "Заповнити за обліковими залишками")
                .hint("Додає всі товари з обліковим залишком на складі на дату інвентаризації; фактична кількість нових рядків дорівнює обліковій")
                .needs(&[InventoryCountHeader::F.warehouse.name()]),
        )
        .command(book_changes::refresh_command())
        .header_of::<InventoryCountHeader>()
        .tables_of::<InventoryCountTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // A count is never posted, and saving a draft does not run `validate`, so a shop at sale
        // prices is rejected here: its goods are counted with the documents of the retail module.
        let f = InventoryCountHeader::F;
        let warehouse = doc.header.read(f.warehouse)?;
        let mut refusal = Vec::new();
        refuse_sale_store(ctx, &doc.org, f.warehouse, warehouse, &mut refusal)?;
        Error::check(refusal)?;
        let stock = warehouse.map(|w| WarehouseBooks::of(doc, w));
        let books = match &stock {
            Some(s) => s.balances(ctx)?,
            None => HashMap::new(),
        };
        let r = CountRow::F;
        let mut book_total = Amount::ZERO;
        let mut shortage = Amount::ZERO;
        let mut surplus = Amount::ZERO;
        let rows = doc
            .tables
            .entry(InventoryCountTables::F.goods.name().to_string())
            .or_default();
        for row in rows.iter_mut() {
            // A row without an item has no book figures, so they are cleared.
            let Some(item) = row.read(r.item)? else {
                clear(row, r.book_qty);
                clear(row, r.diff_qty);
                clear(row, r.price);
                clear(row, r.book_amount);
                clear(row, r.diff_amount);
                continue;
            };
            // saturate: an item with no book stock: zero book quantity and amount, so the count is all surplus
            let (book_qty, book_amount) = books.get(&item).copied().unwrap_or_default();
            let price = match &stock {
                Some(s) => s.unit_cost(ctx, item, (book_qty, book_amount))?,
                None => Price::ZERO,
            };
            row.write(r.book_qty, book_qty);
            row.write(r.book_amount, book_amount);
            row.write(r.price, price);
            book_total += book_amount;
            // A blank actual quantity means not counted yet, so there is no difference.
            match row.read(r.actual_qty)? {
                Some(actual) => {
                    let diff = actual - book_qty;
                    let diff_amount = price * diff;
                    row.write(r.diff_qty, diff);
                    row.write(r.diff_amount, diff_amount);
                    if diff_amount.is_negative() {
                        shortage -= diff_amount;
                    } else {
                        surplus += diff_amount;
                    }
                }
                None => {
                    clear(row, r.diff_qty);
                    clear(row, r.diff_amount);
                }
            }
        }
        let t = CountTotals::F;
        doc.totals.write(t.book_amount, book_total);
        doc.totals.write(t.shortage_amount, shortage);
        doc.totals.write(t.surplus_amount, surplus);
        doc.totals.write(t.total, book_total);
        Ok(())
    }

    /// The form of a count whose book figures changed after its last save warns: its comparison
    /// sheet no longer matches the books, and the results «на підставі» are refused until it is
    /// refreshed.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => out.notices(changed_notice(ctx, doc)?),
            Phase::Commit | Phase::Withdraw => return Ok(()),
        };
        Ok(())
    }
}

/// Invariants of «Інвентаризація товарів» (`module_sdk_ledger::typed::DocInvariants`): not a shop
/// at sale prices, at least one row, an item and an actual quantity in every row (the checks of
/// [`count_lines`]), and the rows of the commission
/// (`module_sdk_ledger::people::check_commission`).
impl DocInvariants for InventoryCount {
    type Reading = DocDraft<InventoryCount>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        _errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let f = InventoryCountHeader::F;
        let mut refusal = Vec::new();
        refuse_sale_store(
            ctx,
            &doc.doc.org,
            f.warehouse,
            doc.header.warehouse,
            &mut refusal,
        )?;
        Error::check(refusal)?;
        let goods = InventoryCountTables::F.goods;
        if doc.tables.goods.is_empty() {
            return Err(Error::field(
                goods.name(),
                "Додайте хоча б один рядок товарів або заповніть інвентаризацію за залишками",
            ));
        }
        // Checks the rows of the goods and of the commission (`count_lines`).
        count_lines(ctx, &doc.doc).map(|_| ())
    }
}

/// Registers the document type with its print forms (the inventory list is the default one).
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(InventoryCountType)
        .print(print::inventory_list::InventoryList)
        .print(print::count_comparison::CountComparison)
        // The counts of a warehouse are read by the index of the references (the natural loss of a
        // write-off, `stock_writeoff::natural_loss`).
        .typed::<InventoryCount>()
        .invariants();
}
