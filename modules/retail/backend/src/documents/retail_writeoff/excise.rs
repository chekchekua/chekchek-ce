//! The retail excise of a write-off (ПКУ пп. 14.1.212): beer and alcohol that a shop spoiled,
//! destroyed or cannot account for («нестача яких виявлена за результатами інвентаризації») count
//! as sold to consumers, so their value bears the excise.
//!
//! П. 216.3 leaves out the natural loss within the norms and the goods lost by an accident or force
//! majeure with a documented fact: the first by the kind of the row, the second by its flag
//! ([`WriteoffLine::no_excise`]).
//!
//! A write-off saved before the program knew the excise is kept without it, as a Z-report: the
//! hidden field `retailExcise` marks the documents kept by the rule.

use module_sdk_ledger::kernel::GrossAmount;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};

use super::{LossKind, OffLine, WriteoffHeader, WriteoffLine, WriteoffTables};
use crate::documents::common::item_info;
use crate::model::excise::RetailExcise;

/// The excise of a row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct LossExcise {
    /// The number of the row.
    pub row: usize,
    pub item: Ref<Item>,
    /// The value with VAT and without the excise (пп. 214.1.4 ПКУ).
    pub base: Amount,
    pub excise: Amount,
}

/// Marks a write-off with goods of the retail excise.
pub(super) fn write_mark(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    lines: &[OffLine],
) -> Result<()> {
    let bears = match RetailExcise::on(ctx, doc.date)? {
        Some(excise) => !rows(ctx, doc, &excise, lines)?.is_empty(),
        None => false,
    };
    doc.header.write(WriteoffHeader::F.retail_excise, bears);
    Ok(())
}

/// The excise of the rows of a write-off kept by the rule.
pub(super) fn of_lines(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    lines: &[OffLine],
) -> Result<Vec<LossExcise>> {
    if doc.header.read(WriteoffHeader::F.retail_excise)? != Some(true) {
        return Ok(Vec::new());
    }
    match RetailExcise::on(ctx, doc.date)? {
        Some(excise) => rows(ctx, doc, &excise, lines),
        None => Ok(Vec::new()),
    }
}

/// The rows that count as sold, with 5 % of the base in their total (as a day of sales, rounded on
/// the total) shared among them.
fn rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    excise: &RetailExcise,
    lines: &[OffLine],
) -> Result<Vec<LossExcise>> {
    let goods = doc.rows(WriteoffTables::F.goods.name());
    let mut lost = Vec::new();
    for line in lines
        .iter()
        .filter(|line| line.kind != LossKind::NaturalLoss)
    {
        let Some(item) = line.item else { continue };
        let excluded = match goods.get(line.row) {
            Some(row) => row.read_or_default(WriteoffLine::F.no_excise)?,
            None => false,
        };
        if !excluded && excise.group_of(&item_info(ctx, item)?.uktzed).is_some() {
            lost.push((line, item));
        }
    }

    let total: Amount = lost.iter().map(|(line, _)| line.sale).sum();
    let weights: Vec<_> = lost.iter().map(|(line, _)| line.sale.decimal()).collect();
    let sum = excise.in_gross(GrossAmount::from_amount(total));
    if sum.is_zero() {
        return Ok(Vec::new());
    }
    let shares = Amount::allocate(sum, &weights).map_err(|e| Error::internal(e.to_string()))?;
    Ok(lost
        .into_iter()
        .zip(shares)
        .map(|((line, item), excise)| LossExcise {
            row: line.row,
            item,
            base: line.sale - excise,
            excise,
        })
        .collect())
}

/// Whether a posted write-off has goods that count as sold and is kept without the excise: it was
/// saved before the rule.
pub fn lacks_excise(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    if doc.header.read(WriteoffHeader::F.retail_excise)? == Some(true) {
        return Ok(false);
    }
    let Some(excise) = RetailExcise::on(ctx, doc.date)? else {
        return Ok(false);
    };
    for line in doc.table_draft(WriteoffTables::F.goods).strict()? {
        let (Some(item), false) = (line.item, line.no_excise == Some(true)) else {
            continue;
        };
        if LossKind::of(line.kind) != LossKind::NaturalLoss
            && excise.group_of(&item_info(ctx, item)?.uktzed).is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}
