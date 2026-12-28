//! Posting of «Звіт виробництва» (see the module docs of the document): the
//! output at the planned cost by articles, by-products, services, the backflush and the
//! returnable waste.

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::{Analytics, CostAddress};
use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::kinds::{Division, ExpenseItem, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, FieldSet, Kind, Ref, RegisterRecord};

use super::model::{ProductLine, ProductLineDraft, ProductionOutputHeader};
use super::{MATERIALS, PRODUCTS, SERVICES, WASTE, main_product, material_keys};
use crate::documents::common::{
    Issue, MaterialLine, issue_requests, item, materials_article, stock_account, stock_receipt,
};
use crate::documents::production_order::ProductionOrder;
use crate::domain::calc::sub_ids;
use crate::model::plan::planned;
use crate::registers::{DeliveredObject, OutputRecord, ReleaseKind};

/// `DocumentType::post`: the entries and the movements of the document.
pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let header = ProductionOutputHeader::read(&doc.header)?;
    let output = Output {
        ctx,
        doc,
        chart: ctx.chart()?,
        order: header.order.map(|order| order.r()),
        materials_article: materials_article(ctx)?,
        header,
        rows: doc.table_draft(PRODUCTS).strict()?,
    };

    let mut set = MovementSet::new();
    output.products(&mut set)?;
    output.services(&mut set)?;
    output.backflush(&mut set)?;
    output.waste(&mut set)?;
    Ok(set)
}

/// The output of a division being posted.
struct Output<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    chart: Chart,
    header: ProductionOutputHeader,
    order: Option<Ref<ProductionOrder>>,
    /// The article that by-products and waste reduce.
    materials_article: Ref<ExpenseItem>,
    /// The main product of a by-product or waste is found among the rows as they are.
    rows: Vec<ProductLineDraft>,
}

/// Goods that the output takes into stock.
struct Received {
    warehouse: Ref<Warehouse>,
    item: Ref<Item>,
    qty: Qty,
    amount: Amount,
}

/// The article and the product of 23 that the entry credits.
struct Credited {
    article: Ref<ExpenseItem>,
    product: Ref<Item>,
}

impl Output<'_, '_> {
    fn products(&self, set: &mut MovementSet) -> Result<()> {
        // One `stock` receipt per warehouse and product of the document: the document's batch is one
        // FIFO layer with one unit cost, so the closing correction of the batch reaches all its
        // units, however many rows the product has.
        let mut receipts: Vec<Received> = Vec::new();
        for row in self.doc.table(PRODUCTS)? {
            let warehouse = self.warehouse("Вкажіть склад продукції")?;
            let card = self.card(row.item, "Продукт не знайдено в довіднику «Номенклатура»")?;
            let account = stock_account(self.ctx, &self.doc.org, &card, self.doc.date)?;
            if row.by_product {
                self.by_product(&row, warehouse, &account, set)?;
                continue;
            }

            let total = self.at_planned_cost(&row, warehouse, &account, set)?;
            match receipts
                .iter_mut()
                .find(|receipt| receipt.warehouse == warehouse && receipt.item == row.item)
            {
                Some(receipt) => {
                    receipt.qty += row.qty;
                    receipt.amount += total;
                }
                None => receipts.push(Received {
                    warehouse,
                    item: row.item,
                    qty: row.qty,
                    amount: total,
                }),
            }
            self.released(
                row.item,
                Some(warehouse),
                kind_of(&card)?,
                row.qty,
                total,
                set,
            );
        }
        for receipt in &receipts {
            self.receive(receipt, set);
        }
        Ok(())
    }

