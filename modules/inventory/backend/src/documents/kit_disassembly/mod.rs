//! «Розукомплектування» (`inventory.kit_disassembly`): a kit is taken apart and its parts return to
//! the warehouse. They share the cost of the kit (`Valuation::Split`), Дт <рахунок частини>
//! Кт <рахунок набору>, by the base of the document ([`DisassemblyBasis`]):
//!
//! * a bought kit: in proportion to «Ціна для розподілу» × the quantity. By default it is the sale
//!   price without VAT (НП(С)БО 7 п. 9 by analogy); the policy may choose the cost of the same goods
//!   or the planned cost (`inventory.kitDisassemblyBase`). The accountant may change every price;
//! * a kit put together by «Комплектація» (the document is entered «на підставі» it): every part
//!   returns at the cost with which it entered the kit (НП(С)БО 9 п. 15), and what no part takes
//!   (the box, the packing) has lost its usefulness: Дт 949 Кт <рахунок набору>. Under FIFO the
//!   document writes off the kits of that very assembly. Under the average cost the kits have no
//!   batches, so the average cost is divided in the proportion of the assembly: its difference from
//!   the cost of the assembly is not an expense (НП(С)БО 16 п. 5).

/// Print forms of the document.
pub mod print {
    pub mod kit_disassembly_act;
}

use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::acc;
use module_sdk_ledger::caps::BasisDeal;
use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::format;
use module_sdk_ledger::kinds::{ExpenseItem, Item, Warehouse};
use module_sdk_ledger::meta::derived::DeriveScope;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::stock::{GlSide, MovesStock, Part, StockPlace, Valuation, ValueExt};
use module_sdk_ledger::typed::{
    AnyDocRef, DocDraft, DocFields, DocInvariants, DocTables, FieldEnum, FieldSet, FromBasis, Kind,
    Ref, Remainder, Taken, TypedRow,
};

use super::common::{GoodsRow, check_goods_rows, path, stock_item};
use super::kit_assembly::{KitAssembly, KitAssemblyHeader, KitAssemblyTables, KitComponentLine};
use super::low_value_transfer::NoTotals;
use crate::model::accounts::{StockAccounts, refuse_sale_store};
use crate::model::policy::{InventoryPolicy, KitDisassemblyBase};
use crate::queries::book_balances::WarehouseBooks;

module_sdk_ledger::document_kind!(
    /// «Розукомплектування».
    pub KitDisassembly = "inventory.kit_disassembly"
);
module_sdk_ledger::typed_document!(
    KitDisassembly => header = KitDisassemblyHeader, tables = KitDisassemblyTables,
    totals = NoTotals
);

/// How the cost of the kit is divided between the parts.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisassemblyBasis {
    #[value(code = "SALE_PRICE", label = "Ціни продажу частин без ПДВ")]
    SalePrice,
    #[value(code = "SAME_GOODS_COST", label = "Собівартість таких самих товарів")]
    SameGoodsCost,
    #[value(code = "PLANNED_COST", label = "Планова вартість частин")]
    PlannedCost,
    /// Only «на підставі» of «Комплектація».
    #[value(code = "ASSEMBLY_COST", label = "Вартість із документа «Комплектація»")]
    AssemblyCost,
}

impl From<KitDisassemblyBase> for DisassemblyBasis {
    fn from(base: KitDisassemblyBase) -> Self {
        match base {
            KitDisassemblyBase::SalePrice => DisassemblyBasis::SalePrice,
            KitDisassemblyBase::SameGoodsCost => DisassemblyBasis::SameGoodsCost,
            KitDisassemblyBase::PlannedCost => DisassemblyBasis::PlannedCost,
        }
    }
}

