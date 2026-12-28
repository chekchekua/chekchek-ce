//! «Повернення товарів з магазину» (`retail.transfer_out`): goods leave a store kept at sale prices
//! for a wholesale warehouse (at cost) or for another store.
//!
//! The sale value of a row is the accounting price × quantity; its markup is `round2(sale × K_t)`,
//! and the cost is `sale − markup`.
//!
//! * To a warehouse: Dt 281 (26 for an own product) [item, to] Ct 282 [item, store] = cost (qty);
//!   Dt 285 Ct 282 = markup; a primary receipt of `stock` on the warehouse (batch = this document,
//!   amount = cost), so that the `inventory.costing` calculator sees a new layer.
//! * To another store: Dt 282 [item, to] Ct 282 [item, from] = cost (qty); Dt 285 [from] Ct 282
//!   [item, from] = markup; the receiving store values the goods at its own price: Dt 282
//!   [item, to] Ct 285 [to] = saleTo − cost (below cost: Dt 946 Ct 282 [to], П(С)БО 9 п. 25).

/// Print forms of the document.
pub mod print {
    pub mod retail_return_waybill;
}

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::{ExpenseItem, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{StockAccounts, StockMove};
use module_sdk_ledger::typed::{DocDraft, DocInvariants};
use module_sdk_ledger::typed::{
    DocFields, DocTables, DocTotals, FieldEnum, FieldSet, Kind, Ref, TypedRow,
};

use super::common::{
    GOODS_LABEL, check_store_item, path, rate_before, row_msg, s282, s285, scope_of,
    store_field_name, store_for_recalc, store_for_validation, store_of, with_qty_282,
};
use super::fields::{StoreField, store_item};
use crate::domain::markup::no_rate_error;
use crate::model::catalogs::Store;
use crate::model::items::WRITEDOWN_ITEM;
use crate::model::policy::RetailPolicy;
use crate::queries::prices::{current_price, fallback_price};
use crate::queries::stock::{doc_moment, stock_balances};
use crate::registers::{RetailStockRecord, price_write, stock_movement};

module_sdk_ledger::document_kind!(
    /// «Повернення товарів з магазину».
    pub RetailTransferOut = "retail.transfer_out"
);
module_sdk_ledger::typed_document!(
    RetailTransferOut => header = TransferOutHeader, tables = TransferOutTables, totals = TransferOutTotals
);

/// Code of the document type.
pub const RETAIL_TRANSFER_OUT: &str = RetailTransferOut::CODE;

/// Where the goods go (`target`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// To a wholesale warehouse, at cost.
    #[value(code = "WAREHOUSE", label = "На склад")]
    Warehouse,
    /// To another store at sale prices.
    #[value(code = "STORE", label = "В інший магазин")]
    Store,
}

/// Values of `target`.
pub const TARGETS: &[(&str, &str)] = Target::OPTIONS;

/// The header: the store, where the goods go and the receiving warehouse.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TransferOutHeader {
    #[field(flatten)]
    pub store: StoreField,
    #[field(label = "Куди", default_value(json!(Target::Warehouse.code())))]
    pub target: Target,
    #[field(label = "Склад або склад магазину-отримувача")]
    pub warehouse_to: Ref<Warehouse>,
}

/// The table parts: the goods.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct TransferOutTables {
    #[table(label = GOODS_LABEL)]
    pub goods: Vec<TransferOutLine>,
}

/// A row: the item and its quantity; the sale value, the markup and the cost as it leaves.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TransferOutLine {
    #[field(label = "Номенклатура", meta = store_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    #[field(
        label = "Сума в цінах продажу",
        hint = "Кількість × облікова ціна; для магазину без обліку за номенклатурою вводиться",
        default
    )]
    pub sale: Amount,
    #[field(label = "Торгова націнка", read_only, default)]
    pub markup: Amount,
    #[field(label = "Собівартість", read_only, default)]
    pub cost: Amount,
    #[field(
        label = "Ціна в магазині-отримувачі",
        hint = "Лише для передачі в інший магазин; типово — ціна отримувача",
        default
    )]
    pub price_to: Price,
}

/// The totals (`fill`).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct TransferOutTotals {
    #[field(no_meta)]
    pub sale: Amount,
    #[field(no_meta)]
    pub markup: Amount,
    #[field(no_meta)]
    pub cost: Amount,
    #[field(no_meta)]
    pub total: Amount,
}

/// A row as it leaves the store.
#[derive(Debug, Clone, PartialEq)]
pub struct OutLine {
    pub item: Ref<Item>,
    pub qty: Qty,
    pub sale: Amount,
    pub markup: Amount,
    pub cost: Amount,
    /// Price and sale value in the receiving store (transfer to a store).
    pub price_to: Price,
    pub sale_to: Amount,
}

