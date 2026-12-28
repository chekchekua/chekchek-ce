//! «Залік пересортиці в магазині» (`retail.regrading_offset`): a shortage of one item and a surplus
//! of another item of the same offset group, found by one count of a store (one materially
//! responsible person, one period), are offset against each other in the same quantity before the
//! natural loss is applied (Положення про інвентаризацію активів та зобов'язань, наказ Мінфіну від
//! 02.09.2014 № 879, розд. IV п. 4 абз. 4: «Норми природного убутку можуть застосовуватися лише …
//! після взаємозаліку нестач цінностей і лишків внаслідок пересортиці»; п. 5 — the conditions of
//! the offset).
//!
//! A pair is the item short, the item in surplus and the quantity offset. Both are valued at the
//! store's sale prices (the shortage as an issue at the accounting price, the surplus at the
//! current price, as the count values them); the smaller of the two is offset:
//!
//! | case | entries |
//! |---|---|
//! | the offset | Дт 282 [надлишок] Кт 282 [нестача] = the smaller value (qty on both sides) |
//! | the shortage is worth more by `d`: without culprits, a shortage beyond the norms (п. 5) | Дт 947 [shortage] Кт 282 [нестача] = `d − markup`; Дт 285 Кт 282 = `markup = round2(d × K)`; Дт 072 = `d − markup` (П(С)БО 9 п. 27); if flagged, the VAT of a conditional supply (п. 198.5 «г» ПКУ): Дт 949 Кт 641 and the consolidated tax invoice of type 13 |
//! | the surplus is worth more by `d`: «на збільшення даних обліку … доходів» (п. 5) | Дт 282 [надлишок] Кт 719 [surplus] = `d − round2(d × K)` (the fair value of a surplus); Дт 282 Кт 285 = the markup |
//! | 285 kept per item (`markupScope = ITEM`) | Дт 285 [нестача] Кт 285 [надлишок] = the markup of the offset value, which moves with the goods |
//!
//! The write-off and the surplus entered «на підставі» the count take only what the offsets left,
//! and a write-off of the count cannot write off a quantity that an offset took (the natural loss
//! is computed from the shortage left after the offset, `retail.writeoff.fillNaturalLoss`).

/// Print forms of the document.
pub mod print {
    pub mod retail_regrading_act;
}

use std::collections::HashMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kinds::{ExpenseItem, Item};
use module_sdk_ledger::links::Executes;
use module_sdk_ledger::ports::NaturalLossNorms;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    AnyDocRef, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, FromBasis, Kind,
    Link, Ref, Remainder, Taken, TypedRow,
};

use super::common::{
    path, rate_before, row_msg, s282, s285, scope_of, store_field_name, store_for_recalc,
    store_for_validation, store_of,
};
use super::fields::{StoreField, inventory_choices, store_item};
use super::retail_inventory::{InventoryHeader, RetailInventory, count_rows};
use super::shortage_vat::{ConditionalVat, ShortageGoods, reduced_rate_warnings};
use crate::domain::markup::{MarkupRate, no_rate_error};
use crate::model::catalogs::Store;
use crate::model::items::{SHORTAGE_ITEM, SURPLUS_ITEM};
use crate::model::policy::RetailPolicy;
use crate::queries::prices::{current_price, fallback_price};
use crate::queries::stock::{doc_moment, stock_balances};
use crate::registers::{RetailStockRecord, stock_movement};
use crate::rules::notices::RetailNotice;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::vat::compensated::{LossPart, LossRow};

module_sdk_ledger::document_kind!(
    /// «Залік пересортиці в магазині».
    pub RetailRegradingOffset = "retail.regrading_offset"
);
module_sdk_ledger::typed_document!(
    RetailRegradingOffset => header = OffsetHeader, tables = OffsetTables, totals = OffsetTotals
);

/// Code of the document type.
pub const RETAIL_REGRADING_OFFSET: &str = RetailRegradingOffset::CODE;

const PAIRS_LABEL: &str = "Пари заліку";

/// The header: the store, the count that found the regrading and the VAT flag.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct OffsetHeader {
    #[field(flatten)]
    pub store: StoreField,
    #[field(
        key,
        label = "Інвентаризація",
        meta = |f| inventory_choices(
            f,
            "Інвентаризацію проведено в іншому магазині",
            "Інвентаризація пізніша за дату заліку",
        ),
        hint = "Зараховують лишки й нестачі, виявлені однією інвентаризацією (Положення № 879, розд. IV п. 5)"
    )]
    pub inventory: Option<Link<Executes, RetailInventory>>,
    /// The VAT liabilities of a difference that is a shortage beyond the norms (п. 198.5 «г»
    /// ПКУ; set by the program for a VAT payer).
    #[field(
        label = "Нараховувати ПЗ з ПДВ (п. 198.5 ПКУ)",
        applies = module_sdk_ledger::Visibility::flag(module_sdk_ledger::ProfileFlag::VatPayer),
        hint = "Сумова різниця нестачі без винних — як нестача понад норми природного убутку (Положення № 879, розд. IV п. 5): ПЗ з ПДВ від собівартості різниці і зведена ПН типу 13. Позначка стоїть сама, її можна зняти — тоді попередження",
        derived(crate::documents::derived::PAYER_MARK, &["date"])
    )]
    pub conditional_supply: Option<bool>,
}