    /// A by-product reduces the cost of its main product by its value.
    fn by_product(
        &self,
        row: &ProductLine,
        warehouse: Ref<Warehouse>,
        account: &Account,
        set: &mut MovementSet,
    ) -> Result<()> {
        // saturate: the check of the row (validate.rs) refuses a by-product without a positive value before posting
        let value = row.by_product_value.unwrap_or(Amount::ZERO);
        let main = main_product(&self.rows, row.main_product)
            .ok_or_else(|| Error::validation("Вкажіть основний продукт супутньої продукції"))?;
        let received = Received {
            warehouse,
            item: row.item,
            qty: row.qty,
            amount: value,
        };
        let credited = Credited {
            article: self.materials_article,
            product: main,
        };
        let content = format!("Оприбуткування супутньої продукції, {}", self.doc.number);
        set.entry(
            self.stock_entry(account, &received, &credited)?
                .dr_qty(row.qty)
                .content(content),
        );
        self.receive(&received, set);
        self.released(
            row.item,
            Some(warehouse),
            ReleaseKind::ByProduct,
            row.qty,
            value,
            set,
        );
        Ok(())
    }

    /// The output of a product at its planned cost by articles. Returns the planned cost.
    fn at_planned_cost(
        &self,
        row: &ProductLine,
        warehouse: Ref<Warehouse>,
        account: &Account,
        set: &mut MovementSet,
    ) -> Result<Amount> {
        let entry = |article, amount| {
            let received = Received {
                warehouse,
                item: row.item,
                qty: row.qty,
                amount,
            };
            let credited = Credited {
                article,
                product: row.item,
            };
            self.stock_entry(account, &received, &credited)
        };
        let plan = planned(self.ctx, &self.doc.org, row.item, self.doc.date)?;
        // saturate: a product without a planned cost has none
        let amounts = plan.map(|plan| plan.amounts(row.qty)).unwrap_or_default();
        if amounts.is_empty() {
            // Without a planned cost the output keeps its quantity at a zero amount: the entry
            // carries the quantity, so GlEntry::is_empty keeps it.
            set.entry(
                entry(self.materials_article, Amount::ZERO)?
                    .dr_qty(row.qty)
                    .content(format!(
                        "Випуск продукції в кількості (оцінка — при закритті місяця за фактичною собівартістю), {}",
                        self.doc.number
                    )),
            );
        }
        for (n, (article, amount)) in amounts.iter().enumerate() {
            let mut entry = entry(*article, *amount)?.content(format!(
                "Випуск продукції за плановою собівартістю, {}",
                self.doc.number
            ));
            if n == 0 {
                entry = entry.dr_qty(row.qty);
            }
            set.entry(entry);
        }
        Ok(amounts.iter().map(|(_, amount)| *amount).sum())
    }

    fn services(&self, set: &mut MovementSet) -> Result<()> {
        for row in self.doc.table(SERVICES)? {
            let work = OutputRecord {
                division: Some(self.header.division),
                item: Some(row.item),
                warehouse: None,
                order: self.order,
                kind: Some(ReleaseKind::Service),
                qty: row.qty,
                planned_amount: Amount::ZERO,
            };
            let movement = work.receipt();
            set.movement(match row.cost_object {
                Some(object) => movement.with(&DeliveredObject(object)),
                None => movement,
            });
        }
        Ok(())
    }

    /// The materials written off by the norms of the output.
    fn backflush(&self, set: &mut MovementSet) -> Result<()> {
        let rows = self.doc.table(MATERIALS)?;
        if rows.is_empty() {
            return Ok(());
        }
        let warehouse = self.header.materials_warehouse.ok_or_else(|| {
            Error::field(
                ProductionOutputHeader::F.materials_warehouse.name(),
                "Не заповнено поле «Склад матеріалів»",
            )
        })?;
        let lines: Vec<MaterialLine> = rows
            .into_iter()
            .map(|row| MaterialLine {
                item: Some(row.item),
                qty: row.qty,
                product: row.product,
                expense_item: row.expense_item,
            })
            .collect();
        let content = format!("Списання матеріалів за нормами, {}", self.doc.number);
        // The backflush debits 23 of the producing division: its cost address is the object alone.
        let issue = Issue {
            warehouse,
            expense: CostAddress::new(acc::PRODUCTION.account(), self.object_values()?),
            division: Some(self.header.division),
            header_product: main_product(&self.rows, None),
            order: self.order,
            content: &content,
        };
        issue_requests(self.ctx, self.doc, &lines, material_keys(), &issue, set)
    }