/// The rows with their sale value, markup and cost at the document's moment.
pub fn out_lines(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: &Store,
    policy: &RetailPolicy,
    to_store: Option<&Store>,
) -> Result<Vec<OutLine>> {
    let at = MomentBound::Before(doc_moment(doc));
    let mut balances = stock_balances(ctx, &doc.org, store.warehouse, at)?;
    let to_balances = match to_store {
        Some(t) => stock_balances(ctx, &doc.org, t.warehouse, at)?,
        None => Default::default(),
    };
    let store_rate = rate_before(ctx, doc, policy, &scope_of(store, policy, None))?;
    let mut out = Vec::new();
    for row in doc.table_draft(TransferOutTables::F.goods).strict()? {
        let Some(item) = row.item else {
            continue;
        };
        // saturate: a blank quantity is rejected by the row check (validate: not positive)
        let qty = row.qty.unwrap_or_default();
        let sale = if store.item_accounting {
            let fallback = fallback_price(ctx, &doc.org, store.warehouse, item, doc.date)?;
            let b = balances.entry(Some(item)).or_default();
            b.issue(qty, fallback).0
        } else {
            // saturate: a blank sales value is rejected by the row check (validate: not positive)
            row.sale.unwrap_or_default()
        };
        let rate = if policy.per_item(store.item_accounting) {
            // Per-item 285: the markup share of the item's balance.
            let scope = scope_of(store, policy, Some(item));
            rate_before(ctx, doc, policy, &scope)?.rate
        } else {
            store_rate.rate
        };
        let markup = match rate {
            Some(k) => k.markup_of(sale),
            None if sale.is_zero() => Amount::ZERO,
            None => return Err(no_rate_error(&store.name)),
        };
        let (price_to, sale_to) = match to_store {
            Some(t) => {
                // saturate: no price of the receiving store entered: its current price is taken right below
                let explicit = row.price_to.unwrap_or_default();
                let price = if explicit.is_positive() {
                    explicit
                } else {
                    // saturate: an item with no stock in the receiving store has a zero balance;
                    // the current price comes from the card
                    let b = to_balances.get(&Some(item)).copied().unwrap_or_default();
                    let p = current_price(ctx, &doc.org, t.warehouse, item, b, doc.date)?;
                    if p.is_positive() {
                        p
                    } else {
                        // saturate: a line of zero quantity has no unit price (refused by the check of the row)
                        sale.unit_price(qty).unwrap_or_default()
                    }
                };
                (price, price * qty)
            }
            None => (Price::ZERO, Amount::ZERO),
        };
        out.push(OutLine {
            item,
            qty,
            sale,
            markup,
            cost: sale - markup,
            price_to,
            sale_to,
        });
    }
    Ok(out)
}