/// The header of «Розукомплектування».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct KitDisassemblyHeader {
    #[field(label = "Склад", hint = "Звідки беруть набір і куди надходять частини")]
    pub warehouse: Ref<Warehouse>,
    #[field(label = "Набір", meta = stock_item)]
    pub kit: Ref<Item>,
    #[field(label = "Кількість", default_value(json!("1")))]
    pub qty: Qty,
    #[field(
        label = "База розподілу вартості",
        hint = "За обліковою політикою; для набору, введеного на підставі «Комплектації», — вартість з неї. Можна змінити",
        derived(BASIS_RULE, &["date"])
    )]
    pub basis: DisassemblyBasis,
}

/// A part of the kit.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct KitPartLine {
    #[field(label = "Номенклатура", meta = stock_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість", hint = "З усіх наборів документа")]
    pub qty: Qty,
    #[field(
        label = "Ціна для розподілу",
        hint = "За одиницю: вартість набору ділиться пропорційно «ціна × кількість». Програма пропонує значення за базою розподілу, його можна змінити"
    )]
    pub base_price: Option<Price>,
}

/// The tables of «Розукомплектування».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct KitDisassemblyTables {
    #[table(label = "Частини набору")]
    pub parts: Vec<KitPartLine>,
}

/// What an assembly put into its kits.
#[derive(Debug, Clone, PartialEq)]
struct AssemblyCosts {
    /// The kits made.
    kits: Qty,
    /// By component: the quantity and the cost of the posted issues with their corrections.
    components: BTreeMap<Id, (Qty, Amount)>,
}

/// The rule of «База розподілу вартості»: the costs of the assembly for a document entered «на
/// підставі» it, otherwise the base of the accounting policy.
pub const BASIS_RULE: &str = "inventory.kitDisassemblyBasis";

/// [`BASIS_RULE`] for the document of `scope`.
pub(super) fn derive_basis(ctx: &ReadCtx<'_>, scope: &DeriveScope<'_>) -> Result<Option<Value>> {
    if assembly_of(ctx, scope.based_on)?.is_some() {
        return Ok(Some(json!(DisassemblyBasis::AssemblyCost.code())));
    }
    let (Some(org), Some(date)) = (scope.org, scope.date) else {
        return Ok(None);
    };
    let policy = InventoryPolicy::from_policy(&ctx.policy(&org, date)?)?;
    let basis = DisassemblyBasis::from(policy.kit_disassembly_base);
    Ok(Some(json!(basis.code())))
}

/// The assembly a document is entered «на підставі» (`None` without one).
fn assembly_of(ctx: &dyn BoundedReads, base: Option<Id>) -> Result<Option<Document>> {
    let Some(base) = base else {
        return Ok(None);
    };
    Ok(ctx
        .document_opt(&base)?
        .filter(|d| d.doc_type == KitAssembly::CODE))
}

