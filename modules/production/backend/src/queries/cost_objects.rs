//! The cost objects (contracts, orders, projects) that have costs of a product on 23.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

/// The cost objects with costs of `product` left on 23 at the end of `date`, with the costs.
pub(crate) fn with_costs(
    ctx: &ReadCtx<'_>,
    org: &Id,
    product: Ref<Item>,
    date: Date,
) -> Result<Vec<(Id, Amount)>> {
    // The third subconto of 23 is the product.
    let of_product = AccountQuery::new(acc::PRODUCTION.code()).sub(2, product);
    let rows = ctx.account_balance_by_side(org, &of_product, MomentBound::end_of_day(date))?;

    let mut by_object: BTreeMap<Id, Amount> = BTreeMap::new();
    for row in rows {
        if let Some(object) = row.side.carrier {
            *by_object.entry(object).or_default() += row.net;
        }
    }
    by_object.retain(|_, costs| !costs.is_zero());
    Ok(by_object.into_iter().collect())
}
