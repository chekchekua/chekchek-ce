//! `analytics.estimate.set {org, validFrom, costObject, expectedCosts}` sets the expected total costs
//! of a cost object from a date (НП(С)БО 15 п. 11). A new estimate acts from its date on.

use crate::ctx::WriteCtx;
use crate::error::Result;
use crate::kinds::Organization;
use crate::platform::analytics::revenue_methods;
use crate::typed::{AnyItemRef, Kind};
use crate::usecase::Command;

use super::revenue_method_list::{RevenueMethodListOutput, methods_of};

crate::input! {
    #[derive(Debug)]
    pub struct EstimateSetInput {
        org: ["required", "uuid"],
        validFrom: ["required", "date"],
        costObject: ["required", "uuid"],
        expectedCosts: ["required", "amount"],
    }
}

crate::receipt! {
    /// What `analytics.estimate.set` wrote.
    pub struct EstimateSetWritten {
        pub org: kernel::Id,
        pub cost_object: kernel::Id,
    }
}

pub struct EstimateSet;

impl Command for EstimateSet {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Data;
    const NAME: &'static str = "analytics.estimate.set";
    /// Requires `EDIT` on «Об'єкти аналітики», the same as the object's card.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::owner(
        crate::usecase::OwnerAction::Edit,
        crate::usecase::Target::Id("costObject"),
    );
    const DESCRIPTION: &'static str = "Оцінка всіх витрат об'єкта";
    const DETAILS: &'static str = "Оцінка всіх витрат договору на дату: ступінь завершеності — частка понесених витрат у ній. Перегляд оцінки діє з його дати, минулі місяці не перераховуються.";
    const ERRORS: &'static [crate::usecase::ErrorCode] = &[
        crate::usecase::ErrorCode::NotFound,
        crate::usecase::ErrorCode::PeriodLocked,
    ];
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("validFrom", "Діє з"),
        ("costObject", "Об'єкт витрат"),
        ("expectedCosts", "Очікувані загальні витрати"),
    ];
    type Input = EstimateSetInput;
    type Output = EstimateSetWritten;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<RevenueMethodListOutput>()
    }

    /// The methods and the estimates of the object, as `analytics.revenueMethod.list` returns them.
    fn respond(
        &self,
        done: &EstimateSetWritten,
        ctx: &dyn crate::InteractiveReads,
    ) -> Result<serde_json::Value> {
        Ok(serde_json::to_value(methods_of(
            ctx,
            &done.org,
            AnyItemRef(done.cost_object),
        )?)?)
    }

    fn execute(
        &self,
        input: EstimateSetInput,
        ctx: &mut WriteCtx<'_>,
    ) -> Result<EstimateSetWritten> {
        // A record for an organization that is not in the database is error 1004.
        ctx.read().catalog_item_of(Organization::CODE, &input.org)?;
        revenue_methods::set_estimate(
            ctx,
            &input.org,
            *input.valid_from,
            AnyItemRef(*input.cost_object),
            *input.expected_costs,
        )?;
        Ok(EstimateSetWritten {
            org: *input.org,
            cost_object: *input.cost_object,
        })
    }
}
