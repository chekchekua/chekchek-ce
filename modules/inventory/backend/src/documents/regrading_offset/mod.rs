//! «Залік пересортиці» (`inventory.regrading_offset`): a surplus of one item and a shortage of
//! another item of the same offset group, found by one count, are offset in the same quantity
//! (Положення про інвентаризацію, наказ Мінфіну від 02.09.2014 № 879, розд. IV п. 5; the offset
//! comes before the natural loss, п. 4 абз. 4).
//!
//! A pair is the shortage item, the surplus item and the quantity offset. The surplus is received
//! at the accounting price of the count (МР № 2 п. 2.14) against the cost of the shortage written
//! off (the costing provider: a receipt at a fixed amount, `receiveAs.fixed`):
//!
//! * Дт 281 [надлишок] Кт 281 [нестача]: the smaller of the two;
//! * if the cost of the shortage is higher, the difference without culprits is a shortage beyond
//!   the norms: Дт 947 [Нестачі] Кт 281 [нестача], the VAT liabilities of п. 198.5 «г» ПКУ by the
//!   mark (the calculator `inventory.regrading`) and Дт 072 (П(С)БО 9 п. 27);
//! * if the surplus is worth more, it goes «на збільшення даних обліку відповідних запасів та
//!   доходів»: Дт 281 [надлишок] Кт 719 [Оприбуткування лишків].
//!
//! With unequal quantities (handled this way temporarily, the question is open) the offset is made
//! for the smaller quantity («в тотожній кількості» is the condition on the quantity offset). The
//! rest of the shortage or of the surplus is written off or received «на підставі» the count by the
//! general rules; those documents take only what the offsets of the count left.

/// Print forms of the document.
pub mod print {
    pub mod regrading_act;
}

use crate::rules::notices::InventoryNotice;
use module_sdk_ledger::app::ByDocType;
use module_sdk_ledger::caps::BasisDeal;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::registers::attrs;
use module_sdk_ledger::vat::VatRates;
use module_sdk_ledger::vat::conditional;
use std::collections::HashMap;

use module_sdk_ledger::core_catalogs::{IncomeItem, Warehouse};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kinds::{ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventRecord;
use module_sdk_ledger::stock::MovesStock;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, FieldSet, FromBasis, Kind, NoFields, Ref,
    Remainder, TableSet, Taken, TypedRow,
};

use super::inventory_count::{self, InventoryCount, InventoryCountHeader};
use crate::extensions::item::group_of;
use crate::model::accounts::StockAccounts;
use crate::queries::book_balances::WarehouseBooks;

module_sdk_ledger::document_kind!(
    /// «Залік пересортиці».
    pub RegradingOffset = "inventory.regrading_offset"
);
module_sdk_ledger::typed_document!(
    RegradingOffset => header = RegradingOffsetHeader, tables = RegradingOffsetTables, totals = NoFields
);

/// The header of «Залік пересортиці».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct RegradingOffsetHeader {
    #[field(label = "Склад")]
    pub warehouse: Ref<Warehouse>,
    /// The VAT liabilities of the difference that is a shortage beyond the norms (п. 198.5 «г»
    /// ПКУ; set by the program for a VAT payer).
    #[field(
        label = "Нараховувати ПЗ з ПДВ (п. 198.5 ПКУ)",
        // A VAT payer's on the document date.
        applies = module_sdk_ledger::Visibility::flag(module_sdk_ledger::ProfileFlag::VatPayer),
        hint = "Сумова різниця нестачі без винних — як нестача понад норми природного убутку (Положення № 879, розд. IV п. 5): ПЗ з ПДВ і зведена податкова накладна типу 13. Позначка стоїть сама, її можна зняти — тоді попередження",
        derived(crate::documents::derived::REGRADING_CONDITIONAL_SUPPLY, &["date"])
    )]
    pub conditional_supply: Option<bool>,
}

/// A pair of the offset: the item short, the item in surplus and the quantity offset.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct RegradingPair {
    #[field(label = "Нестача: номенклатура", meta = crate::documents::common::stock_item)]
    pub shortage_item: Ref<Item>,
    #[field(label = "Надлишок: номенклатура", meta = crate::documents::common::stock_item)]
    pub surplus_item: Ref<Item>,
    #[field(
        label = "Кількість",
        hint = "Тотожна кількість (Положення № 879, розд. IV п. 5); за нерівних кількостей — менша з двох, решту списують чи оприбутковують на підставі інвентаризації"
    )]
    pub qty: Qty,
}

