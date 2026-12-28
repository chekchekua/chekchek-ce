//! `analytics.revenueMethod.list {org, costObject}` returns how the revenue of a cost object is
//! recognized, with its dates, and the expected total costs with theirs.

use chrono::NaiveDate;
use kernel::{Amount, Id};
use schemars::JsonSchema;
use serde::Serialize;

use crate::error::Result;
use crate::kinds::Organization;
use crate::platform::analytics::revenue_methods::{self, RevenueMethod};
use crate::typed::{AnyItemRef, Kind};
use crate::usecase::Query;

crate::input! {
    #[derive(Debug)]
    pub struct RevenueMethodListInput {
        org: ["required", "uuid"],
        costObject: ["required", "uuid"],
    }
}

/// The method of the object from a date.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RevenueMethodView {
    pub valid_from: NaiveDate,
    pub method: RevenueMethod,
    /// Without VAT.
    #[schemars(with = "Option<String>")]
    pub hour_price: Option<Amount>,
    /// Provided before the date and not billed yet, without VAT.
    #[schemars(with = "Option<String>")]
    pub unbilled_before: Option<Amount>,
}

/// The expected total costs of the object from a date.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EstimateView {
    pub valid_from: NaiveDate,
    #[schemars(with = "String")]
    pub expected_costs: Amount,
}

/// How the revenue of a cost object is recognized in an organization.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RevenueMethodListOutput {
    #[schemars(with = "String")]
    pub org: Id,
    #[schemars(with = "String")]
    pub cost_object: Id,
    /// Without a record the revenue is recognized by the acts.
    pub methods: Vec<RevenueMethodView>,
    pub estimates: Vec<EstimateView>,
}

/// The methods and the estimates of `object` in `org`, as the API returns them.
pub(crate) fn methods_of(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    object: AnyItemRef,
) -> Result<RevenueMethodListOutput> {
    ctx.catalog_item_of(Organization::CODE, org)?;
    let methods = revenue_methods::methods(ctx, org, object)?
        .into_iter()
        .map(|m| RevenueMethodView {
            valid_from: m.from,
            method: m.value.revenue_method,
            hour_price: m.value.hour_price,
            unbilled_before: m.value.unbilled_before,
        })
        .collect();
    let estimates = revenue_methods::estimates(ctx, org, object)?
        .into_iter()
        .map(|e| EstimateView {
            valid_from: e.from,
            expected_costs: e.value.expected_costs,
        })
        .collect();
    Ok(RevenueMethodListOutput {
        org: *org,
        cost_object: object.id(),
        methods,
        estimates,
    })
}

pub struct RevenueMethodList;

impl Query for RevenueMethodList {
    const NAME: &'static str = "analytics.revenueMethod.list";
    /// `READ` of «Об'єкти аналітики», as the card of the object.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::owner(
        crate::usecase::OwnerAction::Read,
        crate::usecase::Target::Id("costObject"),
    );
    const DESCRIPTION: &'static str = "Способи визнання доходу об'єкта";
    const DETAILS: &'static str = "Спосіб визнання доходу об'єкта витрат і очікувані загальні витрати, кожен запис — з датою, з якої діє. Без запису дохід визнають за актами.";
    type Speed = crate::usecase::Fast;
    type Input = RevenueMethodListInput;
    type Output = RevenueMethodListOutput;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<RevenueMethodListOutput>()
    }

    fn execute(
        &self,
        input: RevenueMethodListInput,
        ctx: &dyn crate::InteractiveReads,
    ) -> Result<RevenueMethodListOutput> {
        methods_of(ctx, &input.org, AnyItemRef(*input.cost_object))
    }
}
