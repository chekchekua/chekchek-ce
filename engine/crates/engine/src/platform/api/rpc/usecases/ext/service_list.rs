//! `ext.service.list` — the registered external services: their keys, their roles and how the events
//! reach them ([`crate::platform::ext::state`]).

use schemars::JsonSchema;
use serde::Serialize;

use crate::error::Result;
use crate::platform::events::log::KEEP_DAYS;
use crate::platform::ext::state::ServiceView;
use crate::usecase::Query;

/// The services by code.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ExtServices")]
pub struct ServiceListOutput {
    pub items: Vec<ServiceView>,
    /// How many days the events wait for a service; after that it reads everything again.
    pub keep_days: i64,
}

pub struct ServiceList;

impl Query for ServiceList {
    const NAME: &'static str = "ext.service.list";
    const ACCESS: crate::usecase::Access =
        crate::usecase::Access::special(&crate::platform::access::ADMIN_USERS);
    const DESCRIPTION: &'static str = "Зовнішні сервіси";
    const DETAILS: &'static str = "Стан доставки подій (`delivery`): `waiting` — скільки подій після останньої підтвердженої, `resync` — сервіс має перечитати все. Токена й секрету підпису тут немає.";
    const SINCE: &'static str = crate::usecase::API_NEXT;
    type Speed = crate::usecase::Fast;
    type Input = crate::usecase::NoInput;
    type Output = ServiceListOutput;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        _input: crate::usecase::NoInput,
        ctx: &dyn crate::InteractiveReads,
    ) -> Result<ServiceListOutput> {
        Ok(ServiceListOutput {
            items: ctx.service_views()?,
            keep_days: KEEP_DAYS,
        })
    }
}
