//! The goods of a store kept at cost. The costing calculator writes off the goods sold. A return of
//! goods sold on an earlier day reverses the cost of that day's sale (the cost the goods left with,
//! as for a customer return in mod-trade); without a sale of the item that day in this store, it
//! takes the store's average cost before the document.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{PriceTerms, item_price};
use module_sdk_ledger::kernel::{Currency, Exact, Rounding};
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::stock::{COSTING, StockAccounts, StockMove};
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::compensated::{DocParts, UntaxedSupply};

use super::Posting;
use crate::documents::common::{cost_into, cost_of_sales_of};
use crate::documents::retail_sales_report::RETAIL_SALES_REPORT;
use crate::documents::retail_sales_report::lines::ZLine;

/// The goods sold and returned that the lines of a report collect for the costing.
#[derive(Default)]
pub(super) struct GoodsAtCost {
    /// The quantity sold less the returns of the same day.
    sold: BTreeMap<SoldKey, Qty>,
    returned: Vec<ReturnedGoods>,
}

/// The goods that one costing request writes off.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct SoldKey {
    day: Date,
    item: Ref<Item>,
    rate: VatRate,
}

struct ReturnedGoods {
    item: Ref<Item>,
    qty: Qty,
    /// The day of the sale, whose cost comes back.
    sold_on: Date,
    /// The day of the return's checks.
    day: Date,
}

impl GoodsAtCost {
    /// Collects the goods of a sale, or takes them off for a storno of the same day.
    pub fn sell(&mut self, line: &ZLine, storno: bool) {
        let Some(item) = line.item else { return };
        let key = SoldKey {
            day: line.day,
            item,
            rate: line.rate,
        };
        *self.sold.entry(key).or_default() += if storno { -line.qty } else { line.qty };
    }

    /// Collects the goods returned after an earlier sale.
    pub fn take_back(&mut self, line: &ZLine) {
        let Some(item) = line.item else { return };
        self.returned.push(ReturnedGoods {
            item,
            qty: line.qty,
            // saturate: a return without the sale date is costed as of its own day
            sold_on: line.sale_date.unwrap_or(line.day),
            day: line.day,
        });
    }
}

impl Posting<'_, '_> {
    /// The costing requests of the goods sold, then the goods returned.
    pub(super) fn goods_at_cost(&self, goods: GoodsAtCost, set: &mut MovementSet) -> Result<()> {
        let GoodsAtCost { sold, mut returned } = goods;
        let stock = StockAccounts::for_posting(self.ctx)?;
        self.write_off(&sold, &stock, set)?;

        // More returned than sold in the day: the rest comes back at the cost of the day.
        for (key, qty) in sold.iter().filter(|(_, qty)| qty.is_negative()) {
            returned.push(ReturnedGoods {
                item: key.item,
                qty: -*qty,
                sold_on: key.day,
                day: key.day,
            });
        }
        for goods in returned {
            self.receive_returned(&goods, &stock, set)?;
        }
        Ok(())
    }

    /// Requests the costing of the goods sold.
    ///
    /// Under п. 198.5 «а», «б» ПКУ, goods sold at the rate «Звільнено» («б») or «Не є об'єктом
    /// оподаткування» («а») start their untaxed use on the sale date: compensating liabilities on
    /// the cost written off (п. 189.1 ПКУ), Dt 949 Ct 641 via the core's conditional supply, by the
    /// same rule as for «Реалізація товарів» ([`UntaxedSupply`]). Goods bought without VAT, or
    /// already compensated at purchase, charge nothing ([`DocParts`], FIFO: the batches written
    /// off).
    fn write_off(
        &self,
        sold: &BTreeMap<SoldKey, Qty>,
        stock: &StockAccounts,
        set: &mut MovementSet,
    ) -> Result<()> {
        let ctx = self.ctx;
        let warehouse = self.store.warehouse;
        let untaxed = self
            .vat_payer
            .then(|| UntaxedSupply::new(ctx))
            .transpose()?;
        let mut parts = DocParts::new(self.doc, sold.keys().map(|key| key.item.id()));
        for (&SoldKey { day, item, rate }, &qty) in sold {
            if !qty.is_positive() {
                continue;
            }
            let mut request = cost_into(
                &stock.of(ctx, &item.id())?.into_account(),
                cost_of_sales_of(ctx, Some(item))?,
                warehouse,
                item,
                qty,
            )
            .content(format!("Собівартість реалізованих товарів, {}", self.title));
            request.moment = self.moment_of(day);

            // The use starts on the day of the checks (a shift across midnight): the exclusions of
            // п. 198.5 ПКУ in force on that day.
            let contract = self.accounts.contract.map(Ref::new);
            if let Some(untaxed) = &untaxed
                && let Some(mark) = untaxed.mark(ctx, day, Some(rate), contract, item, item)?
            {
                request = request.with(&parts.mark_at(ctx, Some(warehouse), item, qty, mark)?);
            }
            set.cost(request);
        }
        Ok(())
    }

