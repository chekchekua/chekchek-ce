//! The retail excise of a Z-report (ПКУ пп. 213.1.9, 214.1.4, 215.3.10): which goods bear it and
//! whether the report is kept by the rule at all.
//!
//! A report saved before the program knew the excise keeps its VAT computed on the whole price: the
//! hidden field `retailExcise` marks the reports kept by the rule. `fill` writes it, so a report
//! saved again takes the excise, and a repost of a stored report changes nothing.

use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use super::lines::{LineKind, ZLine};
use super::meta::{ZLineBase, ZReportHeader, ZReportTables};
use crate::documents::common::item_info;
use crate::model::catalogs::Store;
use crate::model::excise::RetailExcise;
use crate::registers::{RetailExciseRecord, RetailSalesRecord};

/// Writes the mark of a report with goods of the retail excise or with its fiscal sum.
pub(super) fn write_mark(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
) -> Result<()> {
    let bears = match RetailExcise::on(ctx, doc.date)? {
        Some(excise) => has_goods(ctx, doc, &excise)? || !fiscal(doc)?.is_blank(),
        None => false,
    };
    doc.header.write(ZReportHeader::F.retail_excise, bears);
    Ok(())
}

/// The excise a stored report is kept by; `None` for a report without it.
pub(super) fn applied(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<RetailExcise>> {
    if doc.header.read(ZReportHeader::F.retail_excise)? != Some(true) {
        return Ok(None);
    }
    RetailExcise::on(ctx, doc.date)
}

/// Whether a posted report sells goods of the retail excise and is kept without it: it was saved
/// before the rule.
pub fn lacks_excise(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    if applied(ctx, doc)?.is_some() {
        return Ok(false);
    }
    match RetailExcise::on(ctx, doc.date)? {
        Some(excise) => has_goods(ctx, doc, &excise),
        None => Ok(false),
    }
}

/// Whether a row of the sales or of the returns has goods of the retail excise.
fn has_goods(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    excise: &RetailExcise,
) -> Result<bool> {
    let t = ZReportTables::F;
    let (sales, returns) = (doc.rows(t.sales.name()), doc.rows(t.returns.name()));
    for row in sales.iter().chain(returns) {
        if let Some(item) = row.read(ZLineBase::F.item)?
            && bears(ctx, item, excise)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn bears(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    item: Ref<Item>,
    excise: &RetailExcise,
) -> Result<bool> {
    let is_item = ctx
        .catalog_item_opt(&item.id())?
        .is_some_and(|card| card.catalog_type == Item::CODE);
    Ok(is_item && excise.group_of(&item_info(ctx, item)?.uktzed).is_some())
}

/// Whether the goods of a return were sold without the excise: the books have their sale in the
/// shop on that day, and no excise of it (the sale was booked before the rule). The return then takes
/// back what the sale booked, with the VAT of the whole price.
pub(super) fn sold_without(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: Option<&Store>,
    line: &ZLine,
) -> Result<bool> {
    let (LineKind::EarlierReturn, Some(sold_on), Some(item), Some(store)) =
        (line.kind, line.sale_date, line.item, store)
    else {
        return Ok(false);
    };
    let (sale, excise) = (RetailSalesRecord::F, RetailExciseRecord::F);
    let of_day = |register: &str, filter: DimFilter| -> Result<bool> {
        let movements = ctx.movements_of_period(register, &doc.org, sold_on, sold_on, &filter)?;
        Ok(movements.iter().any(|m| m.sign > 0))
    };
    let sold = DimFilter::new()
        .dim(sale.warehouse, &store.warehouse)
        .dim(sale.item, &item);
    let taxed = DimFilter::new()
        .dim(excise.warehouse, &store.warehouse)
        .dim(excise.item, &item);
    Ok(of_day(RetailSalesRecord::CODE, sold)? && !of_day(RetailExciseRecord::CODE, taxed)?)
}

/// The excise of the fiscal report: of the sales and of the returns, when the Z-report names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct FiscalExcise {
    pub sales: Option<Amount>,
    pub returns: Option<Amount>,
}

impl FiscalExcise {
    pub fn is_blank(self) -> bool {
        self.sales.is_none() && self.returns.is_none()
    }
}

pub(super) fn fiscal(doc: &Document) -> Result<FiscalExcise> {
    let h = ZReportHeader::F;
    let of = |field| -> Result<Option<Amount>> {
        Ok(doc
            .header
            .read(field)?
            .filter(|sum: &Amount| !sum.is_zero()))
    };
    Ok(FiscalExcise {
        sales: of(h.sales_excise)?,
        returns: of(h.returns_excise)?,
    })
}