/// The costs of the assembly `doc` is entered «на підставі», from its movements of the stock
/// (`None` without such a base, or if it does not say how many kits it made).
fn assembly_costs(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<AssemblyCosts>> {
    let Some(assembly) = assembly_of(ctx, doc.based_on)? else {
        return Ok(None);
    };
    let Some(kits) = assembly.header.read(KitAssemblyHeader::F.qty)? else {
        return Ok(None);
    };
    let kit = assembly.header.read(KitAssemblyHeader::F.kit)?;

    let f = StockRecord::F;
    let mut components: BTreeMap<Id, (Qty, Amount)> = BTreeMap::new();
    for m in ctx.recorder_movements(&assembly.id)? {
        if m.register != StockRecord::CODE {
            continue;
        }
        let Some(item) = m
            .row
            .ref_id(f.item)?
            .filter(|i| Some(*i) != kit.map(|k| k.id()))
        else {
            continue;
        };
        let amount = m.row.amount(f.amount.name())?;
        let e = components.entry(item).or_default();
        if m.sign < 0 {
            e.0 += m.row.qty(f.qty.name())?;
            e.1 += amount;
        } else {
            // A reversal of the cost of the component, without quantity.
            e.1 -= amount;
        }
    }
    Ok(Some(AssemblyCosts { kits, components }))
}

impl AssemblyCosts {
    /// The cost with which `qty` of `item` entered the kits (`None` if it was not a component).
    fn cost_of(&self, item: Id, qty: Qty) -> Option<Amount> {
        let (all, cost) = self.components.get(&item)?;
        all.is_positive().then(|| qty.share_of(*all, *cost))
    }
}

/// What the other posted documents on an assembly took apart: the kits, and the parts by item.
#[derive(Debug, Clone, Default, PartialEq)]
struct TakenApart {
    kits: Qty,
    parts: BTreeMap<Id, Qty>,
}

impl TakenApart {
    fn of(docs: &[Document]) -> Result<TakenApart> {
        let l = KitPartLine::F;
        let mut out = TakenApart::default();
        for d in docs.iter().filter(|d| d.doc_type == KitDisassembly::CODE) {
            if let Some(kits) = d.header.read(KitDisassemblyHeader::F.qty)? {
                out.kits += kits;
            }
            for row in d.rows(KitDisassemblyTables::F.parts.name()) {
                if let (Some(item), Some(qty)) = (row.read(l.item)?, row.read(l.qty)?) {
                    *out.parts.entry(item.id()).or_default() += qty;
                }
            }
        }
        Ok(out)
    }

    /// The most pieces of `item` that `kits` kits give back, when the assembly put `all` of them
    /// into its `made` kits: their share to the thousandth, and no more than the documents left.
    fn limit(&self, item: Id, (all, made): (Qty, Qty), kits: Qty) -> Qty {
        let Some(share) = (all.decimal() * kits.decimal()).checked_div(made.decimal()) else {
            // An assembly of no kits gives nothing back.
            return Qty::ZERO;
        };
        let left = match self.parts.get(&item) {
            Some(took) => all - *took,
            None => all,
        };
        Qty::new(share).min_of(left).max_of(Qty::ZERO)
    }
}

/// What the documents on an assembly left of it: the kits, and what each component gives back, a
/// row per item in the order of the assembly.
struct KitsLeft {
    kits: Qty,
    parts: Vec<(Ref<Item>, Qty)>,
}

/// The quantity of each component of an assembly, a row per item in its order.
fn component_sums(components: &[Row]) -> Result<Vec<(Ref<Item>, Qty)>> {
    let c = KitComponentLine::F;
    let mut sums: Vec<(Ref<Item>, Qty)> = Vec::with_capacity(components.len());
    for component in components {
        if let (Some(item), Some(qty)) = (component.read(c.item)?, component.read(c.qty)?) {
            match sums.iter_mut().find(|(i, _)| *i == item) {
                Some((_, sum)) => *sum += qty,
                None => sums.push((item, qty)),
            }
        }
    }
    Ok(sums)
}

impl KitsLeft {
    /// `in_stock`: the kits in the warehouse, when the assembly is posted; the rest of the assembly has been
    /// sold, so no more of them is offered.
    fn of(
        made: Qty,
        components: &[Row],
        docs: &[Document],
        in_stock: Option<Qty>,
    ) -> Result<KitsLeft> {
        let taken = TakenApart::of(docs)?;
        let left = (made - taken.kits).max_of(Qty::ZERO);
        let kits = match in_stock {
            Some(stock) => left.min_of(stock),
            None => left,
        };
        let mut parts = component_sums(components)?;
        for (item, qty) in &mut parts {
            *qty = taken.limit(item.id(), (*qty, made), kits);
        }
        Ok(KitsLeft { kits, parts })
    }

    fn rows(&self) -> Vec<Row> {
        let l = KitPartLine::F;
        let parts = self.parts.iter().filter(|(_, qty)| qty.is_positive());
        parts
            .map(|(item, qty)| {
                let mut row = Row::new();
                row.write(l.item, *item);
                row.write(l.qty, *qty);
                row
            })
            .collect()
    }
}

/// The kits of `doc` in its warehouse at its moment, zero when all of them have left; `None` when
/// the `assembly` has not brought them yet.
fn kits_in_stock(
    ctx: &dyn BoundedReads,
    doc: &Document,
    assembly: &Document,
) -> Result<Option<Qty>> {
    if !assembly.is_posted() {
        return Ok(None);
    }
    let f = KitDisassemblyHeader::F;
    let (Some(warehouse), Some(kit)) = (doc.header.read(f.warehouse)?, doc.header.read(f.kit)?)
    else {
        return Ok(None);
    };
    let books = WarehouseBooks::of(doc, warehouse).balances(ctx)?;
    Ok(Some(match books.get(&kit) {
        Some((qty, _)) if qty.is_positive() => *qty,
        _ => Qty::ZERO,
    }))
}

/// The parts of `doc` after its number of kits has changed. The rows that hold the parts of the
/// former number of kits follow it; a row with less of a part (a broken cup) was typed and stays.
/// The former number is the one that the fullest row stands for.
fn follow_kits(doc: &mut Document, made: Qty, components: &[Row]) -> Result<()> {
    let Some(kits) = doc.header.read(KitDisassemblyHeader::F.qty)? else {
        return Ok(());
    };
    let l = KitPartLine::F;
    let components = component_sums(components)?;
    let whole = |item: Ref<Item>| components.iter().find(|(i, _)| *i == item).map(|(_, q)| *q);
    let none_taken = TakenApart::default();
    let rows = doc
        .tables
        .entry(KitDisassemblyTables::F.parts.name().to_string())
        .or_default();

    let mut former = Qty::ZERO;
    for row in rows.iter() {
        if let (Some(item), Some(qty)) = (row.read(l.item)?, row.read(l.qty)?)
            && let Some(all) = whole(item)
            && let Some(stands_for) = (qty.decimal() * made.decimal()).checked_div(all.decimal())
        {
            former = former.max_of(Qty::new(stands_for));
        }
    }
    for row in rows.iter_mut() {
        let (Some(item), Some(qty)) = (row.read(l.item)?, row.read(l.qty)?) else {
            continue;
        };
        if let Some(all) = whole(item)
            && none_taken.limit(item.id(), (all, made), former) == qty
        {
            row.write(l.qty, none_taken.limit(item.id(), (all, made), kits));
        }
    }
    Ok(())
}

const NOT_A_COMPONENT: &str =
    "Цієї номенклатури немає серед комплектуючих «Комплектації», на підставі якої введено документ";

/// «Розукомплектування».
pub struct KitDisassemblyType;

impl DocumentType for KitDisassemblyType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            KitDisassembly::CODE,
            "Розукомплектування",
            "Розукомплектування",
        )
        .moves(&[StockRecord::CODE])
        .number_prefix("РКМ-")
        .printable()
        .based_on_type::<KitAssembly>()
        // The assembly only fills the warehouse, the kit and the parts: it names no deal.
        .capability(module_sdk_ledger::Cap::Basis(BasisDeal::Fills))
        .base_date(BaseDate::consumes(
            "розукомплектовують набір, зібраний цим документом",
        ))
        .base_side(
            BaseSide::header(KitDisassemblyHeader::F.kit)
                .fixed()
                .message(
                    "Документ введено на підставі «{base}» набору «{expected}», а не «{value}»",
                ),
        )
        .header_of::<KitDisassemblyHeader>()
        .tables_of::<KitDisassemblyTables>()
    }

    fn fields_changed(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        changed: &[String],
    ) -> Result<()> {
        if !changed
            .iter()
            .any(|c| KitDisassemblyHeader::F.qty == c.as_str())
        {
            return Ok(());
        }
        let Some(assembly) = assembly_of(ctx, doc.based_on)? else {
            return Ok(());
        };
        let Some(made) = assembly.header.read(KitAssemblyHeader::F.qty)? else {
            return Ok(());
        };
        follow_kits(
            doc,
            made,
            assembly.rows(KitAssemblyTables::F.components.name()),
        )
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let f = KitDisassemblyHeader::F;
        let costs = assembly_costs(ctx, doc)?;
        let Some(basis) = doc.header.read(f.basis)? else {
            return Ok(());
        };
        let books = doc
            .header
            .read(f.warehouse)?
            .map(|w| WarehouseBooks::of(doc, w));
        let balances = match (basis, &books) {
            (DisassemblyBasis::SameGoodsCost, Some(b)) => b.balances(ctx)?,
            _ => HashMap::new(),
        };

        let l = KitPartLine::F;
        let rows = doc
            .tables
            .entry(KitDisassemblyTables::F.parts.name().to_string())
            .or_default();
        for row in rows.iter_mut() {
            let Some(item) = row.read(l.item)? else {
                continue;
            };
            let own = row.read(l.base_price)?.is_some();
            let price = match basis {
                // The cost of the assembly is a fact, not a suggestion: it is shown anew.
                DisassemblyBasis::AssemblyCost => costs
                    .as_ref()
                    .and_then(|c| c.components.get(&item.id()))
                    .and_then(|(qty, cost)| cost.unit_price(*qty)),
                _ if own => continue,
                DisassemblyBasis::SalePrice => card_price(ctx, item)?,
                DisassemblyBasis::SameGoodsCost => match &books {
                    Some(b) => {
                        let price = match balances.get(&item) {
                            Some(book) => b.unit_cost(ctx, item, *book)?,
                            None => b.last_unit_cost(ctx, item)?,
                        };
                        Some(price).filter(|p| !p.is_zero())
                    }
                    None => None,
                },
                DisassemblyBasis::PlannedCost => None,
            };
            row.write_opt(l.base_price, price);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = KitDisassemblyHeader::read(&doc.header)?;
        let rows = doc.table(KitDisassemblyTables::F.parts)?;
        // The calculator reads the costs of the parts from the assembly at every recalculation; the
        // weights of such a document only stand in for them.
        if h.basis == DisassemblyBasis::AssemblyCost {
            check_batch(ctx, doc, &h)?;
        }
        let (as_in, weights) = match h.basis {
            DisassemblyBasis::AssemblyCost => {
                let costs =
                    assembly_costs(ctx, doc)?.ok_or_else(|| Error::business(NO_ASSEMBLY))?;
                let weights: Vec<Amount> = rows
                    .iter()
                    .map(|r| {
                        costs
                            .cost_of(r.item.id(), r.qty)
                            .ok_or_else(|| Error::business(NOT_A_COMPONENT))
                    })
                    .collect::<Result<_>>()?;
                (doc.based_on, weights)
            }
            DisassemblyBasis::SalePrice
            | DisassemblyBasis::SameGoodsCost
            | DisassemblyBasis::PlannedCost => (
                None,
                rows.iter()
                    .map(|r| {
                        let price = r.base_price.ok_or_else(|| Error::business(NO_PRICE))?;
                        Ok(price * r.qty)
                    })
                    .collect::<Result<_>>()?,
            ),
        };

        let stock = StockAccounts::for_posting(ctx)?;
        let chart = ctx.chart()?;
        let mut parts = Vec::with_capacity(rows.len());
        for (row, weight) in rows.iter().zip(weights) {
            parts.push(Part {
                to: StockPlace::stock(
                    h.warehouse.id(),
                    stock.of(ctx, &row.item.id())?.into_account().as_ref(),
                ),
                item: row.item.id(),
                qty: row.qty,
                weight,
            });
        }
        let mut dr = GlSide::new(acc::OTHER_OPERATING_EXPENSE_ITEMS.code());
        if let Some(item) = ExpenseItem::OTHER.find(ctx)? {
            dr = dr.sub(ExpenseItem::CODE, item.id());
        }
        let mut set = MovementSet::new();
        set.value(
            &chart,
            Valuation::Split {
                from: StockPlace::stock(
                    h.warehouse.id(),
                    stock.of(ctx, &h.kit.id())?.into_account().as_ref(),
                ),
                item: h.kit.id(),
                qty: h.qty,
                batch: as_in,
                parts,
                as_in,
                dr,
                content: format!("Розукомплектування {}", doc.number),
                line: 1,
            },
        );
        Ok(set)
    }
}

