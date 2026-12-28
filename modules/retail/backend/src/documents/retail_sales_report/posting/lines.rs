//! What one line of a Z-report books: the revenue by the forms of payment, the VAT, the goods that
//! leave the store or come back, and `retail.sales`.

use module_sdk_ledger::kinds::{ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, RegisterRecord};
use module_sdk_ledger::{acc, acc::Side};

use super::Posting;
use super::accounts::entry;
use super::costs::GoodsAtCost;
use super::shares::LineMoney;
use crate::documents::common::{cost_of_sales, rate_before, s282, s285, scope_of, with_qty_282};
use crate::documents::retail_sales_report::lines::{LineKind, ZLine};
use crate::documents::retail_sales_report::meta::Pay;
use crate::documents::retail_sales_report::{EXPIRED_RETURN_VAT_ITEM, adjustment_expired};
use crate::domain::markup::split_markdown;
use crate::model::items::WRITEDOWN_ITEM;
use crate::registers::retail_stock::revaluation;
use crate::registers::{RetailExciseRecord, RetailSalesRecord, ReturnAttrs, stock_movement};

impl Posting<'_, '_> {
    /// The movements of a line. The goods of a store kept at cost go to `at_cost`: the costing
    /// values them for the whole report.
    pub(super) fn line(
        &self,
        line: &ZLine,
        money: &LineMoney,
        at_cost: &mut GoodsAtCost,
    ) -> Result<MovementSet> {
        let mut set = MovementSet::new();
        match line.kind {
            LineKind::Sale => {
                self.sale_revenue(line, money, &mut set)?;
                self.goods_out(line, at_cost, &mut set);
            }
            LineKind::SameDayReturn => {
                self.storno_revenue(line, money, &mut set)?;
                self.goods_out(line, at_cost, &mut set);
            }
            LineKind::EarlierReturn => {
                self.refund(line, money, &mut set)?;
                self.goods_back(line, at_cost, &mut set)?;
            }
        }
        self.retail_excise(line, &mut set)?;
        set.movement(self.sales_movement(line, money)?);
        Ok(set)
    }

    /// The retail excise of beer and alcohol (ПКУ пп. 213.1.9): the tax that the price included
    /// goes from the revenue to 641 of the shop, as the VAT (Інструкція № 291, рах. 70: за дебетом —
    /// «належна сума непрямих податків (акцизного податку, податку на додану вартість …)»). A return
    /// takes it back (п. 217.5): a red storno of the same day, or from the deductions (704).
    fn retail_excise(&self, line: &ZLine, set: &mut MovementSet) -> Result<()> {
        let Some(excise) = &line.excise else {
            return Ok(());
        };
        let (title, budget) = (&self.title, self.accounts.retail_excise()?);
        let booked = match line.kind {
            LineKind::Sale => entry(self.revenue_side(line)?, budget, excise.amount)
                .content(format!("Акцизний податок з роздрібного продажу, {title}")),
            LineKind::SameDayReturn => entry(self.revenue_side(line)?, budget, -excise.amount)
                .content(format!(
                    "Акцизний податок: повернення того самого дня (сторно), {title}"
                )),
            LineKind::EarlierReturn => acc::entry(
                budget,
                acc::REVENUE_DEDUCTIONS.with(line.item),
                excise.amount,
            )
            .content(format!(
                "Акцизний податок: повернення товару, проданого {}, {title}",
                sold_on(line)
            )),
        };
        set.entry(booked);

        let sign = if line.kind == LineKind::Sale { 1 } else { -1 };
        set.movement(
            RetailExciseRecord {
                warehouse: Some(self.store.warehouse),
                group: Some(excise.group),
                item: line.item,
                base: line.taxable().amount(),
                excise: excise.amount,
            }
            .movement(sign),
        );
        Ok(())
    }

    /// The revenue of a sale by the forms of payment, and its VAT.
    fn sale_revenue(&self, line: &ZLine, money: &LineMoney, set: &mut MovementSet) -> Result<()> {
        let title = &self.title;
        for pay in [Pay::Cash, Pay::Card, Pay::Other] {
            set.entry(
                entry(
                    self.money_side(pay)?,
                    self.revenue_side(line)?,
                    money.paid(pay),
                )
                .content(format!("Роздрібна виручка, {title}")),
            );
        }

        if !money.rounded_off.is_zero() {
            // The cash of the check was rounded down: the revenue stays whole (the rounding is no
            // discount, Постанова НБУ № 25 п. 4, 4-1).
            set.entry(
                entry(
                    self.rounding_loss()?,
                    self.revenue_side(line)?,
                    money.rounded_off,
                )
                .content(format!("Заокруглення готівки в чеках, {title}")),
            );
        }

        self.liability(line, line.vat, set)
    }

