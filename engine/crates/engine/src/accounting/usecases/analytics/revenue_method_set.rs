//! `analytics.revenueMethod.set {org, validFrom, costObject, method, hourPrice?, unbilledBefore?}` sets
//! how the revenue of a cost object is recognized from the first day of a month (НП(С)БО 15 п.
//! 10–14). The checks are in `crate::platform::analytics::revenue_methods::set_method`.

use crate::ctx::WriteCtx;
use crate::error::Result;
use crate::kinds::Organization;
use crate::platform::analytics::revenue_methods::{self, MethodRecord, RevenueMethod};
use crate::typed::{AnyItemRef, Kind};
use crate::usecase::Command;

use super::revenue_method_list::{RevenueMethodListOutput, methods_of};

crate::input! {
    #[derive(Debug)]
    pub struct RevenueMethodSetInput {
        org: ["required", "uuid"],
        validFrom: ["required", "date"],
        costObject: ["required", "uuid"],
        method: ["required", {"one_of": RevenueMethod}],
        hourPrice: "amount",
        unbilledBefore: "amount",
    }
}

crate::receipt! {
    /// What `analytics.revenueMethod.set` wrote.
    pub struct RevenueMethodSetWritten {
        pub org: kernel::Id,
        pub cost_object: kernel::Id,
    }
}

pub struct RevenueMethodSet;

impl Command for RevenueMethodSet {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Data;
    const NAME: &'static str = "analytics.revenueMethod.set";
    /// Requires `EDIT` on «Об'єкти аналітики», the same as the object's card.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::owner(
        crate::usecase::OwnerAction::Edit,
        crate::usecase::Target::Id("costObject"),
    );
    const DESCRIPTION: &'static str = "Спосіб визнання доходу об'єкта";
    const DETAILS: &'static str = "Як визнають дохід за договором з першого дня місяця: BY_ACTS — лише за актами; STAGE_OF_COMPLETION — ціна × частка витрат в очікуваних загальних; RECOVERABLE_COSTS — у сумі витрат, що будуть відшкодовані; HOURLY — відпрацьовані години × ціна години. Крім способу за актами, дохід без акта нараховує закриття місяця. Для погодинного договору можна вказати суму послуг, наданих до цієї дати й ще не виставлених.";
    const ERRORS: &'static [crate::usecase::ErrorCode] = &[
        crate::usecase::ErrorCode::NotFound,
        crate::usecase::ErrorCode::PeriodLocked,
    ];
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("validFrom", "Діє з"),
        ("costObject", "Об'єкт витрат"),
        ("method", "Спосіб визнання доходу"),
        ("hourPrice", "Ціна години без ПДВ"),
        ("unbilledBefore", "Надано й не виставлено до дати, без ПДВ"),
    ];
    type Input = RevenueMethodSetInput;
    type Output = RevenueMethodSetWritten;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<RevenueMethodListOutput>()
    }

    /// The methods and the estimates of the object, as `analytics.revenueMethod.list` returns them.
    fn respond(
        &self,
        done: &RevenueMethodSetWritten,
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
        input: RevenueMethodSetInput,
        ctx: &mut WriteCtx<'_>,
    ) -> Result<RevenueMethodSetWritten> {
        // A record for an organization that is not in the database is error 1004.
        ctx.read().catalog_item_of(Organization::CODE, &input.org)?;
        revenue_methods::set_method(
            ctx,
            &input.org,
            *input.valid_from,
            AnyItemRef(*input.cost_object),
            &MethodRecord {
                revenue_method: input.method.get(),
                hour_price: input.hour_price.map(|p| *p),
                unbilled_before: input.unbilled_before.map(|p| *p),
            },
        )?;
        Ok(RevenueMethodSetWritten {
            org: *input.org,
            cost_object: *input.cost_object,
        })
    }
}