/// A pair of the offset.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct OffsetPair {
    #[field(label = "Нестача: номенклатура", meta = store_item)]
    pub shortage_item: Option<Ref<Item>>,
    #[field(label = "Надлишок: номенклатура", meta = store_item)]
    pub surplus_item: Option<Ref<Item>>,
    #[field(
        label = "Кількість",
        hint = "Тотожна кількість (Положення № 879, розд. IV п. 5): не більша за нестачу одного й надлишок другого товару за інвентаризацією"
    )]
    pub qty: Option<Qty>,
    #[field(label = "Нестача в цінах продажу", read_only, default)]
    pub shortage_sale: Amount,
    #[field(label = "Надлишок у цінах продажу", read_only, default)]
    pub surplus_sale: Amount,
    #[field(label = "Зараховано", read_only, default)]
    pub offset_amount: Amount,
    #[field(
        label = "Різниця",
        hint = "Від'ємна — нестача дорожча за лишок (нестача понад норми); додатна — лишок дорожчий (дохід)",
        read_only,
        default
    )]
    pub offset_difference: Amount,
}

/// The tables: the pairs.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct OffsetTables {
    #[table(label = PAIRS_LABEL)]
    pub pairs: Vec<OffsetPair>,
}

/// The totals (`fill`).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct OffsetTotals {
    #[field(no_meta)]
    pub offset: Option<Amount>,
    #[field(no_meta)]
    pub shortage_difference: Option<Amount>,
    #[field(no_meta)]
    pub surplus_difference: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// The message for an offset without a count.
pub const NO_COUNT: &str = "Залік пересортиці робиться лише за інвентаризацією (Положення № 879, розд. IV п. 5): введіть документ на підставі інвентаризації магазину або оберіть її в полі «Інвентаризація»";

/// The warning for an offset whose difference is a shortage while the VAT flag is off.
pub const UNMARKED_WARNING: &str = "Позначку «Нараховувати ПЗ з ПДВ» знято. Сумова різниця нестачі без винних — як нестача понад норми природного убутку (Положення № 879, розд. IV п. 5), тобто використання не в господарській діяльності (пп. «г» п. 198.5 ПКУ): ПЗ з ПДВ і зведена ПН типу 13";

/// A pair as it is offset.
#[derive(Debug, Clone, PartialEq)]
pub struct OffsetLine {
    pub row: usize,
    pub shortage_item: Ref<Item>,
    pub surplus_item: Ref<Item>,
    pub qty: Qty,
    /// The sale value of the shortage (an issue at the accounting price).
    pub shortage_sale: Amount,
    /// The sale value of the surplus (at the current price).
    pub surplus_sale: Amount,
    /// The smaller of the two.
    pub offset: Amount,
    /// The difference's markup: `round2(|d| × K)` in the scope of the item that bears it.
    pub markup: Amount,
    /// The markup inside the offset value of the shortage item (only when 285 is kept per item).
    pub moved_markup: Amount,
}

impl OffsetLine {
    /// `surplus − shortage`: negative if the shortage is worth more.
    pub fn difference(&self) -> Amount {
        self.surplus_sale - self.shortage_sale
    }

    /// The cost of a shortage difference (`d − markup`), the fair value of a surplus one.
    pub fn rest(&self) -> Amount {
        self.difference().abs() - self.markup
    }
}

/// The pairs with their values and the markup of their difference at the document's moment.
pub fn offset_lines(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: &Store,
    policy: &RetailPolicy,
) -> Result<Vec<OffsetLine>> {
    let at = MomentBound::Before(doc_moment(doc));
    let mut balances = stock_balances(ctx, &doc.org, store.warehouse, at)?;
    let mut out = Vec::new();
    for (i, p) in doc
        .table_draft(OffsetTables::F.pairs)
        .strict()?
        .into_iter()
        .enumerate()
    {
        let (Some(a), Some(b)) = (p.shortage_item, p.surplus_item) else {
            continue;
        };
        // saturate: a blank quantity is zero (the invariants reject it)
        let qty = p.qty.unwrap_or_default();
        let fallback = fallback_price(ctx, &doc.org, store.warehouse, a, doc.date)?;
        let shortage_sale = balances.entry(Some(a)).or_default().issue(qty, fallback).0;
        let bal = balances.entry(Some(b)).or_default();
        let price = current_price(ctx, &doc.org, store.warehouse, b, *bal, doc.date)?;
        let surplus_sale = bal.receive(qty, price);
        let difference = surplus_sale - shortage_sale;
        // The difference's markup is taken in the scope of the item that bears it (the shortage
        // item for a shortage, the surplus item for a surplus).
        let bearer = if difference.is_negative() { a } else { b };
        let markup = if difference.is_zero() {
            Amount::ZERO
        } else {
            let rate = rate_before(ctx, doc, policy, &scope_of(store, policy, Some(bearer)))?
                .rate
                .ok_or_else(|| no_rate_error(&store.name))?;
            rate.markup_of(difference.abs())
        };
        let offset = shortage_sale.min_of(surplus_sale);
        let moved_markup = if policy.per_item(store.item_accounting) && !offset.is_zero() {
            offset_markup(ctx, doc, store, policy, a)?
                .ok_or_else(|| no_rate_error(&store.name))?
                .markup_of(offset)
        } else {
            Amount::ZERO
        };
        out.push(OffsetLine {
            row: i,
            shortage_item: a,
            surplus_item: b,
            qty,
            shortage_sale,
            surplus_sale,
            offset,
            markup,
            moved_markup,
        });
    }
    Ok(out)
}