/// The receiving store of a transfer to another store; `None` for a transfer to a warehouse, or
/// while the warehouse does not belong to any of the organization's stores at sale prices.
fn target_store(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Store>> {
    let h = TransferOutHeader::read_draft(&doc.header).strict()?;
    if h.target != Some(Target::Store) {
        return Ok(None);
    }
    let Some(wh) = h.warehouse_to else {
        return Ok(None);
    };
    Ok(Store::of_org_by_warehouse(ctx, &doc.org, wh)?.filter(|s| s.at_sale_prices))
}

pub struct RetailTransferOutType;

impl DocumentType for RetailTransferOutType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            RETAIL_TRANSFER_OUT,
            "Повернення товарів з магазину",
            "Повернення товарів з магазину",
        )
        .total_labels(&[
            ("sale", "У цінах продажу"),
            ("markup", "Торгова націнка"),
            ("cost", "Собівартість"),
            module_sdk_ledger::meta::total_labels::TOTAL,
        ])
        .moves(&[module_sdk_ledger::stock::STOCK, RetailStockRecord::CODE])
        .number_prefix("ПВМ-")
        .header_of::<TransferOutHeader>()
        .tables_of::<TransferOutTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // saturate(input): `fill` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let h = TransferOutHeader::read_draft(&doc.header).value;
        let Some(store) = store_for_recalc(ctx, doc, h.store.store)? else {
            return Ok(());
        };
        if !store.at_sale_prices {
            return Ok(());
        }
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let to = target_store(ctx, doc)?;
        // A data error (no sale value at 282 for the average percentage) leaves the rows and totals
        // unchanged and is shown by `check(Edit)`; posting rejects the document with it.
        let lines = match out_lines(ctx, doc, &store, &policy, to.as_ref()) {
            Ok(lines) => lines,
            Err(e) if super::common::is_data_error(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        let (mut sale, mut markup, mut cost) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
        let mut lines = lines.into_iter();
        let f = TransferOutLine::F;
        for row in doc.rows_mut(TransferOutTables::F.goods.name()) {
            if row.read(f.item)?.is_none() {
                continue;
            }
            let Some(l) = lines.next() else { break };
            row.write(f.sale, l.sale);
            row.write(f.markup, l.markup);
            row.write(f.cost, l.cost);
            sale += l.sale;
            markup += l.markup;
            cost += l.cost;
        }
        let t = TransferOutTotals::F;
        doc.totals.write(t.sale, sale);
        doc.totals.write(t.markup, markup);
        doc.totals.write(t.cost, cost);
        doc.totals.write(t.total, sale);
        Ok(())
    }

    fn judges(&self) -> bool {
        true
    }

    /// The refusal of the rows (the average markup of the store without its sale value): the
    /// form of the stored document warns with it by the verdict of the document.
    fn judge(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
    ) -> Result<module_sdk_ledger::DocJudgement> {
        let h = TransferOutHeader::read_draft(&doc.header).strict()?;
        let refusal = match store_for_recalc(ctx, doc, h.store.store)? {
            Some(store) if store.at_sale_prices => {
                let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
                let to = target_store(ctx, doc)?;
                super::common::calc_refusal(out_lines(ctx, doc, &store, &policy, to.as_ref()))
            }
            _ => None,
        };
        Ok(module_sdk_ledger::DocJudgement {
            posting_refusal: refusal,
            ..Default::default()
        })
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let header = TransferOutHeader::read(&doc.header)?;
        let store = store_of(ctx, doc, header.store.store)?;
        store.require_sale_prices(store_field_name())?;
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let receiver = target_store(ctx, doc)?;
        if header.target == Target::Store && receiver.is_none() {
            return Err(Error::field(
                TransferOutHeader::F.warehouse_to.name(),
                "Склад-отримувач не є складом магазину організації в цінах продажу",
            ));
        }
        let transfer = Transfer {
            ctx,
            doc,
            content: format!(
                "Повернення з магазину {}: {} → {}",
                doc.number,
                store.name,
                ctx.repr(&header.warehouse_to.to_string())?
            ),
            store,
            policy,
        };

        let stock = StockAccounts::for_posting(ctx)?;
        let mut set = MovementSet::new();
        for line in out_lines(
            ctx,
            doc,
            &transfer.store,
            &transfer.policy,
            receiver.as_ref(),
        )? {
            match &receiver {
                None => transfer.to_warehouse(&line, header.warehouse_to, &stock, &mut set)?,
                Some(receiver) => transfer.to_store(&line, receiver, &mut set)?,
            }
            transfer.leave_store(&line, &mut set);
        }
        Ok(set)
    }
}

/// A return or a transfer from a store being posted.
struct Transfer<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    store: Store,
    policy: RetailPolicy,
    content: String,
}

impl Transfer<'_, '_> {
    /// The quantity of a line as 282 of `store` keeps it: none in a store by the sum.
    fn qty_in(&self, store: &Store, line: &OutLine) -> Qty {
        if store.item_accounting {
            line.qty
        } else {
            Qty::ZERO
        }
    }

    /// The goods come back to the warehouse at their cost. The account is the one the item is kept
    /// on there: 281 goods, 26 own products. The return is an operation of its day, not the
    /// correction of an error (Положення № 88 п. 4), so it is no storno of the transfer.
    fn to_warehouse(
        &self,
        line: &OutLine,
        warehouse: Ref<Warehouse>,
        stock: &StockAccounts,
        set: &mut MovementSet,
    ) -> Result<()> {
        let mut entry = acc::entry(
            acc::GOODS_IN_WAREHOUSE.with((line.item, warehouse)),
            s282(&self.store, Some(line.item)),
            line.cost,
        )
        .dr_qty(line.qty)
        .content(self.content.clone());
        entry.dr = stock.of(self.ctx, &line.item.id())?.into_account();
        set.entry(with_qty_282(
            entry,
            &self.store,
            self.qty_in(&self.store, line),
            false,
        ));
        set.movement(
            StockMove::receipt(warehouse.id(), line.item.id())
                .batch(self.doc.id)
                .qty(line.qty)
                .amount(line.cost)
                .movement(),
        );
        Ok(())
    }

