//! `production.plannedCost.calculate {org, item, date}` proposes the planned materials cost of a
//! product from its specification and the stock cost of the materials on the date. It is read-only:
//! the accountant puts the rows into «Встановлення планової собівартості» and adds the other
//! articles.

use std::collections::BTreeMap;

use crate::documents::PlannedCostSetting;
use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::kinds::{Item, Organization};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref};
use module_sdk_ledger::usecase::Access;

use super::PLANNED_FROM_BOM;
use crate::documents::planned_cost_setting::from_bom::{FromBom, planned_from_bom};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct PlannedCostFromBomInput {
        org: ["required", "uuid"],
        item: ["required", "uuid"],
        date: ["required", "date"],
    }
}

pub struct PlannedCostCalculate;

impl Query for PlannedCostCalculate {
    const NAME: &'static str = PLANNED_FROM_BOM;
    /// The calculation of the form «Встановлення планової собівартості»: `READ` of the type.
    const ACCESS: Access = Access::doc::<PlannedCostSetting>(DocAction::Read);
    const DESCRIPTION: &'static str = "Запропонувати планову собівартість матеріалів продукту за специфікацією і собівартістю матеріалів на дату";
    const LABELS: &'static [(&'static str, &'static str)] = &[("item", "Продукт")];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = PlannedCostFromBomInput;
    type Output = FromBom;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: PlannedCostFromBomInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<FromBom> {
        ctx.catalog_item_of(Organization::CODE, &input.org)?;
        ctx.catalog_item_of(Item::CODE, &input.item)?;
        planned_from_bom(
            ctx,
            &input.org,
            Ref::new(*input.item),
            *input.date,
            &BTreeMap::new(),
        )
    }
}