/// The average markup percentage of the missing goods of a pair at the moment of the document.
/// `None` when nothing in its scope has a sale value.
fn offset_markup(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: &Store,
    policy: &RetailPolicy,
    missing: Ref<Item>,
) -> Result<Option<MarkupRate>> {
    Ok(rate_before(ctx, doc, policy, &scope_of(store, policy, Some(missing)))?.rate)
}

/// The purchase cost of `offset`, the sale value at which the posted offset `doc` put the found goods
/// in the place of the goods `missing` on 282: less the markup in it. A markup kept for the whole
/// store does not move with the goods, so no entry names it.
pub(crate) fn offset_at_cost(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    missing: Ref<Item>,
    offset: Amount,
) -> Result<Amount> {
    let header = OffsetHeader::read(&doc.header)?;
    let store = store_of(ctx, doc, header.store.store)?;
    let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
    let rate = offset_markup(ctx, doc, &store, &policy, missing)?
        .ok_or_else(|| no_rate_error(&store.name))?;
    Ok(offset - rate.markup_of(offset))
}

/// The count of an offset (its field «Інвентаризація»).
fn count_of(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Document>> {
    let Some(inv) = OffsetHeader::read_draft(&doc.header).strict()?.inventory else {
        return Ok(None);
    };
    Ok(ctx
        .document_opt(&inv.id())?
        .filter(|d| d.doc_type == RetailInventory::CODE))
}

/// The quantity offset per item.
pub type Offsets = HashMap<Ref<Item>, Qty>;

/// What the posted offsets of a count took: per item, the quantity of its shortage offset and the
/// quantity of its surplus offset (the document `except` left out).
pub fn offsets_of(
    ctx: &dyn PostingReads,
    org: &Id,
    count: &AnyDocRef,
    except: Option<AnyDocRef>,
) -> Result<(Offsets, Offsets)> {
    let mut f = DocFilter {
        org: Some(*org),
        types: Some(vec![RETAIL_REGRADING_OFFSET.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    };
    f.where_.push(OffsetHeader::K.inventory.is(count.id()));
    let docs: Vec<Document> = ctx
        .all_documents(&f)?
        .into_iter()
        .filter(|d| Some(AnyDocRef(d.id)) != except && !d.deletion_mark)
        .collect();
    offsets_in(&docs)
}

/// What the posted offsets among `docs` took: for each item, the quantity of its shortage offset
/// and the quantity of its surplus offset. [`offsets_of`] and the remainder of a count (the
/// documents that took from it, `module_sdk_ledger::typed::Taken`) use this one count.
pub fn offsets_in(docs: &[Document]) -> Result<(Offsets, Offsets)> {
    let mut short: Offsets = HashMap::new();
    let mut surplus: Offsets = HashMap::new();
    for d in docs
        .iter()
        .filter(|d| d.doc_type == RETAIL_REGRADING_OFFSET)
    {
        for p in d.table_draft(OffsetTables::F.pairs).strict()? {
            let (Some(a), Some(b), Some(q)) = (p.shortage_item, p.surplus_item, p.qty) else {
                continue;
            };
            *short.entry(a).or_insert(Qty::ZERO) += q;
            *surplus.entry(b).or_insert(Qty::ZERO) += q;
        }
    }
    Ok((short, surplus))
}

/// A count's item shortages (as positive quantities) and surpluses.
fn count_diffs(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
    store: &Store,
) -> Result<(Offsets, Offsets)> {
    let mut short: Offsets = HashMap::new();
    let mut surplus: Offsets = HashMap::new();
    for c in count_rows(ctx, count, store)? {
        let Some(item) = c.item else { continue };
        if c.diff_qty.is_negative() {
            short.insert(item, -c.diff_qty);
        } else if c.diff_qty.is_positive() {
            surplus.insert(item, c.diff_qty);
        }
    }
    Ok((short, surplus))
}

/// The quantities per item `before` (the offsets of the regrading) and the posted documents of
/// the type `doc_type` among `docs` took (their goods rows with an item).
fn taken_qty(
    before: Offsets,
    docs: &[Document],
    doc_type: &str,
    table: &str,
    read: impl Fn(&Row) -> Result<(Option<Ref<Item>>, Option<Qty>)>,
) -> Result<Offsets> {
    let mut out = before;
    for d in docs.iter().filter(|d| d.doc_type == doc_type) {
        for r in d.rows(table) {
            let (Some(item), Some(q)) = read(r)? else {
                continue;
            };
            *out.entry(item).or_insert(Qty::ZERO) += q;
        }
    }
    Ok(out)
}

/// The remainder of an item's shortage that a count found ([`shortage_left`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShortageLeft {
    /// The quantity still to write off.
    pub rest: Qty,
    /// What the count's regrading offsets took.
    pub offset: Qty,
    /// What the write-offs already posted on the count wrote off, of any date.
    pub written: Qty,
}

/// For each item, the shortage that a count found and the part of it that the documents which took
/// from the count did not take: its regrading offsets and the write-offs already posted on it, of
/// any date (`took` holds the documents of [`module_sdk_ledger::typed::Taken`]; the write-off being
/// filled or checked is left out). Otherwise a second write-off «на підставі» would be offered the
/// same shortages.
pub fn shortage_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
    store: &Store,
    took: &[Document],
) -> Result<HashMap<Ref<Item>, ShortageLeft>> {
    let (short, _) = count_diffs(ctx, count, store)?;
    let (offset, _) = offsets_in(took)?;
    let written = taken_qty(
        HashMap::new(),
        took,
        super::retail_writeoff::RETAIL_WRITEOFF,
        super::retail_writeoff::WriteoffTables::F.goods.name(),
        |r| {
            let f = super::retail_writeoff::WriteoffLine::F;
            Ok((r.read(f.item)?, r.read(f.qty)?))
        },
    )?;
    Ok(short
        .into_iter()
        .map(|(item, q)| {
            // saturate: an item no offset took has nothing offset
            let offset = offset.get(&item).copied().unwrap_or_default();
            // saturate: an item no write-off took has nothing written off
            let written = written.get(&item).copied().unwrap_or_default();
            let rest = (q - offset - written).max_of(Qty::ZERO);
            (
                item,
                ShortageLeft {
                    rest,
                    offset,
                    written,
                },
            )
        })
        .collect())
}

/// For each item, the quantity of the surplus that a count found and that the documents which took
/// from the count did not take: its regrading offsets and the surpluses already posted on it
/// (`took`, as in [`shortage_left`]).
pub fn surplus_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
    store: &Store,
    took: &[Document],
) -> Result<HashMap<Ref<Item>, Qty>> {
    let (_, surplus) = count_diffs(ctx, count, store)?;
    let (_, offset) = offsets_in(took)?;
    let done = taken_qty(
        offset,
        took,
        super::retail_surplus::RETAIL_SURPLUS,
        super::retail_surplus::SurplusTables::F.goods.name(),
        |r| {
            let f = super::retail_surplus::SurplusRow::F;
            Ok((r.read(f.item)?, r.read(f.qty)?))
        },
    )?;
    Ok(surplus
        .into_iter()
        .map(|(item, q)| {
            // saturate: an item nothing took has nothing taken
            let t = done.get(&item).copied().unwrap_or_default();
            (item, (q - t).max_of(Qty::ZERO))
        })
        .collect())
}