/// The tables of «Залік пересортиці».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct RegradingOffsetTables {
    #[table(label = "Пари заліку")]
    pub pairs: Vec<RegradingPair>,
}

/// The warning for an offset whose difference is a shortage while the VAT mark is off.
pub const UNMARKED_WARNING: &str = "Позначку «Нараховувати ПЗ з ПДВ» знято. Сумова різниця нестачі без винних — як нестача понад норми природного убутку (Положення № 879, розд. IV п. 5), тобто використання не в господарській діяльності (пп. «г» п. 198.5 ПКУ): ПЗ з ПДВ і зведена ПН типу 13";

/// «Залік пересортиці».
pub struct RegradingOffsetType;

impl DocumentType for RegradingOffsetType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            RegradingOffset::CODE,
            "Залік пересортиці",
            "Залік пересортиці",
        )
        .moves(&[StockRecord::CODE, VatEventRecord::CODE])
        .number_prefix("ЗП-")
        .printable()
        .based_on_type::<InventoryCount>()
        // The count only fills the warehouse and the rows: it names no deal.
        .capability(module_sdk_ledger::Cap::Basis(BasisDeal::Fills))
        .base_date(BaseDate::consumes(
            "зараховують лишки й нестачі, виявлені цією інвентаризацією",
        ))
        .base_side(
            BaseSide::header(RegradingOffsetHeader::F.warehouse)
                .fixed()
                .message("Документ введено на підставі «{base}» складу «{expected}»: він зараховує пересортицю саме цієї інвентаризації, а не складу «{value}»"),
        )
        .header_of::<RegradingOffsetHeader>()
        .tables_of::<RegradingOffsetTables>()
    }

    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let f = RegradingOffsetHeader::F;
        if doc.header.read(f.conditional_supply)? == Some(false)
            && ctx.is_vat_payer(&doc.org, doc.date)?
            && !doc.rows(RegradingOffsetTables::F.pairs.name()).is_empty()
        {
            out.notice(
                Notice::new(InventoryNotice::RegradingWithoutVat, UNMARKED_WARNING)
                    .at(f.conditional_supply.name()),
            );
        }
        Ok(())
    }

    /// The warning of an offset whose count no longer matches the books.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase == Phase::Commit && out.shows_warnings() {
            out.notices(inventory_count::results_warning(ctx, doc)?);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = RegradingOffsetHeader::read(&doc.header)?;
        let pairs = RegradingOffsetTables::read(&doc.tables)?.pairs;
        let count = base_count(ctx, doc)?.ok_or_else(|| Error::business(NO_COUNT))?;
        let lines = count_figures(ctx, &count)?;
        let stock = StockAccounts::for_posting(ctx)?;
        let shortage = ExpenseItem::SHORTAGE.find(ctx)?.map(|i| i.id());
        let income = IncomeItem::SURPLUS.find(ctx)?.map(|i| i.id());
        // saturate: a blank mark is off (the fill sets it)
        let vat = h.conditional_supply.unwrap_or(false) && ctx.is_vat_payer(&doc.org, doc.date)?;
        // The rate of an item without one on its card: the basic rate on the date of the offset.
        let rates = VatRates::on(ctx, doc.date)?;
        let mut set = MovementSet::new();
        for (i, pair) in pairs.iter().enumerate() {
            let price = lines
                .get(&pair.surplus_item)
                // saturate: an item missing from the count has no price: the check refuses the pair
                .map_or(Price::ZERO, |l| l.price);
            // The surplus at the accounting price of the count (МР № 2 п. 2.14).
            let surplus = price * pair.qty;
            let received = stock.of(ctx, &pair.surplus_item.id())?.into_account();
            let location = [h.warehouse.to_string()];
            let mut place = module_sdk_ledger::stock::ReceiveAttr {
                place: module_sdk_ledger::stock::PlaceAttr {
                    register: StockRecord::CODE,
                    location: &location,
                },
                item: pair.surplus_item.id(),
                qty: pair.qty,
                plus: Amount::ZERO,
            }
            .value();
            let fixed = module_sdk_ledger::stock::FixedAttr {
                amount: surplus,
                loss_account: module_sdk_ledger::acc::SHORTAGES_AND_SPOILAGE.code(),
                loss_sub: &[shortage],
                income_account: module_sdk_ledger::acc::OTHER_OPERATING_INCOME_ITEMS.code(),
                income_sub: &[income],
            }
            .value();
            if let Some(obj) = place.as_object_mut() {
                obj.insert(module_sdk_ledger::stock::FIXED.to_string(), fixed);
            }
            let mut attrs = serde_json::Map::new();
            attrs.insert(module_sdk_ledger::stock::RECEIVE_AS.to_string(), place);
            if vat {
                attrs.insert(
                    crate::calculators::inventory_regrading::ATTR.to_string(),
                    attrs::to_value(&crate::calculators::inventory_regrading::VatMark {
                        // Uses the shared rule for the rate of an item
                        // (`module_sdk_ledger::vat::item_rate`).
                        rate: module_sdk_ledger::vat::item_rate_of(
                            ctx,
                            pair.shortage_item,
                            &rates,
                        )?,
                    }),
                );
            }
            let request =
                CostingRequest::of_stock(h.warehouse, pair.shortage_item, pair.qty, received)
                    .cr_account(&stock.of(ctx, &pair.shortage_item.id())?)
                    .content(format!("Залік пересортиці {}", doc.number))
                    .line(i64::try_from(i + 1).map_err(|_| Error::internal("забагато рядків"))?)
                    .attrs(Value::Object(attrs));
            set.cost(request);
        }
        Ok(set)
    }
}