    /// The goods go to another store at sale prices: their cost and the markup of its own prices.
    fn to_store(&self, line: &OutLine, receiver: &Store, set: &mut MovementSet) -> Result<()> {
        let item = Some(line.item);
        let mut entry = acc::entry(s282(receiver, item), s282(&self.store, item), line.cost)
            .content(self.content.clone());
        if receiver.item_accounting {
            entry = entry.dr_qty(line.qty);
        }
        set.entry(with_qty_282(
            entry,
            &self.store,
            self.qty_in(&self.store, line),
            false,
        ));

        let markup = line.sale_to - line.cost;
        if markup.is_negative() {
            let expense = self
                .ctx
                .require_catalog_by_code(ExpenseItem::CODE, WRITEDOWN_ITEM)?;
            set.entry(
                acc::entry(
                    acc::INVENTORY_IMPAIRMENT.with(Some(Ref::new(expense.id))),
                    s282(receiver, item),
                    -markup,
                )
                .content(format!(
                    "Ціна в магазині-отримувачі нижча за собівартість (НП(С)БО 9 п. 25), {}",
                    self.doc.number
                )),
            );
        } else {
            set.entry(
                acc::entry(
                    s282(receiver, item),
                    s285(receiver, &self.policy, item),
                    markup,
                )
                .content(format!(
                    "Торгова націнка магазину-отримувача, {}",
                    self.doc.number
                )),
            );
        }

        set.movement(stock_movement(
            receiver.warehouse,
            item.filter(|_| receiver.item_accounting),
            1,
            self.qty_in(receiver, line),
            line.sale_to,
        ));
        if receiver.item_accounting {
            set.info(price_write(
                self.doc,
                receiver.warehouse,
                line.item,
                line.price_to,
                self.doc.seq,
            ));
        }
        Ok(())
    }

    /// The markup of the goods that left the store, and its stock.
    fn leave_store(&self, line: &OutLine, set: &mut MovementSet) {
        let item = Some(line.item);
        set.entry(
            acc::entry(
                s285(&self.store, &self.policy, item),
                s282(&self.store, item),
                line.markup,
            )
            .content(format!("Списання торгової націнки, {}", self.doc.number)),
        );
        set.movement(stock_movement(
            self.store.warehouse,
            item.filter(|_| self.store.item_accounting),
            -1,
            self.qty_in(&self.store, line),
            line.sale,
        ));
    }
}

/// The invariants of «Повернення товарів з магазину» (`module_sdk_ledger::typed::DocInvariants`):
/// the store at sale prices, the receiver by the target, the rows.
impl DocInvariants for RetailTransferOut {
    type Reading = DocDraft<RetailTransferOut>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        draft.strict_problems()?;
        let doc = &draft.doc;
        let h = &draft.header;
        let store = store_for_validation(ctx, doc, h.store.store, errors)?;
        if let Some(s) = &store
            && let Err(Error::Validation { messages }) = s.require_sale_prices(store_field_name())
        {
            errors.extend(messages);
        }
        let to_field = TransferOutHeader::F.warehouse_to.name();
        if let Some(to) = h.warehouse_to {
            let other = Store::by_warehouse(ctx, to)?;
            if store.as_ref().is_some_and(|s| s.warehouse == to) {
                errors.push(FieldError::new(
                    to_field,
                    "Склад-отримувач має відрізнятися від складу магазину",
                ));
            } else if h.target == Some(Target::Store) {
                match other {
                    Some(o) if o.org == doc.org && o.at_sale_prices => {}
                    _ => errors.push(FieldError::new(
                        to_field,
                        format!(
                            "Склад «{}» не є складом магазину організації в цінах продажу",
                            ctx.repr(&to.to_string())?
                        ),
                    )),
                }
            } else if let Some(o) = other
                && o.at_sale_prices
            {
                errors.push(FieldError::new(
                    to_field,
                    format!(
                        "Склад «{}» — склад магазину «{}» у цінах продажу: оберіть «В інший магазин»",
                        ctx.repr(&to.to_string())?,
                        o.name
                    ),
                ));
            }
        }
        let goods = TransferOutTables::F.goods;
        let f = TransferOutLine::F;
        let rows = &draft.tables.goods;
        if rows.is_empty() {
            errors.push(FieldError::new(
                goods.name(),
                "Додайте хоча б один рядок товарів",
            ));
        }
        let itemised = store.as_ref().is_none_or(|s| s.item_accounting);
        for (i, row) in rows.iter().enumerate() {
            let msg = |m: &str| row_msg(GOODS_LABEL, i, m);
            if let Some(item) = row.item {
                check_store_item(ctx, item, path(goods, i, f.item), msg, errors)?;
            }
            if !row.qty.is_some_and(|value| value.is_positive()) {
                errors.push(FieldError::new(
                    path(goods, i, f.qty),
                    msg("кількість має бути більшою за нуль"),
                ));
            }
            if !itemised && !row.sale.is_some_and(|value| value.is_positive()) {
                errors.push(FieldError::new(
                    path(goods, i, f.sale),
                    msg("вкажіть суму товару в цінах продажу"),
                ));
            }
        }
        Ok(())
    }
}

/// Registers the document type.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    use module_sdk_ledger::stock::MovesStock;
    m.document(RetailTransferOutType)
        .place(crate::model::MODULE, 40)
        .moves_stock()
        .typed::<RetailTransferOut>()
        .invariants();
}

/// Registers the print forms of the document.
pub(super) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::retail_return_waybill::ReturnWaybill);
}