pub struct RetailRegradingOffsetType;

impl DocumentType for RetailRegradingOffsetType {
    fn meta(&self) -> DocumentTypeMeta {
        let h = OffsetHeader::F;
        DocumentTypeMeta::of(
            RETAIL_REGRADING_OFFSET,
            "Залік пересортиці в магазині",
            "Заліки пересортиці в магазинах",
        )
        .total_labels(&[
            ("offset", "Зараховано (у цінах продажу)"),
            ("shortageDifference", "Нестача понад вартість лишку"),
            ("surplusDifference", "Лишок понад вартість нестачі"),
            module_sdk_ledger::meta::total_labels::TOTAL,
        ])
        .moves(&[module_sdk_ledger::vat::VAT_EVENTS, RetailStockRecord::CODE])
        .number_prefix("ЗПР-")
        .based_on_type::<RetailInventory>()
        .base_date(
            BaseDate::consumes("зараховують лишки й нестачі, виявлені цією інвентаризацією")
                .field(h.inventory.name())
                .message("Інвентаризація «{base}» пізніша за дату заліку {date}: {reason}. Оберіть інвентаризацію не пізніше {date} або змініть дату заліку"),
        )
        // As with the write-off and the surplus, the count fills only the store and the field
        // «Інвентаризація»; that field is checked against the store and read by the posting.
        .base_side_none("the count only fills the store and the field «Інвентаризація»; that field is checked against the store and is what the accounting reads")
        // The count only fills the store: it names no deal.
        .capability(module_sdk_ledger::Cap::Basis(module_sdk_ledger::caps::BasisDeal::Fills))
        .header_of::<OffsetHeader>()
        .tables_of::<OffsetTables>()
    }