/// The message for an offset without its count.
pub const NO_COUNT: &str = "Залік пересортиці робиться лише за інвентаризацією (Положення № 879, розд. IV п. 5): введіть документ на підставі інвентаризації";

/// The count a document is entered «на підставі» (`None` for another base document or none).
pub fn base_count(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Document>> {
    let Some(base) = doc.based_on else {
        return Ok(None);
    };
    Ok(ctx
        .document_opt(&base)?
        .filter(|d| d.doc_type == InventoryCount::CODE))
}

/// The figures of an item of a count: the difference (negative is a shortage) and the unit cost of
/// the book balance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CountFigure {
    pub diff: Qty,
    pub price: Price,
}

/// The figures of the items of a count.
pub fn count_figures(
    ctx: &dyn PostingReads,
    count: &Document,
) -> Result<HashMap<Ref<Item>, CountFigure>> {
    let Some(warehouse) = count.header.read(InventoryCountHeader::F.warehouse)? else {
        return Ok(HashMap::new());
    };
    let stock = WarehouseBooks::of(count, warehouse);
    let books = stock.balances(ctx)?;
    let mut out = HashMap::new();
    for row in count
        .table_draft(super::inventory_count::InventoryCountTables::F.goods)
        .strict()?
    {
        let (Some(item), Some(actual)) = (row.item, row.actual_qty) else {
            continue;
        };
        // saturate: an item without a book balance has none
        let book = books.get(&item).copied().unwrap_or_default();
        let price = stock.unit_cost(ctx, item, book)?;
        out.insert(
            item,
            CountFigure {
                diff: actual - book.0,
                // An item without a cost in the warehouse has the value the count was saved with: a
                // new count keeps zero (the check refuses the pair), and a count of an earlier
                // version keeps its value, so a repost of its offset changes nothing.
                price: match row.price {
                    Some(kept) if price.is_zero() => kept,
                    Some(_) | None => price,
                },
            },
        );
    }
    Ok(out)
}

/// The quantity offset per item.
pub type Offsets = HashMap<Ref<Item>, Qty>;

