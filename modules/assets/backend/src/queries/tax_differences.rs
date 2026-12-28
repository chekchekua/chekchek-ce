//! Tax differences on depreciation for the profit tax (ПКУ пп. 138.1, 138.2): the accounting
//! depreciation and the accounting residual value of the assets disposed of increase the financial
//! result; the tax depreciation and the tax residual value decrease it. An asset held for sale
//! gives its residual values in the month of its disposal from 286, and its book residual value is
//! the one on the day of the reclassification. The differences come per asset and in total
//! (`assets.taxDifferences.get`, the step «Податок на прибуток»). A non-production asset (the mark
//! of the card, ПКУ пп. 138.3.2) has no tax depreciation and no tax residual value: its sale
//! decreases the result by its cost with the improvements, within the proceeds. Library funds and low-value
//! assets (tax groups 10, 11) are left out: ПКУ пп. 14.1.138 does not count them as fixed assets.

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use super::accruals::{depreciation_entries, tax_accruals};
use super::{load_card, require_org};
use crate::documents::DISPOSAL;
use crate::documents::asset_disposal::DisposalTables;
use crate::documents::common::VatLine as _;
use crate::model::accounts::DEPRECIATION_ROOT;
use crate::model::accounts::HELD_ACCOUNT;
use crate::model::groups::asset_class;
use crate::registers::{TaxOp, TaxRecord};
use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kernel::{BookCost, Exact, TaxCost};
use module_sdk_ledger::stock::batch_split::allocate;
use module_sdk_ledger::typed::Ref;

/// Tax differences on depreciation for profit tax (ПКУ пп. 138.1, 138.2), per asset and total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "AssetsTaxDifferenceRow")]
pub struct TaxDifferenceRow {
    pub asset: Id,
    pub accounting_depreciation: Amount,
    pub tax_depreciation: Amount,
    /// Accounting residual value of assets sold or liquidated.
    pub disposed_book_value: Amount,
    /// Tax residual value of assets sold or liquidated (zero for a non-production asset).
    pub disposed_tax_book_value: Amount,
    /// The part of `disposed_book_value` written off as of a non-production asset (п. 138.1 абз. 5).
    pub non_production_book_value: Amount,
    /// The cost with the improvements of a non-production asset sold, within the proceeds (the last
    /// paragraph of п. 138.2).
    pub non_production_sold_cost: Amount,
    /// The accelerated depreciation (п. 43-1 підрозд. 4 розд. XX ПКУ) returned to the result by a
    /// breach of its conditions (line 4.1.17.1 of the appendix РІ).
    pub returned_accelerated: Amount,
    /// The depreciation of the same months by п. 138.3 (line 4.2.16.1).
    pub returned_regular: Amount,
    /// The part of `tax_depreciation` accrued by п. 43-1 підрозд. 4 розд. XX ПКУ.
    pub accelerated_depreciation: Amount,
    /// Name of the asset.
    #[serde(rename = "asset$")]
    pub name: String,
}

impl TaxDifferenceRow {
    /// The row of an asset before its amounts.
    fn of(asset: Id) -> TaxDifferenceRow {
        TaxDifferenceRow {
            asset,
            accounting_depreciation: Amount::ZERO,
            tax_depreciation: Amount::ZERO,
            disposed_book_value: Amount::ZERO,
            disposed_tax_book_value: Amount::ZERO,
            non_production_book_value: Amount::ZERO,
            non_production_sold_cost: Amount::ZERO,
            returned_accelerated: Amount::ZERO,
            returned_regular: Amount::ZERO,
            accelerated_depreciation: Amount::ZERO,
            name: String::new(),
        }
    }
}