    fn new_draft(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        if let [only] = Store::of_org(ctx, &doc.org)?.as_slice() {
            doc.header.write(StoreField::F.store, only.id);
        }
        Ok(())
    }

    /// Computes the values of the pairs (the VAT flag is a derived field, `documents::derived`).
    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // saturate(input): `fill` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let h = OffsetHeader::read_draft(&doc.header).value;
        let Some(store) = store_for_recalc(ctx, doc, h.store.store)? else {
            return Ok(());
        };
        if !store.at_sale_prices || !store.item_accounting {
            return Ok(());
        }
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let lines = match offset_lines(ctx, doc, &store, &policy) {
            Ok(lines) => lines,
            Err(e) if super::common::is_data_error(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        let (mut offset, mut shortage, mut surplus) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
        let p = OffsetPair::F;
        let pairs = OffsetTables::F.pairs.name();
        for l in &lines {
            if let Some(row) = doc.rows_mut(pairs).get_mut(l.row) {
                row.write(p.shortage_sale, l.shortage_sale);
                row.write(p.surplus_sale, l.surplus_sale);
                row.write(p.offset_amount, l.offset);
                row.write(p.offset_difference, l.difference());
            }
            offset += l.offset;
            if l.difference().is_negative() {
                shortage -= l.difference();
            } else {
                surplus += l.difference();
            }
        }
        let t = OffsetTotals::F;
        doc.totals.write(t.offset, offset);
        doc.totals.write(t.shortage_difference, shortage);
        doc.totals.write(t.surplus_difference, surplus);
        doc.totals.write(t.total, offset);
        Ok(())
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
        let f = OffsetHeader::F;
        if doc.header.read(f.conditional_supply)? == Some(false)
            && ctx.is_vat_payer(&doc.org, doc.date)?
            && !doc.rows(OffsetTables::F.pairs.name()).is_empty()
        {
            out.notice(Notice::on(
                RetailNotice::RegradingWithoutVatMark,
                FieldError::new(f.conditional_supply.name(), UNMARKED_WARNING),
            ));
        }
        Ok(())
    }

    /// The rates of the purchases are in the documents that brought the goods, so their warning comes
    /// with the posting.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        let mark = OffsetHeader::F.conditional_supply;
        if phase == Phase::Commit
            && out.shows_warnings()
            && doc.header.read(mark)? == Some(true)
            && ctx.is_vat_payer(&doc.org, doc.date)?
        {
            let lost = lost_rows(ctx, doc)?;
            out.notices(reduced_rate_warnings(ctx, doc, &lost, mark.name())?);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        post(ctx, doc)
    }
}

/// The movements of an offset (the table of the entries is in the documentation of the module).
fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let header = OffsetHeader::read(&doc.header)?;
    let store = store_of(ctx, doc, header.store.store)?;
    store.require_sale_prices(store_field_name())?;
    let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
    let shortage = ctx.require_catalog_by_code(ExpenseItem::CODE, SHORTAGE_ITEM)?;
    let income = ctx.require_catalog_by_code(IncomeItem::CODE, SURPLUS_ITEM)?;
    let offset = Offset {
        doc,
        store,
        policy,
        shortage: Ref::new(shortage.id),
        income: Ref::new(income.id),
    };
    // saturate: a blank flag is off (the fill sets it)
    let conditional = header.conditional_supply.unwrap_or(false);
    let conditional = conditional && ctx.is_vat_payer(&doc.org, doc.date)?;
    let mut vat = ConditionalVat::new(ctx, doc, offset.shortage)?;
    let mut missing = ShortageGoods::new(ctx, doc, &offset.store)?;

    let mut set = MovementSet::new();
    for line in offset_lines(ctx, doc, &offset.store, &offset.policy)? {
        offset.goods(&line, &mut set);
        let difference = line.difference();
        let bought = difference_base(&mut missing, &line)?;
        if difference.is_negative() {
            offset.shortage_left(&line, &mut set);
            if conditional {
                let content = "ПДВ на нестачу від пересортиці (п. 198.5 ПКУ)";
                let lost = missing.by_rate(Some(line.shortage_item), bought)?;
                vat.accrue(&lost, content, &mut set)?;
            }
        } else if difference.is_positive() {
            offset.surplus_left(&line, &mut set);
        }
        offset.stock(&line, &mut set);
    }
    vat.events(&mut set);
    Ok(set)
}