/// Under FIFO the document takes apart the kits of its own assembly (НП(С)БО 9 п. 15, 20): refuses
/// when fewer of them are left in the warehouse, because another kit cost what its assembly did.
fn check_batch(ctx: &PostingCtx<'_>, doc: &Document, h: &KitDisassemblyHeader) -> Result<()> {
    let Some(assembly) = doc.based_on else {
        return Ok(());
    };
    let method = module_sdk_ledger::stock::method_of(ctx, &doc.org, h.kit, doc.date)?;
    if method != InventoryMethod::Fifo {
        return Ok(());
    }
    let f = StockRecord::F;
    let left = ctx
        .balance_total(
            StockRecord::CODE,
            &DimFilter::new()
                .dim(f.warehouse, &h.warehouse)
                .dim(f.item, &h.kit)
                .eq(f.batch.name(), assembly),
        )?
        .qty(f.qty.name())?
        .max_of(Qty::ZERO);
    if h.qty <= left {
        return Ok(());
    }
    Err(Error::field(
        KitDisassemblyHeader::F.qty.name(),
        format!(
            "На складі лишилося {} шт. наборів, зібраних цією «Комплектацією». Інші набори розукомплектовуйте на підставі тієї «Комплектації», якою їх зібрано",
            format::qty(left)
        ),
    ))
}