    /// The returned goods come back to the stock at the cost they left with.
    fn receive_returned(
        &self,
        goods: &ReturnedGoods,
        stock: &StockAccounts,
        set: &mut MovementSet,
    ) -> Result<()> {
        let (ctx, warehouse) = (self.ctx, self.store.warehouse);
        let &ReturnedGoods { item, qty, .. } = goods;
        let cost = match self.sold_cost(goods)? {
            Some(cost) => cost,
            None => self.average_price(item)? * qty,
        };

        let mut entry = acc::entry(
            acc::GOODS_IN_WAREHOUSE.with((item, warehouse)),
            cost_of_sales_of(ctx, Some(item))?,
            cost,
        )
        .dr_qty(qty)
        .content(format!(
            "Повернення товару на склад магазину, {}",
            self.title
        ));
        // The stock account of the item, as the sale credited it (26 — an own product); the stock
        // accounts share the subconto of 281.
        entry.dr = stock.of(ctx, &item.id())?.into_account();
        let mut movement = StockMove::receipt(warehouse, item)
            .batch(self.doc.id)
            .qty(qty)
            .amount(cost)
            .movement();
        if let Some(moment) = self.moment_of(goods.day) {
            entry = entry.at(moment);
            movement = movement.at(moment);
        }
        set.entry(entry);
        set.movement(movement);
        Ok(())
    }

    /// The average cost of a unit of `item` in the store before the document, or the default price
    /// of its card when there is no stock to average.
    fn average_price(&self, item: Ref<Item>) -> Result<Price> {
        let f = StockRecord::F;
        let balance = self.ctx.balance_total(
            StockRecord::CODE,
            &DimFilter::new()
                .dim(f.warehouse, &self.store.warehouse)
                .dim(f.item, &item),
        )?;
        let qty = balance.qty(f.qty.name())?;
        let amount = balance.amount(f.amount.name())?;
        if let Some(price) = amount.unit_price(qty)
            && qty.is_positive()
        {
            return Ok(price);
        }
        let card = self.ctx.catalog_item(&item.id())?;
        let terms = PriceTerms {
            date: self.doc.date,
            currency: Currency::UAH,
            vat: None,
        };
        // saturate: with no stock to average and no default price on the card, the return is
        // received at zero, as the sale wrote off nothing
        Ok(item_price(self.ctx, &card, terms)?.unwrap_or_default())
    }

    /// The cost of the returned goods by the Z-reports of the day of their sale: the costing
    /// write-offs of that day pro rata (П(С)БО 9 п. 16: returned goods come back at the cost they
    /// left with). `None` if the item was not sold that day.
    fn sold_cost(&self, goods: &ReturnedGoods) -> Result<Option<Amount>> {
        let f = StockRecord::F;
        let movements = self.ctx.movements(
            &MovementQuery::new(StockRecord::CODE, self.doc.org)
                .filter(
                    DimFilter::new()
                        .dim(f.warehouse, &self.store.warehouse)
                        .dim(f.item, &goods.item),
                )
                .after(MomentBound::start_of_day(goods.sold_on))
                .through(MomentBound::end_of_day(goods.sold_on))
                .exclude_recorder(self.doc.id),
        )?;

        let (mut sold_qty, mut sold_cost) = (Exact::ZERO, Exact::ZERO);
        for movement in movements
            .iter()
            .filter(|m| m.sign < 0 && m.source == COSTING)
        {
            let z_report = self
                .ctx
                .document_opt(&movement.recorder_id)?
                .is_some_and(|d| d.doc_type == RETAIL_SALES_REPORT);
            if z_report {
                sold_qty += Exact::from(movement.row.qty(f.qty.name())?);
                sold_cost += movement.row.amount(f.amount.name())?.exact();
            }
        }
        if sold_qty <= Exact::ZERO {
            return Ok(None);
        }

        // Takes the product first, then the quotient, to the kopeck, because the order decides the
        // last kopeck.
        Ok((Exact::from(goods.qty) * sold_cost)
            .checked_div(sold_qty)
            .map(|cost| cost.round(Rounding::Kopeck)))
    }
}