/// What the uncovered part of the shortage of a pair charges the VAT on: its share by sale value of
/// the purchase cost of the missing goods. Every pair takes its missing goods from the store.
fn difference_base(missing: &mut ShortageGoods<'_>, line: &OffsetLine) -> Result<LossPart> {
    if missing.charges_cost() {
        return Ok(LossPart {
            qty: line.qty,
            base: line.rest(),
        });
    }
    let shortage = line.shortage_sale.decimal();
    // saturate: goods without a sale value leave no difference
    let uncovered = (-line.difference()).max_of(Amount::ZERO).decimal();
    let (Some(share), Some(whole)) = (
        uncovered.checked_div(shortage),
        shortage.checked_div(uncovered),
    ) else {
        return missing.take(Some(line.shortage_item), line.qty, Amount::ZERO);
    };
    let cost = Amount::new(line.rest().decimal() * whole);
    let all = missing.take(Some(line.shortage_item), line.qty, cost)?;
    Ok(LossPart {
        qty: all.qty,
        base: Amount::new(all.base.decimal() * share),
    })
}

/// An offset being posted.
struct Offset<'a> {
    doc: &'a Document,
    store: Store,
    policy: RetailPolicy,
    shortage: Ref<ExpenseItem>,
    income: Ref<IncomeItem>,
}

impl Offset<'_> {
    /// The surplus goods take the place of the missing ones on 282, with their markup.
    fn goods(&self, line: &OffsetLine, set: &mut MovementSet) {
        let (store, number) = (&self.store, &self.doc.number);
        let (missing, found) = (Some(line.shortage_item), Some(line.surplus_item));
        let mut offset = acc::entry(s282(store, found), s282(store, missing), line.offset)
            .content(format!("Залік пересортиці, {number}"));
        if !line.qty.is_zero() {
            offset = offset.dr_qty(line.qty).cr_qty(line.qty);
        }
        set.entry(offset);
        if !line.moved_markup.is_zero() {
            // 285 kept per item: the markup inside the value offset moves with the goods
            set.entry(
                acc::entry(
                    s285(store, &self.policy, missing),
                    s285(store, &self.policy, found),
                    line.moved_markup,
                )
                .content(format!("Торгова націнка зарахованих товарів, {number}")),
            );
        }
    }

    /// The missing goods were worth more.
    ///
    /// Положення № 879, розд. IV п. 5: «сумові різниці … віднесено на винних осіб. Якщо винних не
    /// встановлено, то ці різниці відносяться до нестач понад норми природного убутку», so the
    /// difference is written off as a shortage without culprits.
    fn shortage_left(&self, line: &OffsetLine, set: &mut MovementSet) {
        let (store, number) = (&self.store, &self.doc.number);
        let missing = Some(line.shortage_item);
        let cost = line.rest();
        set.entry(
            acc::entry(
                acc::SHORTAGES_AND_SPOILAGE.with(Some(self.shortage)),
                s282(store, missing),
                cost,
            )
            .content(format!(
                "Нестача від пересортиці понад вартість лишку, {number}"
            )),
        );
        set.entry(
            acc::entry(
                s285(store, &self.policy, missing),
                s282(store, missing),
                line.markup,
            )
            .content(format!(
                "Списання торгової націнки на нестачу від пересортиці, {number}"
            )),
        );
        // Under П(С)БО 9 п. 27 it is kept off-balance on 072 until the culprits are found.
        set.entry(
            GlEntry::debit_only(acc::UNCOMPENSATED_SHORTAGES.code(), cost)
                .content(format!("Нестача до встановлення винних, {number}")),
        );
    }

    /// The goods found were worth more. Положення № 879, розд. IV п. 5: «у разі, коли вартість
    /// лишків … перевищує вартість нестач, ця різниця відноситься на збільшення даних обліку
    /// відповідних запасів та доходів».
    fn surplus_left(&self, line: &OffsetLine, set: &mut MovementSet) {
        let (store, number) = (&self.store, &self.doc.number);
        let found = Some(line.surplus_item);
        set.entry(
            acc::entry(
                s282(store, found),
                acc::OTHER_OPERATING_INCOME_ITEMS.with(Some(self.income)),
                line.rest(),
            )
            .content(format!(
                "Лишок від пересортиці понад вартість нестачі, {number}"
            )),
        );
        set.entry(
            acc::entry(
                s282(store, found),
                s285(store, &self.policy, found),
                line.markup,
            )
            .content(format!(
                "Торгова націнка на лишок від пересортиці, {number}"
            )),
        );
    }

    fn stock(&self, line: &OffsetLine, set: &mut MovementSet) {
        let warehouse = self.store.warehouse;
        set.movement(stock_movement(
            warehouse,
            Some(line.shortage_item),
            -1,
            line.qty,
            line.shortage_sale,
        ));
        set.movement(stock_movement(
            warehouse,
            Some(line.surplus_item),
            1,
            line.qty,
            line.surplus_sale,
        ));
    }
}

