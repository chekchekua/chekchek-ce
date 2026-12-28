//! The provider of `module_sdk_ledger::ports::ProductMaterials`: the purchase cost of the materials
//! in a quantity of a product, taken as the material articles of its planned cost.

use module_sdk_ledger::kinds::{ExpenseItem, Item};
use module_sdk_ledger::ports::ProductMaterials;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use module_sdk_ledger::vat::compensated::{ByRate, MadeInto};

use crate::model::articles::Attrs;
use crate::model::plan::planned;
use crate::queries::composition::purchased_in;

/// The total of the material articles in `amounts` (by costing article), the own semi-finished
/// products whole.
fn materials_base(
    ctx: &dyn PostingReads,
    amounts: &[(Ref<ExpenseItem>, Amount)],
) -> Result<Amount> {
    let mut attrs = Attrs::new(ctx);
    let mut base = Amount::ZERO;
    for (article, amount) in amounts {
        if attrs
            .of(Some(&article.to_string()))?
            .cost_article
            .is_material()
        {
            base += *amount;
        }
    }
    Ok(base)
}

/// [`ProductMaterials`] over the planned cost of the module.
pub struct PlannedMaterials;

impl ProductMaterials for PlannedMaterials {
    fn materials_cost(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        qty: Qty,
        on: Date,
    ) -> Result<Amount> {
        let Some(plan) = planned(ctx, org, item, on)? else {
            return Ok(Amount::ZERO);
        };
        materials_base(ctx, &plan.amounts(qty))
    }

    fn purchased_cost(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        qty: Qty,
        on: Date,
        inside: &MadeInto,
    ) -> Result<Option<ByRate>> {
        let Some(plan) = planned(ctx, org, item, on)? else {
            return Ok(None);
        };
        purchased_in(ctx, org, item, on, inside, &plan.amounts(qty))
    }

    /// The documents whose material issue marks the compensating liabilities of an exempt product
    /// (`documents::common::issue_requests`).
    fn issues_materials(&self, doc_type: &str) -> bool {
        doc_type == crate::documents::material_issue::MATERIAL_ISSUE
            || doc_type == crate::documents::production_output::PRODUCTION_OUTPUT
    }
}