    /// A return of goods sold the same day: a red storno of the revenue and its VAT.
    fn storno_revenue(&self, line: &ZLine, money: &LineMoney, set: &mut MovementSet) -> Result<()> {
        let title = &self.title;
        set.entry(
            entry(
                self.money_side(line.pay)?,
                self.revenue_side(line)?,
                -money.paid(line.pay),
            )
            .content(format!("Повернення того самого дня (сторно), {title}")),
        );

        if !money.rounded_off.is_zero() {
            set.entry(
                entry(
                    self.revenue_side(line)?,
                    self.rounding_gain()?,
                    money.rounded_off,
                )
                .content(format!("Заокруглення готівки в чеках повернення, {title}")),
            );
        }

        self.liability(line, -line.vat, set)
    }

    fn liability(&self, line: &ZLine, vat: Amount, set: &mut MovementSet) -> Result<()> {
        if self.vat_payer {
            set.entry(
                self.accounts
                    .vat_liability(self.revenue_side(line)?, vat)
                    .content(format!("Податкові зобов'язання з ПДВ, {}", self.title)),
            );
        }
        Ok(())
    }

    /// The refund for goods sold on an earlier day: a deduction from the revenue (704).
    fn refund(&self, line: &ZLine, money: &LineMoney, set: &mut MovementSet) -> Result<()> {
        let title = &self.title;
        let deduction = || acc::REVENUE_DEDUCTIONS.with(line.item);
        set.entry(
            entry(
                deduction(),
                self.money_side(line.pay)?,
                money.paid(line.pay),
            )
            .content(format!(
                "Повернення товару, проданого {}, {title}",
                sold_on(line)
            )),
        );

        if !money.rounded_off.is_zero() {
            set.entry(
                entry(deduction(), self.rounding_gain()?, money.rounded_off)
                    .content(format!("Заокруглення готівки в чеках повернення, {title}")),
            );
        }

        if self.vat_payer {
            self.vat_of_refund(line, deduction(), set)?;
        }
        Ok(())
    }

    /// The VAT of the refund waits for the adjustment of the tax invoice. Under ПКУ п. 192.1 абз. 2
    /// an adjustment past its term can no longer be registered, so the liabilities stay and the VAT
    /// of the return is an expense.
    fn vat_of_refund(&self, line: &ZLine, deduction: Side, set: &mut MovementSet) -> Result<()> {
        let title = &self.title;
        let expired = match line.sale_date {
            Some(sold) => adjustment_expired(self.ctx, sold, self.doc.date)?,
            None => false,
        };
        let what = if expired {
            "ПДВ повернення"
        } else {
            "ПДВ повернення (розрахунок коригування)"
        };
        set.entry(
            acc::entry(self.accounts.vat_pending(), deduction, line.vat)
                .content(format!("{what}, {title}")),
        );

        if expired && !line.vat.is_zero() {
            set.entry(
                acc::entry(
                    self.other_expenses(EXPIRED_RETURN_VAT_ITEM)?,
                    self.accounts.vat_pending(),
                    line.vat,
                )
                .content(format!(
                    "ПДВ повернення без розрахунку коригування: минуло 1095 днів з ПН (п. 192.1 ПКУ), {title}"
                )),
            );
        }
        Ok(())
    }

    /// The goods sold leave the store; a return of the same day is their storno.
    fn goods_out(&self, line: &ZLine, at_cost: &mut GoodsAtCost, set: &mut MovementSet) {
        if line.service {
            return;
        }
        let storno = line.kind == LineKind::SameDayReturn;
        if !self.store.at_sale_prices {
            at_cost.sell(line, storno);
            return;
        }

        let (item, qty) = self.on_282(line);
        let (sale, out) = if storno {
            (-line.sale, -qty)
        } else {
            (line.sale, qty)
        };
        set.entry(with_qty_282(
            acc::entry(
                cost_of_sales(line.own_product, line.item),
                s282(&self.store, line.item),
                sale,
            )
            .content(format!(
                "Списання реалізованих товарів за обліковою вартістю, {}",
                self.title
            )),
            &self.store,
            out,
            false,
        ));
        let sign = if storno { 1 } else { -1 };
        set.movement(stock_movement(
            self.store.warehouse,
            item,
            sign,
            qty,
            line.sale,
        ));
    }