/// The invariants: a store at sale prices with item accounting; a count of the same store; every
/// pair is two different items of one offset group, with a positive quantity not above what the
/// count found short of the one and in surplus of the other, less what the count's other offsets
/// took (Положення № 879, розд. IV п. 5).
impl DocInvariants for RetailRegradingOffset {
    type Reading = DocDraft<RetailRegradingOffset>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        draft.strict_problems()?;
        let Some(found) = check_count(draft, ctx, errors)? else {
            return Ok(());
        };
        let pairs = &draft.tables.pairs;
        if pairs.is_empty() {
            errors.push(FieldError::new(
                OffsetTables::F.pairs.name(),
                "Додайте хоча б одну пару заліку",
            ));
            return Ok(());
        }

        let (short, over) = count_diffs(ctx, &found.count, &found.store)?;
        let (short_used, surplus_used) = offsets_of(
            ctx,
            &draft.doc.org,
            &AnyDocRef(found.count.id),
            Some(AnyDocRef(draft.doc.id)),
        )?;
        let mut remaining = CountDifferences {
            count: &found.count.number,
            short,
            short_used,
            over,
            surplus_used,
        };
        for (i, pair) in pairs.iter().enumerate() {
            if let Some(pair) = check_pair(ctx, i, pair, errors)? {
                remaining.take(ctx, i, &pair, errors)?;
            }
        }
        Ok(())
    }
}

/// The store and the count that an offset is based on.
struct Counted {
    store: Store,
    count: Document,
}

/// The store keeps items at sale prices, and the count was made in it.
fn check_count(
    draft: &DocDraft<RetailRegradingOffset>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<Option<Counted>> {
    let doc = &draft.doc;
    let Some(store) = store_for_validation(ctx, doc, draft.header.store.store, errors)? else {
        return Ok(None);
    };
    if let Err(Error::Validation { messages }) = store.require_sale_prices(store_field_name()) {
        errors.extend(messages);
        return Ok(None);
    }
    if !store.item_accounting {
        errors.push(FieldError::new(
            store_field_name(),
            "Магазин без обліку за номенклатурою (НТТ): лишки й нестачі окремих товарів не виявляються, пересортицю не зараховують",
        ));
        return Ok(None);
    }
    let field = OffsetHeader::F.inventory.name();
    let Some(count) = count_of(ctx, doc)? else {
        errors.push(FieldError::new(field, NO_COUNT));
        return Ok(None);
    };
    // saturate(input): `check_reads` reads a form, a card or a draft before it is saved; the
    // generic check on save reports a malformed field
    if InventoryHeader::read_draft(&count.header).value.store.store != Some(store.id) {
        errors.push(FieldError::new(
            field,
            "Інвентаризацію проведено в іншому магазині: пересортицю зараховують лише в однієї матеріально відповідальної особи (Положення № 879, розд. IV п. 5)",
        ));
        return Ok(None);
    }
    Ok(Some(Counted { store, count }))
}

/// A filled pair of an offset.
struct Pair {
    shortage: Ref<Item>,
    surplus: Ref<Item>,
    qty: Qty,
}

fn pair_error(row: usize, field: impl AsRef<str>, message: &str) -> FieldError {
    FieldError::new(
        path(OffsetTables::F.pairs, row, field),
        row_msg(PAIRS_LABEL, row, message),
    )
}

/// The pair of a row, when it is two different items of one offset group with a quantity.
fn check_pair(
    ctx: &dyn PostingReads,
    i: usize,
    row: &<OffsetPair as FieldSet>::Draft,
    errors: &mut Vec<FieldError>,
) -> Result<Option<Pair>> {
    let f = OffsetPair::F;
    let (shortage, surplus) = match (row.shortage_item, row.surplus_item) {
        (Some(shortage), Some(surplus)) => (shortage, surplus),
        (None, _) => {
            errors.push(pair_error(i, f.shortage_item, "не заповнено номенклатуру"));
            return Ok(None);
        }
        (Some(_), None) => {
            errors.push(pair_error(i, f.surplus_item, "не заповнено номенклатуру"));
            return Ok(None);
        }
    };
    let Some(qty) = row.qty.filter(|qty| qty.is_positive()) else {
        errors.push(pair_error(
            i,
            f.qty,
            "кількість заліку має бути більшою за нуль",
        ));
        return Ok(None);
    };
    if shortage == surplus {
        errors.push(pair_error(
            i,
            f.surplus_item,
            "нестачу й надлишок того самого товару не зараховують — це не пересортиця",
        ));
        return Ok(None);
    }

    let norms = ctx.service::<dyn NaturalLossNorms>()?;
    let of_shortage = norms.regrading_group(ctx, &shortage.id())?;
    let of_surplus = norms.regrading_group(ctx, &surplus.id())?;
    let groups = match (of_shortage, of_surplus) {
        (Some(a), Some(b)) if a == b => {
            return Ok(Some(Pair {
                shortage,
                surplus,
                qty,
            }));
        }
        (Some(a), Some(b)) => format!("групи заліку «{a}» і «{b}»"),
        (None, _) | (_, None) => "у товару не вказано групи заліку".to_string(),
    };
    errors.push(pair_error(
        i,
        f.surplus_item,
        &format!(
            "«{}» і «{}» не належать до однієї групи заліку пересортиці (Положення № 879, розд. IV п. 5 — запаси однакового найменування): {groups}",
            ctx.repr(&shortage.id().to_string())?,
            ctx.repr(&surplus.id().to_string())?,
        ),
    ));
    Ok(None)
}

/// What a count found short and in surplus, and what its offsets took of it.
struct CountDifferences<'a> {
    /// The number of the count.
    count: &'a str,
    short: Offsets,
    short_used: Offsets,
    over: Offsets,
    surplus_used: Offsets,
}