/// «Типова ціна» of the card, the sale price the program knows.
fn card_price(ctx: &dyn module_sdk_ledger::BoundedReads, item: Ref<Item>) -> Result<Option<Price>> {
    let f = ItemData::F.default_price;
    match ctx.catalog_item_opt(&item.id())? {
        Some(card) => Ok(card.data.read(f)?.filter(|p| p.is_positive())),
        None => Ok(None),
    }
}

const NO_PRICE: &str = "Вкажіть ціну для розподілу: без неї частку вартості набору не визначити";

const NO_ASSEMBLY: &str = "Вартість із «Комплектації» можна взяти, лише якщо документ введено на її підставі: введіть його з «Комплектації» або оберіть іншу базу розподілу";

/// The invariants: parts other than the kit, each once; a price for every part, except in a document
/// on an assembly, which takes no more of a component than it put into the kits.
impl DocInvariants for KitDisassembly {
    type Reading = DocDraft<KitDisassembly>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let f = KitDisassemblyHeader::F;
        let h = &doc.header;
        refuse_sale_store(ctx, &doc.doc.org, f.warehouse, h.warehouse, errors)?;
        if !h.qty.is_some_and(Qty::is_positive) {
            errors.push(f.qty.error("Кількість наборів має бути більшою за нуль"));
        }
        let table = KitDisassemblyTables::F.parts;
        let l = KitPartLine::F;
        let parts = &doc.tables.parts;
        let rows: Vec<GoodsRow> = parts
            .iter()
            .map(|r| GoodsRow {
                item: r.item,
                qty: r.qty,
            })
            .collect();
        check_goods_rows(ctx, table, (l.item, l.qty), &rows, errors)?;