    /// The goods sold on an earlier day come back at the value they left at, then are revalued to
    /// the current price.
    fn goods_back(
        &self,
        line: &ZLine,
        at_cost: &mut GoodsAtCost,
        set: &mut MovementSet,
    ) -> Result<()> {
        if line.service {
            return Ok(());
        }
        if !self.store.at_sale_prices {
            at_cost.take_back(line);
            return Ok(());
        }

        let (item, qty) = self.on_282(line);
        set.entry(with_qty_282(
            acc::entry(
                s282(&self.store, line.item),
                cost_of_sales(line.own_product, line.item),
                line.sale,
            )
            .content(format!("Повернення товару в магазин, {}", self.title)),
            &self.store,
            qty,
            true,
        ));
        set.movement(stock_movement(
            self.store.warehouse,
            item,
            1,
            qty,
            line.sale,
        ));

        if !line.revaluation.is_zero() {
            self.revalue_return(line, set)?;
            set.movement(revaluation(stock_movement(
                self.store.warehouse,
                item,
                1,
                Qty::ZERO,
                line.revaluation,
            )));
        }
        Ok(())
    }

    /// The item and the quantity of a line as 282 keeps them: none in a store by the sum.
    fn on_282(&self, line: &ZLine) -> (Option<Ref<Item>>, Qty) {
        if self.store.item_accounting {
            (line.item, line.qty)
        } else {
            (None, Qty::ZERO)
        }
    }

    /// Revalues goods that a customer returned after their price changed (the price setting applied
    /// to the returned goods). A higher price posts Dt 282 Ct 285; a lower one posts Dt 285 Ct 282
    /// within the returned goods' markup at K(t), and the part below cost as Dt 946 Ct 282 (П(С)БО 9
    /// п. 25, 28).
    fn revalue_return(&self, line: &ZLine, set: &mut MovementSet) -> Result<()> {
        let (store, title, date) = (&self.store, &self.title, sold_on(line));
        let goods = || s282(store, line.item);
        let markup = || s285(store, &self.policy, line.item);
        if line.revaluation.is_positive() {
            set.entry(
                acc::entry(goods(), markup(), line.revaluation).content(format!(
                    "Дооцінка поверненого товару, проданого {date}, до поточної ціни, {title}"
                )),
            );
            return Ok(());
        }

        let scope = scope_of(store, &self.policy, line.item);
        let rate = rate_before(self.ctx, self.doc, &self.policy, &scope)?.rate;
        // saturate: with no markup rate before the return (nothing in stock yet), there is no
        // markup on hand and the whole markdown is a writedown
        let markup_on_hand = rate.map(|k| k.markup_of(line.sale)).unwrap_or_default();
        let (markdown, writedown) =
            split_markdown(line.sale, line.sale + line.revaluation, markup_on_hand);

        if !markdown.is_zero() {
            set.entry(acc::entry(markup(), goods(), markdown).content(format!(
                "Уцінка поверненого товару, проданого {date}, до поточної ціни за рахунок торгової націнки, {title}"
            )));
        }
        if !writedown.is_zero() {
            let item = self
                .ctx
                .require_catalog_by_code(ExpenseItem::CODE, WRITEDOWN_ITEM)?;
            set.entry(
                acc::entry(
                    acc::INVENTORY_IMPAIRMENT.with(Some(Ref::<ExpenseItem>::new(item.id))),
                    goods(),
                    writedown,
                )
                .content(format!(
                    "Уцінка поверненого товару нижче собівартості (НП(С)БО 9 п. 25), {title}"
                )),
            );
        }
        Ok(())
    }

    /// The line in `retail.sales`: a sale with +, every return with −; its revenue is that of the
    /// entries.
    fn sales_movement(&self, line: &ZLine, money: &LineMoney) -> Result<RegMovement> {
        let sold = line.kind == LineKind::Sale;
        let movement = RetailSalesRecord {
            warehouse: Some(self.store.warehouse),
            item: line.item,
            rate: Some(line.rate),
            qty: line.qty,
            gross: money.revenue(),
            vat: line.vat,
            sale: line.sale,
        }
        .movement(if sold { 1 } else { -1 });

        Ok(match line.sale_date {
            Some(sale_date) if !sold => {
                movement.attrs(serde_json::to_value(ReturnAttrs { sale_date })?)
            }
            _ => movement,
        })
    }
}

/// The day of the sale of a return, for the content of its entries.
fn sold_on(line: &ZLine) -> String {
    line.sale_date
        .map(module_sdk_ledger::kernel::format_date_ua)
        // saturate: a return without the sale date names none in the content
        .unwrap_or_default()
}
