//! Posting of a write-off (the table of entries is in the document type's documentation): 947 at
//! cost, 285 for the markup, 072 / 375 by row kind, the VAT of a conditional supply (п. 198.5 ПКУ)
//! on flagged rows, `retail.stock`.

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::kinds::{ExpenseItem, Tax};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Kind, Ref, RegisterRecord};

use super::excise::{self, LossExcise};
use super::{LossKind, OffLine, WriteoffHeader, off_lines};
use crate::documents::common::{s282, s285, store_field_name, store_of, with_qty_282};
use crate::documents::shortage_vat::{ConditionalVat, ShortageGoods};
use crate::model::catalogs::Store;
use crate::model::excise::{ExciseGroup, LOSS_ITEM, TAX, side};
use crate::model::items::{NATURAL_LOSS_ITEM, RECOVERY_ITEM, SHORTAGE_ITEM};
use crate::model::policy::RetailPolicy;
use crate::registers::{RetailExciseRecord, stock_movement};

/// The movements of a write-off.
pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let header = WriteoffHeader::read(&doc.header)?;
    let store = store_of(ctx, doc, header.store.store)?;
    store.require_sale_prices(store_field_name())?;
    let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
    let writeoff = Writeoff {
        items: LossItems::find(ctx)?,
        doc,
        store,
        policy,
    };
    // The flag of each row is derived from its kind (`loss_kind::vat_mark`) or by the accountant.
    let vat_payer = ctx.is_vat_payer(&doc.org, doc.date)?;
    let mut vat = ConditionalVat::new(ctx, doc, writeoff.items.shortage)?;
    let mut missing = ShortageGoods::new(ctx, doc, &writeoff.store)?;

    let mut set = MovementSet::new();
    let lines = off_lines(ctx, doc, &writeoff.store, &writeoff.policy)?;
    for line in &lines {
        writeoff.goods(line, &mut set);
        writeoff.compensation(line, &mut set);
        if !vat_payer {
            continue;
        }
        // Every row leaves the shelf, in the order of the document, also without the flag.
        let bought = missing.take(line.item, line.qty, line.cost)?;
        if line.conditional && line.kind != LossKind::NaturalLoss {
            let content = "ПДВ на нестачу (п. 198.5 ПКУ)";
            vat.accrue(&missing.by_rate(line.item, bought)?, content, &mut set)?;
        }
    }
    vat.events(&mut set);
    writeoff.excise(ctx, &excise::of_lines(ctx, doc, &lines)?, &mut set)?;
    Ok(set)
}

/// The items of expenses and income of a write-off.
struct LossItems {
    natural_loss: Ref<ExpenseItem>,
    shortage: Ref<ExpenseItem>,
    recovery: Ref<IncomeItem>,
}

impl LossItems {
    fn find(ctx: &PostingCtx<'_>) -> Result<LossItems> {
        let expense = |code| -> Result<Ref<ExpenseItem>> {
            Ok(Ref::new(
                ctx.require_catalog_by_code(ExpenseItem::CODE, code)?.id,
            ))
        };
        let recovery = ctx.require_catalog_by_code(IncomeItem::CODE, RECOVERY_ITEM)?;
        Ok(LossItems {
            natural_loss: expense(NATURAL_LOSS_ITEM)?,
            shortage: expense(SHORTAGE_ITEM)?,
            recovery: Ref::new(recovery.id),
        })
    }
}

/// A write-off being posted.
struct Writeoff<'a> {
    doc: &'a Document,
    store: Store,
    policy: RetailPolicy,
    items: LossItems,
}

impl Writeoff<'_> {
    /// The goods leave 282: their cost to 947, their markup against 285.
    fn goods(&self, line: &OffLine, set: &mut MovementSet) {
        let (store, number) = (&self.store, &self.doc.number);
        let qty = if store.item_accounting {
            line.qty
        } else {
            Qty::ZERO
        };
        let expense = match line.kind {
            LossKind::NaturalLoss => self.items.natural_loss,
            LossKind::Unknown | LossKind::Culpable | LossKind::Spoilage => self.items.shortage,
        };
        set.entry(with_qty_282(
            acc::entry(
                acc::SHORTAGES_AND_SPOILAGE.with(Some(expense)),
                s282(store, line.item),
                line.cost,
            )
            .content(format!("{}, {number}", line.kind.label())),
            store,
            qty,
            false,
        ));
        set.entry(
            acc::entry(
                s285(store, &self.policy, line.item),
                s282(store, line.item),
                line.markup,
            )
            .content(format!("Списання торгової націнки на нестачу, {number}")),
        );
        set.movement(stock_movement(
            store.warehouse,
            line.item,
            -1,
            qty,
            line.sale,
        ));
    }

    /// The retail excise of beer and alcohol that count as sold (ПКУ пп. 14.1.212).
    fn excise(
        &self,
        ctx: &PostingCtx<'_>,
        lost: &[LossExcise],
        set: &mut MovementSet,
    ) -> Result<()> {
        if lost.is_empty() {
            return Ok(());
        }
        let tax = ctx.require_catalog_by_code(Tax::CODE, TAX.code())?;
        let budget = side(&ctx.chart()?, Ref::new(tax.id), self.store.warehouse);
        let item = ctx.require_catalog_by_code(ExpenseItem::CODE, LOSS_ITEM)?;
        let expense = acc::OTHER_OPERATING_EXPENSE_ITEMS.with(Some(Ref::new(item.id)));
        for line in lost {
            set.entry(
                acc::entry(expense.clone(), budget.clone(), line.excise).content(format!(
                    "Акцизний податок із зіпсованих і відсутніх товарів (пп. 14.1.212 ПКУ), {}",
                    self.doc.number
                )),
            );
            set.movement(
                RetailExciseRecord {
                    warehouse: Some(self.store.warehouse),
                    group: Some(ExciseGroup::Lost),
                    item: Some(line.item),
                    base: line.base,
                    excise: line.excise,
                }
                .movement(1),
            );
        }
        Ok(())
    }

    /// Who compensates the loss: the culprit, or nobody yet.
    fn compensation(&self, line: &OffLine, set: &mut MovementSet) {
        let number = &self.doc.number;
        match (line.kind, line.person) {
            // П(С)БО 9 п. 27: «Суми нестач і втрат від псування цінностей до прийняття рішення про
            // конкретних винуватців відображаються на позабалансових рахунках»; Положення № 879,
            // розд. IV п. 4 абз. 5; МР № 2 п. 5.7. So the off-balance account 072 is used, for
            // spoilage too.
            (LossKind::Unknown, _) | (LossKind::Spoilage, None) => {
                let what = if line.kind == LossKind::Spoilage {
                    "Втрати від псування до встановлення винних"
                } else {
                    "Нестача до встановлення винних"
                };
                set.entry(
                    GlEntry::debit_only(acc::UNCOMPENSATED_SHORTAGES.code(), line.cost)
                        .content(format!("{what}, {number}")),
                );
            }
            // The culprit is known: the amount to recover (КМУ № 116), no 072.
            (LossKind::Culpable | LossKind::Spoilage, Some(person)) => {
                if line.recovery.is_positive() {
                    set.entry(
                        acc::entry(
                            acc::DAMAGES_RECEIVABLE.with(person),
                            acc::WRITTEN_OFF_ASSETS_RECOVERED.with(Some(self.items.recovery)),
                            line.recovery,
                        )
                        .content(format!("Збиток, що відшкодовує винна особа, {number}")),
                    );
                }
            }
            (LossKind::Culpable, None) | (LossKind::NaturalLoss, _) => {}
        }
    }
}
