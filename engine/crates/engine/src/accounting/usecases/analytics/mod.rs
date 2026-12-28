//! `analytics.*`: an organization's analytics rules by date, the values derived from an item by
//! date, the price of a cost object, the recognition of its revenue and its expected costs by date, and the fields of the «Аналітика» block. The prefix
//! belongs to the accounting core; `catalog.save` writes the catalogs «Види аналітики» and «Об'єкти
//! аналітики» (the type of an object is `subtype`).

mod derived_list;
mod derived_set;
mod estimate_set;
mod field_list;
mod price_list;
mod price_set;
mod revenue_method_list;
mod revenue_method_set;
mod rule_list;
mod rule_set;

pub use derived_list::{DerivedList, DerivedListInput, DerivedListOutput, DerivedView};
pub use derived_set::{DerivedSet, DerivedSetInput};
pub use estimate_set::{EstimateSet, EstimateSetInput};
pub use field_list::{FieldList, FieldListInput, FieldListOutput};
pub use price_list::{PriceList, PriceListInput, PriceListOutput, PriceView};
pub use price_set::{PriceSet, PriceSetInput};
pub use revenue_method_list::{
    EstimateView, RevenueMethodList, RevenueMethodListInput, RevenueMethodListOutput,
    RevenueMethodView,
};
pub use revenue_method_set::{RevenueMethodSet, RevenueMethodSetInput};
pub use rule_list::{RuleList, RuleListInput, RuleListOutput, RuleView};
pub use rule_set::{RuleSet, RuleSetInput};

use crate::app::CoreBuilder;

pub(crate) fn register(app: &mut CoreBuilder<'_>) {
    app.usecase(RuleList)
        .usecase(RuleSet)
        .usecase(FieldList)
        .usecase(DerivedList)
        .usecase(DerivedSet)
        .usecase(PriceList)
        .usecase(PriceSet)
        .usecase(RevenueMethodList)
        .usecase(RevenueMethodSet)
        .usecase(EstimateSet);
}
