//! The non-current assets of the counts before the annual statements
//! (`module_sdk_ledger::ports::InventoryCounts`): the assets in use and those held for sale, and
//! the counts that checked them. The land and the buildings have a term of their own (Положення
//! про інвентаризацію № 879, розд. I п. 10).

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::ports::{CountKey, CountObject, CountRecord, CountSubject, InventoryCounts};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};

use crate::documents::asset_count::{COUNT, CountTables, CountTotals};
use crate::queries::{load_card, state};

/// [`InventoryCounts`] of the non-current assets.
pub struct AssetCounts;

/// The accounts of the land, the investment property and the buildings.
fn is_real_estate(account: &str) -> bool {
    [
        acc::INVESTMENT_PROPERTY.code(),
        acc::LAND.code(),
        acc::BUILDINGS.code(),
    ]
    .iter()
    .any(|code| account.starts_with(code))
}

/// The asset as an object of the counts.
fn object(ctx: &dyn PostingReads, asset: Ref<FixedAsset>) -> Result<CountObject> {
    let card = load_card(ctx, &asset.id())?;
    let subject = if is_real_estate(card.account.code()) {
        CountSubject::RealEstate
    } else {
        CountSubject::NonCurrentAssets
    };
    Ok(CountObject {
        subject,
        key: CountKey::of("asset", asset.id()),
        item: Some(asset.id()),
    })
}

impl InventoryCounts for AssetCounts {
    fn objects(&self, ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Vec<CountObject>> {
        let bound = MomentBound::end_of_day(at);
        let mut assets = state::assets_in_use(ctx, org, bound)?;
        assets.extend(state::assets_held_for_sale(ctx, org, bound)?);
        assets.into_iter().map(|a| object(ctx, a)).collect()
    }

    /// A row without a result is an asset the commission has not checked yet.
    fn counts(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<CountRecord>> {
        let docs = ctx.all_documents(&DocFilter {
            org: Some(*org),
            types: Some(vec![COUNT.to_string()]),
            from: Some(from),
            to: Some(to),
            include_deleted: Some(false),
            ..Default::default()
        })?;
        let t = CountTotals::F;
        let mut out = Vec::with_capacity(docs.len());
        for doc in docs {
            // A draft of the rows: the count is never posted, so a row may be incomplete.
            let rows = doc.table_draft(CountTables::F.assets).strict()?;
            let mut covers = Vec::new();
            for row in rows.iter().filter(|r| r.check_result.is_some()) {
                if let Some(asset) = row.asset {
                    covers.push(object(ctx, asset)?);
                }
            }
            out.push(CountRecord {
                document: doc.id,
                date: doc.date,
                covers,
                shortage: doc.totals.read(t.shortage)?,
                surplus: doc.totals.read(t.surplus)?,
                findings: None,
            });
        }
        Ok(out)
    }
}