/// What the posted offsets of a count took: per item, the quantity of its shortage offset and the
/// quantity of its surplus offset (the document `except` left out).
pub fn offsets_of(
    ctx: &dyn PostingReads,
    count: &Document,
    except: Option<Id>,
) -> Result<(Offsets, Offsets)> {
    let f = DocFilter {
        org: Some(count.org),
        types: Some(vec![RegradingOffset::CODE.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        from: Some(count.date),
        ..Default::default()
    };
    let docs: Vec<Document> = ctx
        .all_documents(&f)?
        .into_iter()
        .filter(|d| Some(d.id) != except && !d.deletion_mark && d.based_on == Some(count.id))
        .collect();
    offsets_in(&docs)
}

/// What the posted offsets among `docs` took: per item, the quantity offset from its shortage and
/// the quantity offset from its surplus. [`offsets_of`] and the remainder of a count «на підставі»
/// (the documents that took from it, `module_sdk_ledger::typed::Taken`) share this one calculation.
pub fn offsets_in(docs: &[Document]) -> Result<(Offsets, Offsets)> {
    let mut short: HashMap<Ref<Item>, Qty> = HashMap::new();
    let mut surplus: HashMap<Ref<Item>, Qty> = HashMap::new();
    for d in docs.iter().filter(|d| d.doc_type == RegradingOffset::CODE) {
        for p in d.table_draft(RegradingOffsetTables::F.pairs).strict()? {
            let (Some(a), Some(b), Some(q)) = (p.shortage_item, p.surplus_item, p.qty) else {
                continue;
            };
            *short.entry(a).or_insert(Qty::ZERO) += q;
            *surplus.entry(b).or_insert(Qty::ZERO) += q;
        }
    }
    Ok((short, surplus))
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(RegradingOffsetType)
        .print(print::regrading_act::RegradingAct)
        .moves_stock()
        .typed::<RegradingOffset>()
        .invariants()
        .based_on::<InventoryCount>();
    // The consolidated tax invoice of type 13 takes the shortage items of the pairs.
    let rows: conditional::SupplyRows = supply_rows;
    m.contribute::<conditional::ConditionalSupplyRows>(ByDocType::of::<RegradingOffset>(rows));
}

/// A goods row of a conditional supply (`module_sdk_ledger::vat::conditional::SupplyRows`: `item`
/// and `qty`).
#[derive(DocFields, Debug, Clone, PartialEq)]
struct SupplyRow {
    #[field(no_meta)]
    item: Option<Ref<Item>>,
    #[field(no_meta, default)]
    qty: Qty,
}

/// The goods of the conditional supply of an offset: the shortage items of its pairs.
fn supply_rows(_ctx: &dyn module_sdk_ledger::PostingReads, doc: &Document) -> Result<Vec<Row>> {
    let mut out = Vec::new();
    for p in doc.table_draft(RegradingOffsetTables::F.pairs).strict()? {
        let mut row = Row::new();
        SupplyRow {
            item: p.shortage_item,
            // saturate: a blank quantity is zero
            qty: p.qty.unwrap_or(Qty::ZERO),
        }
        .write(&mut row);
        out.push(row);
    }
    Ok(out)
}

/// «Залік пересортиці» на підставі «Інвентаризація товарів»: takes the warehouse and date of the
/// count; the accountant enters the pairs (which surplus offsets which shortage is the decision of
/// the commission).
impl FromBasis<InventoryCount> for RegradingOffset {
    fn from_basis(
        count: &DocDraft<InventoryCount>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        inventory_count::refuse_changed(ctx, &count.doc)?;
        doc.date = count.doc.date;
        doc.header
            .write_opt(RegradingOffsetHeader::F.warehouse, count.header.warehouse);
        doc.comment = format!("Залік пересортиці за інвентаризацією {}", count.doc.number);
        Ok(taken.whole())
    }
}

/// Why the shortage of `a` and the surplus of `b` cannot be offset: they are not of one offset
/// group (`None` if they are).
fn different_groups(ctx: &dyn PostingReads, a: Ref<Item>, b: Ref<Item>) -> Result<Option<String>> {
    let group = |item: Ref<Item>| -> Result<Option<String>> {
        match ctx.catalog_item_opt(&item.id())? {
            Some(c) => group_of(&c),
            None => Ok(None),
        }
    };
    let why = match (group(a)?, group(b)?) {
        (Some(ga), Some(gb)) if ga == gb => return Ok(None),
        (None, _) | (_, None) => "у товару не вказано групи заліку".to_string(),
        (Some(x), Some(y)) => format!("групи заліку «{x}» і «{y}»"),
    };
    Ok(Some(format!(
        "«{}» і «{}» не належать до однієї групи заліку пересортиці (Положення № 879, розд. IV п. 5 — запаси однакового найменування): {why}",
        ctx.repr(&a.id().to_string())?,
        ctx.repr(&b.id().to_string())?,
    )))
}

/// Invariants of «Залік пересортиці»: it is entered «на підставі» a count; every pair has two
/// different items of one offset group and a positive quantity not above what the count found short
/// of one and in surplus of the other, less what the other offsets of the count took (Положення
/// № 879, розд. IV п. 5).
impl DocInvariants for RegradingOffset {
    type Reading = DocDraft<RegradingOffset>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let table = RegradingOffsetTables::F.pairs;
        let l = RegradingPair::F;
        let reads = ctx;
        let Some(count) = base_count(reads, &doc.doc)? else {
            errors.push(FieldError::new(table.name(), NO_COUNT));
            return Ok(());
        };
        if doc.tables.pairs.is_empty() {
            errors.push(FieldError::new(
                table.name(),
                "Додайте хоча б одну пару заліку",
            ));
            return Ok(());
        }
        inventory_count::check_results(ctx, &doc.doc, errors)?;
        let figures = count_figures(reads, &count)?;
        let (mut short_used, mut surplus_used) = offsets_of(reads, &count, Some(doc.doc.id))?;
        let path = |i: usize, field: &str| format!("{}[{i}].{field}", table.name());
        for (i, p) in doc.tables.pairs.iter().enumerate() {
            let (Some(a), Some(b)) = (p.shortage_item, p.surplus_item) else {
                continue;
            };
            // saturate: a blank quantity is zero, which is rejected below
            let qty = p.qty.unwrap_or_default();
            let row = |msg: &str| format!("Пари заліку, рядок {}: {msg}", i + 1);
            if !qty.is_positive() {
                errors.push(FieldError::new(
                    path(i, l.qty.name()),
                    row("кількість заліку має бути більшою за нуль"),
                ));
                continue;
            }
            if a == b {
                errors.push(FieldError::new(
                    path(i, l.surplus_item.name()),
                    row("нестачу й надлишок того самого товару не зараховують — це не пересортиця"),
                ));
                continue;
            }
            if let Some(problem) = different_groups(ctx, a, b)? {
                errors.push(FieldError::new(
                    path(i, l.surplus_item.name()),
                    row(&problem),
                ));
                continue;
            }
            let short = figures
                .get(&a)
                // saturate: an item missing from the count has no shortage
                .map_or(Qty::ZERO, |f| -f.diff)
                .max_of(Qty::ZERO);
            let over = figures
                .get(&b)
                // saturate: an item missing from the count has no surplus
                .map_or(Qty::ZERO, |f| f.diff)
                .max_of(Qty::ZERO);
            let used_a = short_used.entry(a).or_insert(Qty::ZERO);
            let used_b = surplus_used.entry(b).or_insert(Qty::ZERO);
            if qty > short - *used_a {
                errors.push(FieldError::new(
                    path(i, l.qty.name()),
                    row(&format!(
                        "інвентаризація {} виявила нестачу «{}» {}, з неї вже зараховано {}",
                        count.number,
                        ctx.repr(&a.id().to_string())?,
                        module_sdk_ledger::format::qty(short),
                        module_sdk_ledger::format::qty(*used_a)
                    )),
                ));
            } else if qty > over - *used_b {
                errors.push(FieldError::new(
                    path(i, l.qty.name()),
                    row(&format!(
                        "інвентаризація {} виявила надлишок «{}» {}, з нього вже зараховано {}",
                        count.number,
                        ctx.repr(&b.id().to_string())?,
                        module_sdk_ledger::format::qty(over),
                        module_sdk_ledger::format::qty(*used_b)
                    )),
                ));
            }
            *used_a += qty;
            *used_b += qty;
            // An item missing from the count is refused above.
            if figures.get(&b).is_some_and(|f| !f.price.is_positive()) {
                errors.push(FieldError::new(
                    path(i, l.surplus_item.name()),
                    row(&format!(
                        "надлишок «{}» не має облікової оцінки — на цьому складі товар ще не обліковувався. Спишіть нестачу документом «Списання товарів», а надлишок оприбуткуйте документом «Оприбуткування лишків» за оцінкою комісії",
                        ctx.repr(&b.id().to_string())?
                    )),
                ));
            }
        }
        Ok(())
    }
}