impl CountDifferences<'_> {
    /// Takes the quantity of a pair of row `i`; more than the count found is an error.
    fn take(
        &mut self,
        ctx: &dyn PostingReads,
        i: usize,
        pair: &Pair,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        // saturate: an item the count did not find short (or in surplus) has none
        let short = self.short.get(&pair.shortage).copied().unwrap_or_default();
        // saturate: an item the count did not find short (or in surplus) has none
        let over = self.over.get(&pair.surplus).copied().unwrap_or_default();
        let short_used = self.short_used.entry(pair.shortage).or_default();
        let surplus_used = self.surplus_used.entry(pair.surplus).or_default();
        let count = self.count;
        if pair.qty > short - *short_used {
            errors.push(pair_error(
                i,
                OffsetPair::F.qty,
                &format!(
                    "інвентаризація {count} виявила нестачу «{}» {}, з неї вже зараховано {}",
                    ctx.repr(&pair.shortage.id().to_string())?,
                    module_sdk_ledger::format::qty(short),
                    module_sdk_ledger::format::qty(*short_used)
                ),
            ));
        } else if pair.qty > over - *surplus_used {
            errors.push(pair_error(
                i,
                OffsetPair::F.qty,
                &format!(
                    "інвентаризація {count} виявила надлишок «{}» {}, з нього вже зараховано {}",
                    ctx.repr(&pair.surplus.id().to_string())?,
                    module_sdk_ledger::format::qty(over),
                    module_sdk_ledger::format::qty(*surplus_used)
                ),
            ));
        }
        *short_used += pair.qty;
        *surplus_used += pair.qty;
        Ok(())
    }
}

/// «Залік пересортиці в магазині» на підставі «Інвентаризації товарів у магазині»: takes its store,
/// the count and the date. The accountant enters the pairs (which surplus offsets which shortage is
/// the commission's decision).
impl FromBasis<RetailInventory> for RetailRegradingOffset {
    fn from_basis(
        basis: &DocDraft<RetailInventory>,
        taken: &Taken,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let Some(store) = basis.header.store.store else {
            return Ok(taken.whole());
        };
        doc.date = basis.doc.date;
        doc.header.write(StoreField::F.store, store);
        doc.header
            .write(OffsetHeader::F.inventory, Link::new(basis.doc.id));
        doc.comment = format!("Залік пересортиці за інвентаризацією {}", basis.doc.number);
        Ok(taken.whole())
    }
}

/// The goods of an offset's conditional supply: the shortage items of the pairs whose shortage is
/// worth more than the surplus, with what each is charged on.
fn supply_rows(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Row>> {
    let lost = lost_rows(ctx, doc)?;
    Ok(lost.iter().flat_map(LossRow::supply_rows).collect())
}

/// The shortages of an offset left uncovered.
fn lost_rows(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<LossRow>> {
    let header = OffsetHeader::read_draft(&doc.header).strict()?;
    let Some(store) = store_for_recalc(ctx, doc, header.store.store)? else {
        return Ok(Vec::new());
    };
    let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
    let mut missing = ShortageGoods::new(ctx, doc, &store)?;
    let mut out = Vec::new();
    for line in offset_lines(ctx, doc, &store, &policy)? {
        let bought = difference_base(&mut missing, &line)?;
        if !line.difference().is_negative() || !bought.base.is_positive() {
            continue;
        }
        let item = line.shortage_item;
        let parts = missing.by_rate(Some(item), bought)?;
        out.push(LossRow { item, parts });
    }
    Ok(out)
}

/// Registers the document type.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(RetailRegradingOffsetType)
        .place(crate::model::MODULE, 55)
        .typed::<RetailRegradingOffset>()
        .invariants()
        .based_on::<RetailInventory>();
    let rows: module_sdk_ledger::vat::conditional::SupplyRows = supply_rows;
    m.contribute::<module_sdk_ledger::vat::conditional::ConditionalSupplyRows>(
        module_sdk_ledger::app::ByDocType::of::<RetailRegradingOffset>(rows),
    );
}

/// Registers the print forms of the document.
pub(super) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::retail_regrading_act::RegradingAct);
}