/// Totals of tax differences: the financial result increases by `increase` and decreases by
/// `decrease`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "AssetsTaxDifferences")]
pub struct TaxDifferences {
    pub accounting_depreciation: Amount,
    pub tax_depreciation: Amount,
    pub disposed_book_value: Amount,
    pub disposed_tax_book_value: Amount,
    pub non_production_book_value: Amount,
    pub non_production_sold_cost: Amount,
    /// The accelerated depreciation (п. 43-1 підрозд. 4 розд. XX ПКУ) returned to the result by a
    /// breach of its conditions (line 4.1.17.1 of the appendix РІ).
    pub returned_accelerated: Amount,
    /// The depreciation of the same months by п. 138.3 (line 4.2.16.1).
    pub returned_regular: Amount,
    /// + accounting depreciation + accounting residual value of disposed assets (п. 138.1) +
    ///   the accelerated depreciation returned (п. 43-1 підрозд. 4 розд. XX).
    pub increase: Amount,
    /// − tax depreciation − tax residual value of disposed assets − cost of the non-production
    /// assets sold, within the proceeds (п. 138.2) − the depreciation by п. 138.3 in place of the
    /// accelerated one returned.
    pub decrease: Amount,
    /// `increase − decrease`.
    pub net: Amount,
    pub rows: Vec<TaxDifferenceRow>,
}

/// Tax differences of an organization for dates `from..=to`, with the names of the assets.
pub fn tax_differences(
    ctx: &dyn PostingReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<TaxDifferences> {
    let mut found = Found {
        ctx,
        org,
        from,
        to,
        rows: BTreeMap::new(),
    };
    found.depreciation()?;
    found.returned()?;
    let disposals = found.tax_disposals()?;
    found.book_disposals(&disposals)?;
    Ok(totals(found.into_rows()?))
}

/// The rows of the differences being collected, by asset.
struct Found<'a> {
    ctx: &'a dyn PostingReads,
    org: &'a Id,
    from: Date,
    to: Date,
    rows: BTreeMap<Id, TaxDifferenceRow>,
}

/// The disposals of the range as the tax register shows them.
#[derive(Default)]
struct Disposals {
    docs: Vec<Id>,
    /// The non-production assets that left the books.
    non_production: Vec<Id>,
}

impl Disposals {
    fn note(&mut self, doc: Id) {
        if !self.docs.contains(&doc) {
            self.docs.push(doc);
        }
    }
}

