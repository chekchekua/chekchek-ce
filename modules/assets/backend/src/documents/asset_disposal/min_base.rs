//! The minimum VAT base of a sale of a non-current asset (п. 188.1 ПКУ): not lower than its balance
//! (residual) value at the start of the month of the sale. The VAT on the difference is a liability
//! of the seller that is not charged to the buyer (Dt 949 Ct 643, whose credit
//! `module_sdk_ledger::vat::liability::direct` moves to the account of the scheme in force;
//! `vat_events`
//! `MIN_BASE`; the tax invoice of type 15 of `mod-vat`). The expense item, the event and the switch
//! of the control are those of the core service (`module_sdk_ledger::vat::min_base`). The entry
//! keeps its own text, because the base of an asset is its residual value, not a purchase price.

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref};
use module_sdk_ledger::vat::attrs;
use module_sdk_ledger::{
    vat,
    vat::{VatEvent, VatRate, min_base},
};

use crate::documents::common::vat_on;
use crate::model::AssetCard;
use crate::queries::pending::balances_due;
use crate::queries::state;

/// What the minimum VAT base of a sale row needs: its rate, the minimum base, the price without VAT
/// and the asset.
pub(crate) struct Floor {
    pub asset: Ref<FixedAsset>,
    pub rate: Option<VatRate>,
    pub floor: Amount,
    pub net: Amount,
    pub title: String,
    /// The content of the entry when it is not a sale (the return of a leased object).
    pub content: Option<String>,
}

/// The minimum base applies to an organization that is a VAT payer, as the service of the core
/// decides (`module_sdk_ledger::vat::min_base::enabled`; one reading for goods and assets). The
/// accounting policy cannot switch it off (п. 188.1 абз. 2 ПКУ).
pub(crate) fn min_base_applies(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    on: Date,
) -> Result<bool> {
    min_base::enabled(ctx, org, on)
}

/// Minimum VAT base of an asset sale (п. 188.1 ПКУ): the asset's balance (residual) value by the
/// accounting data at the start of the month of the sale or, for an asset that came on the balance
/// during the month, its carrying amount at `now` (before the disposal). The depreciation of the
/// months before it that are not closed yet is in it ([`balances_due`]).
pub(crate) fn vat_floor(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    card: &AssetCard,
    on: Date,
    now: MomentBound,
) -> Result<Amount> {
    let period = Period::of(on);
    let start = MomentBound::start_of_day(period.first_day());
    let at = if state::usage(ctx, org, card.id, start)?.on_balance() {
        start
    } else {
        now
    };
    Ok(balances_due(ctx, org, card, (period, at))?
        .0
        .carrying_amount()
        .max_of(Amount::ZERO))
}

/// Books the VAT on the difference between the minimum base and the price of a sale: Dt 949 Ct 643
/// and `vat_events` (`min_base`) per asset, the credit moved to the account of the scheme in force
/// (`liability::direct`). The event names its asset: the tax invoice of type 15 has a row for each.
pub(crate) fn post_min_base(
    ctx: &dyn PostingReads,
    rates: &vat::VatRates,
    set: &mut MovementSet,
    (parties, doc_type): ([Id; 2], &str),
    floors: Vec<Floor>,
) -> Result<Amount> {
    let item = ctx
        .catalog_by_code(ExpenseItem::CODE, min_base::EXPENSE_ITEM)?
        .map(|i| i.id.to_string());
    let tax = vat::liability::vat_tax_id(ctx)?;
    let [cp, contract] = parties;
    let mut total = Amount::ZERO;
    for Floor {
        asset,
        rate,
        floor,
        net,
        title,
        content,
    } in floors
    {
        let Some(taxed) = rate.filter(|r| r.is_taxed()) else {
            continue;
        };
        if net >= floor {
            continue;
        }
        let base = floor - net;
        let vat = vat_on(rates, base, rate);
        if vat.is_zero() {
            continue;
        }
        // The sale itself books the liability of the minimum base on 641.
        set.entry(vat::liability::direct(
            GlEntry::between(acc::OTHER_OPERATING_EXPENSE_ITEMS.account(),  acc::TAX_LIABILITIES.account(), vat)
                .dr_subs(item.clone())
                .cr_subs(parties)
                .content(content.unwrap_or_else(|| format!(
                    "Податкові зобов'язання на різницю між балансовою вартістю і ціною продажу {title} (п. 188.1 ПКУ)"
                ))),
            tax.as_deref(),
        ));
        total += vat;
        set.movement(
            VatEvent::out(min_base::EVENT)
                .party(cp, contract)
                .amounts(base + vat, vat)
                .rate(rates, taxed.code())
                .attrs(attrs::VatEventAttrs {
                    vat_rate: Some(taxed),
                    doc_type: Some(doc_type.to_string()),
                    base: Some(base),
                    asset: Some(asset.id()),
                    ..Default::default()
                })
                .movement(),
        );
    }
    Ok(total)
}
