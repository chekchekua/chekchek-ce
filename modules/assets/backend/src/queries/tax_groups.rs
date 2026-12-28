//! The tax figures of the assets by tax group of ПКУ пп. 138.3.3, п. 138.3.4 for a period: the
//! tax residual value of the group at the beginning and at the end and the differences of
//! depreciation (the appendix АМ of the profit tax return, read by the closing module through
//! the port `module_sdk_ledger::ports::AssetTaxes`).

use std::collections::BTreeMap;

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::ports::TaxGroupFigures;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::load_card;
use super::state;
use super::tax_bases::tax_bases;
use super::tax_differences::tax_differences;
use crate::model::groups::TAX_GROUPS;

/// [`TaxGroupFigures`] of `org` for `from..=to`, in the order of [`TAX_GROUPS`]: the tax
/// residual values of the assets on the balance sheet (in use or held for sale, as
/// [`tax_bases`]) at the beginning of `from` and at the end of `to`, the differences of
/// [`tax_differences`] by the group of the card.
pub fn by_tax_group(
    ctx: &dyn PostingReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<TaxGroupFigures>> {
    let mut acc = Groups::default();

    let begin = dates::prev_day(from);
    for r in tax_bases(ctx, org, begin)?.rows {
        let accelerated = accelerated(ctx, org, Ref::new(r.asset), (begin, Period::of(from)))?;
        if let Some(g) = acc.of_balance(ctx, &r.asset, begin)? {
            g.tax_value_begin += r.tax_base;
            if accelerated {
                g.accelerated.tax_value_begin += r.tax_base;
            }
        }
    }
    for r in tax_bases(ctx, org, to)?.rows {
        // The breach of the last month has already moved the asset to п. 138.3.
        let accelerated = accelerated(ctx, org, Ref::new(r.asset), (to, Period::of(to).next()))?;
        if let Some(g) = acc.of_balance(ctx, &r.asset, to)? {
            g.tax_value_end += r.tax_base;
            if accelerated {
                g.accelerated.tax_value_end += r.tax_base;
            }
        }
    }

    for r in tax_differences(ctx, org, from, to)?.rows {
        let Some(g) = acc.of(ctx, &r.asset)? else {
            continue;
        };
        g.accelerated.tax_depreciation += r.accelerated_depreciation;
        let d = &mut g.differences;
        d.accounting_depreciation += r.accounting_depreciation;
        d.tax_depreciation += r.tax_depreciation;
        d.disposed_book_value += r.disposed_book_value;
        d.disposed_tax_book_value += r.disposed_tax_book_value;
        d.non_production_book_value += r.non_production_book_value;
        d.non_production_sold_cost += r.non_production_sold_cost;
        d.returned_accelerated += r.returned_accelerated;
        d.returned_regular += r.returned_regular;
    }
    Ok(TAX_GROUPS
        .iter()
        .filter_map(|g| acc.groups.remove(g.code))
        .collect())
}

/// Whether the asset on the balance sheet on `date` is depreciated by п. 43-1 підрозд. 4 розд. XX
/// ПКУ in `period`: the reclassification to 286 breaches its conditions, though the card says
/// nothing of it.
fn accelerated(
    ctx: &dyn PostingReads,
    org: &Id,
    asset: Ref<FixedAsset>,
    (date, period): (Date, Period),
) -> Result<bool> {
    if !load_card(ctx, &asset.id())?.accelerated_in(period) {
        return Ok(false);
    }
    let usage = state::usage(ctx, org, asset, MomentBound::end_of_day(date))?;
    Ok(usage.held_for_sale.is_none())
}

/// The figures being summed by group, with the group of each card and the date since which it is a
/// non-production asset read once.
#[derive(Default)]
struct Groups {
    cards: BTreeMap<Id, (Option<&'static str>, Option<Date>)>,
    groups: BTreeMap<&'static str, TaxGroupFigures>,
}

impl Groups {
    /// The group of the card and the date since which the asset is a non-production one. No group
    /// for the groups 10, 11, which are not fixed assets of ПКУ пп. 14.1.138 and have no row in the
    /// appendix АМ.
    fn card(
        &mut self,
        ctx: &dyn PostingReads,
        asset: &Id,
    ) -> Result<(Option<&'static str>, Option<Date>)> {
        if let Some(c) = self.cards.get(asset) {
            return Ok(*c);
        }
        let card = load_card(ctx, asset)?;
        let g = card.tax_group;
        let c = (
            (!g.outside_tax_differences()).then_some(g.code),
            card.non_production_from,
        );
        self.cards.insert(*asset, c);
        Ok(c)
    }

    /// The figures of the group for the balance value on `date`: a non-production asset is not
    /// depreciated (ПКУ пп. 138.3.2), so it is not in the group.
    fn of_balance(
        &mut self,
        ctx: &dyn PostingReads,
        asset: &Id,
        date: Date,
    ) -> Result<Option<&mut TaxGroupFigures>> {
        match self.card(ctx, asset)? {
            (_, Some(from)) if from <= date => Ok(None),
            _ => self.of(ctx, asset),
        }
    }

    /// The figures of the group of the card.
    fn of(&mut self, ctx: &dyn PostingReads, asset: &Id) -> Result<Option<&mut TaxGroupFigures>> {
        let (code, _) = self.card(ctx, asset)?;
        Ok(code.map(|code| {
            self.groups.entry(code).or_insert_with(|| TaxGroupFigures {
                group: code.to_string(),
                ..Default::default()
            })
        }))
    }
}