impl Found<'_> {
    fn row(&mut self, asset: Id) -> &mut TaxDifferenceRow {
        self.rows
            .entry(asset)
            .or_insert_with(|| TaxDifferenceRow::of(asset))
    }

    /// The movements of the tax register by the operation in the range.
    fn movements(&self, op: TaxOp) -> Result<Vec<StoredMovement>> {
        self.ctx.movements(
            &MovementQuery::new(TaxRecord::CODE, *self.org)
                .filter(TaxRecord::filter(None, Some(op)))
                .after(MomentBound::start_of_day(self.from))
                .through(MomentBound::end_of_day(self.to)),
        )
    }

    /// The accounting and the tax depreciation of the range.
    fn depreciation(&mut self) -> Result<()> {
        let (ctx, org, from, to) = (self.ctx, self.org, self.from, self.to);
        for e in depreciation_entries(ctx, org, from, to)? {
            if let Some(asset) = credited_asset(&e)? {
                self.row(asset).accounting_depreciation += e.entry.amount;
            }
        }
        for m in tax_accruals(ctx, org, from, to)? {
            let r = TaxRecord::of(&m)?;
            let v = if m.sign < 0 { -r.amount } else { r.amount };
            let accelerated =
                load_card(ctx, &r.asset.id())?.accelerated_in(Period::of(m.moment.date));
            let row = self.row(r.asset.id());
            row.tax_depreciation += v;
            if accelerated {
                row.accelerated_depreciation += v;
            }
        }
        Ok(())
    }

    /// The accelerated depreciation returned by the breaches of its conditions.
    fn returned(&mut self) -> Result<()> {
        for m in self.movements(TaxOp::AccelerationBreach)? {
            let r = TaxRecord::of(&m)?;
            let row = self.row(r.asset.id());
            if m.sign < 0 {
                row.returned_accelerated += r.amount;
            } else {
                row.returned_regular += r.amount;
            }
        }
        Ok(())
    }

    /// The tax residual value leaves the register at a disposal (row 1.2.2), for an asset in use
    /// and for one held for sale alike: the reclassification to 286 does not move it (п. 138.2
    /// абз. 3 ПКУ). A non-production asset has none: its cost within the proceeds of the sale
    /// decreases the result instead (п. 138.1 абз. 5, the last paragraph of п. 138.2).
    fn tax_disposals(&mut self) -> Result<Disposals> {
        let mut out = Disposals::default();
        for m in self.movements(TaxOp::Disposal)? {
            let r = TaxRecord::of(&m)?;
            let asset = r.asset.id();
            out.note(m.recorder_id);
            if load_card(self.ctx, &asset)?.non_production_on(m.moment.date) {
                let proceeds = sale_proceeds(self.ctx, &m.recorder_id, r.asset)?;
                self.row(asset).non_production_sold_cost += proceeds.min_of(r.cost);
                out.non_production.push(asset);
                continue;
            }
            let residual = TaxCost::new(r.cost - r.amount).amount();
            self.row(asset).disposed_tax_book_value +=
                if m.sign < 0 { residual } else { -residual };
        }
        Ok(out)
    }

    /// The accounting residual value of the assets disposed of (row 1.1.2).
    ///
    /// For an asset disposed of from 286 it is the amount that the register took at the
    /// reclassification and gives back at the disposal (the operation `HELD_FOR_SALE` of the
    /// disposal document): the residual value of the fixed asset on the day it moved to 286, not
    /// the balance of 286 after the valuation (Dt 946 / Ct 719 give no differences). The
    /// reclassification itself (a receipt of the amount) gives none. For an asset disposed of from
    /// use it is what the document writes off to expenses: the credit of the asset account, or of
    /// 286 if the document moves the asset there itself (a sale), without the accumulated
    /// depreciation and the transfer to 286.
    fn book_disposals(&mut self, disposals: &Disposals) -> Result<()> {
        let mut book_out: BTreeMap<Id, BookCost> = BTreeMap::new();
        let mut from_286: Vec<(Id, Id)> = Vec::new();
        for m in self.movements(TaxOp::HeldForSale)? {
            if !disposals.docs.contains(&m.recorder_id) {
                continue;
            }
            let r = TaxRecord::of(&m)?;
            *book_out.entry(r.asset.id()).or_default() += if m.sign < 0 { r.book } else { -r.book };
            from_286.push((m.recorder_id, r.asset.id()));
        }
        for doc in &disposals.docs {
            for e in self.ctx.recorder_entries(doc)? {
                let Some(asset) = credited_asset(&e)? else {
                    continue;
                };
                if from_286.contains(&(*doc, asset)) {
                    continue;
                }
                if is_residual_write_off(&e.entry.dr, &e.entry.cr) {
                    *book_out.entry(asset).or_default() += BookCost::new(e.entry.amount);
                }
            }
        }
        for (asset, book) in book_out {
            let row = self.row(asset);
            row.disposed_book_value += book.amount();
            if disposals.non_production.contains(&asset) {
                row.non_production_book_value += book.amount();
            }
        }
        Ok(())
    }

    /// The rows with the names of the assets. Library funds and low-value assets (groups 10, 11)
    /// are not fixed assets of ПКУ пп. 14.1.138: there are no differences of п. 138.1, 138.2 for
    /// them, and the expense stays as in accounting.
    fn into_rows(self) -> Result<Vec<TaxDifferenceRow>> {
        let names = self.ctx.names();
        let mut out = Vec::new();
        for (asset, mut row) in self.rows {
            if load_card(self.ctx, &asset)?
                .tax_group
                .outside_tax_differences()
            {
                continue;
            }
            row.name = names.get(&asset.to_string());
            out.push(row);
        }
        Ok(out)
    }
}

/// The asset of the credit of an entry.
fn credited_asset(e: &StoredGlEntry) -> Result<Option<Id>> {
    module_sdk_ledger::stored_id(
        e.entry.cr_sub[0].as_deref(),
        "аналітика «Основний засіб» проводки",
    )
}