        for (i, row) in parts.iter().enumerate() {
            let Some(item) = row.item else { continue };
            let problem = if Some(item) == h.kit {
                Some("Набір не може бути власною частиною: оберіть іншу номенклатуру")
            } else if parts.iter().take(i).any(|r| r.item == Some(item)) {
                Some("Ця номенклатура вже є в іншому рядку: об'єднайте кількість")
            } else {
                None
            };
            if let Some(text) = problem {
                errors.push(FieldError::new(path(table, i, l.item), text));
            }
        }
        if h.basis == Some(DisassemblyBasis::AssemblyCost) {
            return check_assembly_parts(ctx, doc, errors);
        }
        for (i, row) in parts.iter().enumerate() {
            if !row.base_price.is_some_and(|p| p.is_positive()) {
                errors.push(FieldError::new(path(table, i, l.base_price), NO_PRICE));
            }
        }
        Ok(())
    }
}

/// The refusal of `qty` pieces of a part of `kits` kits: how many the assembly put into its own.
fn too_many_parts(costs: &AssemblyCosts, all: Qty, (kits, qty): (Qty, Qty)) -> String {
    format!(
        "«Комплектація» взяла {} на {} шт. наборів — для {} шт. кількість {} завелика",
        format::qty(all),
        format::qty(costs.kits),
        format::qty(kits),
        format::qty(qty),
    )
}