    /// The cost object whose work the document is, as a value of its type of analytics.
    fn object_values(&self) -> Result<Analytics> {
        let Some(object) = self.header.job_object else {
            return Ok(Analytics::new());
        };
        let card = self.ctx.catalog_item(&object.id())?;
        let Some(code) = card.subtype.as_deref() else {
            return Err(Error::internal(format!(
                "об'єкт аналітики «{}» не має виду",
                card.name
            )));
        };
        Analytics::of([(code, object.id())])
    }

    /// The returnable waste reduces the cost of the product it came from.
    fn waste(&self, set: &mut MovementSet) -> Result<()> {
        for row in self.doc.table(WASTE)? {
            let warehouse = self.warehouse("Вкажіть склад відходів")?;
            let product = main_product(&self.rows, row.product)
                .ok_or_else(|| Error::validation("Вкажіть продукт, від якого отримано відходи"))?;
            let card = self.card(row.item, "Відходи не знайдено в довіднику «Номенклатура»")?;
            let account = stock_account(self.ctx, &self.doc.org, &card, self.doc.date)?;
            let received = Received {
                warehouse,
                item: row.item,
                qty: row.qty,
                amount: row.price * row.qty,
            };
            let credited = Credited {
                article: self.materials_article,
                product,
            };
            set.entry(
                self.stock_entry(&account, &received, &credited)?
                    .dr_qty(row.qty)
                    .content(format!(
                        "Оприбуткування зворотних відходів, {}",
                        self.doc.number
                    )),
            );
            self.receive(&received, set);
        }
        Ok(())
    }

    /// The warehouse of the output; `missing` names it in the error.
    fn warehouse(&self, missing: &str) -> Result<Ref<Warehouse>> {
        self.header
            .warehouse
            .ok_or_else(|| Error::field(ProductionOutputHeader::F.warehouse.name(), missing))
    }

    fn card(&self, id: Ref<Item>, missing: &str) -> Result<CatalogItem> {
        item(self.ctx, Some(id))?.ok_or_else(|| Error::validation(missing))
    }

    /// Дт `account` Кт 23, without the quantity and the content.
    fn stock_entry(
        &self,
        account: &Account,
        received: &Received,
        credited: &Credited,
    ) -> Result<GlEntry> {
        let production = [
            (ExpenseItem::CODE, credited.article.to_string()),
            (Division::CODE, self.header.division.to_string()),
            (Item::CODE, credited.product.to_string()),
        ];
        Ok(
            GlEntry::between(account.clone(), acc::PRODUCTION.account(), received.amount)
                .dr_subs([received.item.to_string(), received.warehouse.to_string()])
                .cr_by_kind(&self.chart, sub_ids(&production)?),
        )
    }

    fn receive(&self, received: &Received, set: &mut MovementSet) {
        set.movement(stock_receipt(
            received.warehouse,
            received.item,
            self.doc.id,
            received.qty,
            received.amount,
        ));
    }

    /// The movement of `production.output`.
    fn released(
        &self,
        item: Ref<Item>,
        warehouse: Option<Ref<Warehouse>>,
        kind: ReleaseKind,
        qty: Qty,
        planned: Amount,
        set: &mut MovementSet,
    ) {
        let record = OutputRecord {
            division: Some(self.header.division),
            item: Some(item),
            warehouse,
            order: self.order,
            kind: Some(kind),
            qty,
            planned_amount: planned,
        };
        set.movement(record.receipt());
    }
}

/// How an output to stock is counted.
fn kind_of(card: &CatalogItem) -> Result<ReleaseKind> {
    Ok(match ItemKind::of(card)? {
        ItemKind::Semi => ReleaseKind::Semi,
        // The checks admit products and semi-finished products to stock; every other kind counts as
        // a product.
        ItemKind::Product
        | ItemKind::Goods
        | ItemKind::Material
        | ItemKind::LowValue
        | ItemKind::Service => ReleaseKind::Product,
    })
}
