//! `module_sdk_ledger::ports::AssetUsage` by the registers of the module
//! ([`crate::queries::state::usage`]): an asset is in use between its commissioning (or opening
//! balances) and its disposal or reclassification to held for sale.

use module_sdk_ledger::acc;
use module_sdk_ledger::ports::{EntrepreneurAsset, EntrepreneurGroup, PurchaseCost};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

use crate::model::AssetCard;
use crate::model::groups::{GroupKind, TAX_THRESHOLD, TaxGroup};
use crate::queries::state::{balances, usage};
use crate::registers::{InUseRecord, TaxOp, TaxRecord};

/// The provider of the port [`module_sdk_ledger::ports::AssetUsage`]: the state of an asset for the
/// objects other modules link to its card (the objects of local taxes).
pub struct UsagePort;

impl module_sdk_ledger::ports::AssetUsage for UsagePort {
    fn state(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: Ref<module_sdk_ledger::assets::FixedAsset>,
        at: MomentBound,
    ) -> Result<module_sdk_ledger::ports::AssetState> {
        let u = usage(ctx, org, asset, at)?;
        Ok(module_sdk_ledger::ports::AssetState {
            in_use: u.in_use,
            disposed_on: u.disposed.map(|(date, _)| date),
        })
    }

    fn entrepreneur_asset(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: Ref<module_sdk_ledger::assets::FixedAsset>,
        at: MomentBound,
    ) -> Result<Option<EntrepreneurAsset>> {
        let u = usage(ctx, org, asset, at)?;
        let (true, Some(commissioned_on)) = (u.in_use, u.commissioned_on) else {
            return Ok(None);
        };
        let card = AssetCard::load(ctx, org, asset)?;
        // пп. 177.4.5 ПКУ: the costs not connected with the business are no expenses
        if card.no_tax_depreciation(commissioned_on, Period::of(at.moment().date)) {
            return Ok(None);
        }
        let Some(group) = entrepreneur_group(card.tax_group) else {
            return Ok(None);
        };
        // The account of the document that put the asset into use may be later than the date of the
        // use itself (opening balances): the cost is there at the end of the day of its movement.
        let from = match u.commissioned_by {
            Some(doc) => ctx
                .document_opt(&doc)?
                // saturate: a recorder that is no document has no date of its own
                .map_or(commissioned_on, |d| d.date.max(commissioned_on)),
            None => commissioned_on,
        };
        let cost = balances(ctx, org, &card, MomentBound::end_of_day(from))?.cost;
        // пп. 14.1.138 ПКУ: a cheaper object is no fixed asset
        if group != EntrepreneurGroup::Intangible
            && let Some(limit) = TAX_THRESHOLD.on(ctx, commissioned_on)?
            && cost <= limit
        {
            return Ok(None);
        }
        Ok(Some(EntrepreneurAsset {
            commissioned_on,
            cost,
            life: card.life,
            tax_life: card.tax_life,
            group,
        }))
    }

    fn purchase_cost(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: Ref<module_sdk_ledger::assets::FixedAsset>,
        at: MomentBound,
    ) -> Result<PurchaseCost> {
        let card = AssetCard::load(ctx, org, asset)?;
        // A card of a fixed or intangible asset is refused below the threshold when it is put into
        // use, so only a card of a low-value object is compared with it.
        if card.tax_group.kind != GroupKind::OneOff {
            return Ok(PurchaseCost::FixedAsset);
        }
        let date = at.moment().date;
        // пп. 177.4.5 ПКУ: the costs not connected with the business are no expenses
        if card.no_tax_depreciation(date, Period::of(date)) {
            return Ok(PurchaseCost::FixedAsset);
        }
        let b = balances(ctx, org, &card, at)?;
        Ok(match TAX_THRESHOLD.on(ctx, date)? {
            Some(limit) if b.cost + b.capital > limit => PurchaseCost::FixedAsset,
            Some(_) | None => PurchaseCost::LowValue,
        })
    }

    fn in_use_register(&self) -> &'static str {
        InUseRecord::CODE
    }

    fn first_use(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: Ref<module_sdk_ledger::assets::FixedAsset>,
    ) -> Result<Option<StoredMovement>> {
        let key = RegKey::of(asset.id());
        Ok(ctx
            .key_movements(InUseRecord::CODE, org, &key, None, None)?
            .into_iter()
            .filter(|m| m.sign > 0)
            .min_by_key(|m| (m.moment, m.line_no)))
    }

    fn purchases(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: Ref<module_sdk_ledger::assets::FixedAsset>,
    ) -> Result<Vec<Id>> {
        let capital = AssetCard::load(ctx, org, asset)?.class.capital_account;
        let mut out = Vec::new();
        for supplier in [acc::SUPPLIERS.code(), acc::FOREIGN_SUPPLIERS.code()] {
            for e in ctx.gl_entries(&EntryQuery {
                org: Some(*org),
                dr: Some(capital.code().to_string()),
                cr: Some(supplier.to_string()),
                account: Some(capital.code().to_string()),
                sub_filter: [Some(asset.id().to_string()), None, None],
                ..Default::default()
            })? {
                if !out.contains(&e.recorder_id) {
                    out.push(e.recorder_id);
                }
            }
        }
        Ok(out)
    }

    fn improvements(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: Ref<module_sdk_ledger::assets::FixedAsset>,
        at: MomentBound,
    ) -> Result<Vec<(Date, Amount)>> {
        let key = RegKey::of(asset.id());
        let mut out = Vec::new();
        for m in ctx.key_movements(TaxRecord::CODE, org, &key, None, Some(at))? {
            let r = TaxRecord::from_reg_row(&m.row)?;
            if r.operation == TaxOp::Improvement && m.sign > 0 {
                out.push((m.moment.date, r.cost));
            }
        }
        out.sort_by_key(|(date, _)| *date);
        Ok(out)
    }
}

/// The group of пп. 177.4.9 ПКУ for a tax group of the card (пп. 138.3.3, п. 138.3.4); `None`: the
/// asset is not depreciated by an entrepreneur (land; low-value assets and library funds are no
/// fixed assets, пп. 14.1.138).
fn entrepreneur_group(group: &TaxGroup) -> Option<EntrepreneurGroup> {
    match group.kind {
        GroupKind::Land | GroupKind::OneOff => None,
        GroupKind::Intangible => Some(EntrepreneurGroup::Intangible),
        GroupKind::Tangible => Some(match group.code {
            "2" => EntrepreneurGroup::LandImprovement,
            "3.1" | "3.2" | "3.3" => EntrepreneurGroup::Building,
            _ => EntrepreneurGroup::Equipment,
        }),
    }
}