/// The parts of a kit put together in the program: components of the assembly, in no larger a
/// quantity than the kits taken apart hold. All the documents on one assembly take apart no more
/// kits than it made: another kit costs what its own assembly cost.
fn check_assembly_parts(
    ctx: &dyn PostingReads,
    doc: &DocDraft<KitDisassembly>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = KitDisassemblyHeader::F;
    let Some(costs) = assembly_costs(ctx, &doc.doc)? else {
        errors.push(f.basis.error(NO_ASSEMBLY));
        return Ok(());
    };
    // A blank number of kits is refused by its own check.
    let Some(kits) = doc.header.qty else {
        return Ok(());
    };
    let taken = match doc.doc.based_on {
        Some(assembly) => Taken::of(ctx, AnyDocRef(assembly), &doc.doc.id)?,
        None => return Ok(()),
    };
    let taken = TakenApart::of(taken.docs()?)?;
    let left = costs.kits - taken.kits;
    if kits > left {
        errors.push(f.qty.error(format!(
            "«Комплектація» зібрала {}, інші документи вже розукомплектували {}: лишилося {}",
            format::qty(costs.kits),
            format::qty(taken.kits),
            format::qty(left)
        )));
        return Ok(());
    }
    check_parts_left(doc, kits, &costs, &taken, errors);
    Ok(())
}

/// The parts of `kits` kits against the components of the assembly and what is left of them.
fn check_parts_left(
    doc: &DocDraft<KitDisassembly>,
    kits: Qty,
    costs: &AssemblyCosts,
    taken: &TakenApart,
    errors: &mut Vec<FieldError>,
) {
    let table = KitDisassemblyTables::F.parts;
    let l = KitPartLine::F;
    for (i, row) in doc.tables.parts.iter().enumerate() {
        let (Some(item), Some(qty)) = (row.item, row.qty) else {
            continue;
        };
        match costs.components.get(&item.id()) {
            None => errors.push(FieldError::new(path(table, i, l.item), NOT_A_COMPONENT)),
            Some((all, _)) => {
                if qty > taken.limit(item.id(), (*all, costs.kits), kits) {
                    errors.push(FieldError::new(
                        path(table, i, l.qty),
                        too_many_parts(costs, *all, (kits, qty)),
                    ));
                }
            }
        }
    }
}

/// «Розукомплектування» на підставі «Комплектації»: its warehouse, the kits that the other documents
/// left and the warehouse still has, and their components.
impl FromBasis<KitAssembly> for KitDisassembly {
    fn from_basis(
        assembly: &DocDraft<KitAssembly>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let f = KitDisassemblyHeader::F;
        doc.header.write_opt(f.warehouse, assembly.header.warehouse);
        doc.header.write_opt(f.kit, assembly.header.kit);
        let components = assembly.doc.rows(KitAssemblyTables::F.components.name());
        let Some(made) = assembly.header.qty else {
            return Err(Error::business(NO_ASSEMBLY));
        };
        let in_stock = kits_in_stock(ctx, doc, &assembly.doc)?;
        let left = taken.rest(|docs| KitsLeft::of(made, components, docs, in_stock))?;
        doc.header.write(f.qty, left.get().kits);
        doc.tables.insert(
            KitDisassemblyTables::F.parts.name().to_string(),
            left.get().rows(),
        );
        doc.comment = format!("Розукомплектування за документом {}", assembly.doc.number);
        Ok(left.map(|_| ()))
    }
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(KitDisassemblyType)
        .print(print::kit_disassembly_act::KitDisassemblyAct)
        .moves_stock()
        .typed::<KitDisassembly>()
        .invariants()
        .based_on::<KitAssembly>();
}