/// The rows with their totals.
fn totals(rows: Vec<TaxDifferenceRow>) -> TaxDifferences {
    let sum = |f: fn(&TaxDifferenceRow) -> Amount| rows.iter().map(f).sum::<Amount>();
    let accounting_depreciation = sum(|r| r.accounting_depreciation);
    let tax_depreciation = sum(|r| r.tax_depreciation);
    let disposed_book_value = sum(|r| r.disposed_book_value);
    let disposed_tax_book_value = sum(|r| r.disposed_tax_book_value);
    let non_production_sold_cost = sum(|r| r.non_production_sold_cost);
    let returned_accelerated = sum(|r| r.returned_accelerated);
    let returned_regular = sum(|r| r.returned_regular);
    let increase = accounting_depreciation + disposed_book_value + returned_accelerated;
    let decrease =
        tax_depreciation + disposed_tax_book_value + non_production_sold_cost + returned_regular;
    TaxDifferences {
        accounting_depreciation,
        tax_depreciation,
        disposed_book_value,
        disposed_tax_book_value,
        non_production_book_value: sum(|r| r.non_production_book_value),
        non_production_sold_cost,
        returned_accelerated,
        returned_regular,
        increase,
        decrease,
        net: increase - decrease,
        rows,
    }
}

/// [`tax_differences`] of the method `assets.taxDifferences.get`: the organization must exist and
/// the range must not be reversed.
pub fn tax_differences_checked(
    read: &dyn PostingReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<TaxDifferences> {
    require_org(read, org)?;
    if from > to {
        return Err(Error::field("from", "Початок періоду пізніший за кінець"));
    }
    tax_differences(read, org, from, to)
}

/// The proceeds of the sale of `asset` by the document `doc`, in hryvnias without VAT: the income of
/// the document (712 less its VAT) split over the rows by their prices; zero for a liquidation and
/// for a document that is not a sale.
fn sale_proceeds(ctx: &dyn PostingReads, doc: &Id, asset: Ref<FixedAsset>) -> Result<Amount> {
    let Some(document) = ctx.document_opt(doc)?.filter(|d| d.doc_type == DISPOSAL) else {
        return Ok(Amount::ZERO);
    };
    let income = acc::OTHER_CURRENT_ASSET_SALES_INCOME.code();
    let mut total = Amount::ZERO;
    for e in ctx.recorder_entries(doc)? {
        if e.entry.cr == income {
            total += e.entry.amount;
        }
        if e.entry.dr == income {
            total -= e.entry.amount;
        }
    }
    if total.is_zero() {
        return Ok(total);
    }

    let lines = document.table(DisposalTables::F.assets)?;
    let prices: Vec<Exact> = lines.iter().map(|l| Exact::from(l.net())).collect();
    Ok(allocate(&prices, total)
        .into_iter()
        .zip(&lines)
        .filter(|(_, line)| line.asset == asset)
        .map(|(part, _)| part)
        .sum())
}

/// Whether an entry of a disposal document writes off the residual value of an asset.
fn is_residual_write_off(dr: &str, cr: &str) -> bool {
    let from_asset = asset_class(cr).is_some() || HELD_ACCOUNT.is(cr);
    from_asset && !dr.starts_with(DEPRECIATION_ROOT.code()) && !HELD_ACCOUNT.is(dr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn residual_write_offs_of_disposal_documents() {
        // Sale of an asset in use through 286: only Dt 943 Ct 286 is the residual value.
        assert!(!is_residual_write_off("131", "104"));
        assert!(!is_residual_write_off("286", "104"));
        assert!(is_residual_write_off("943", "286"));
        // liquidation
        assert!(is_residual_write_off("976", "104"));
        assert!(is_residual_write_off("976", "286"));
        assert!(!is_residual_write_off("133", "122"));
        // The rest of a low-value asset and the sale proceeds are not residual-value write-offs.
        assert!(!is_residual_write_off("92", "132"));
        assert!(!is_residual_write_off("377", "712"));
    }
}
