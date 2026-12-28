//! `ext.*` — external services: their registration (`ext.service.create`, `ext.service.list`,
//! `ext.serviceToken.create`) and the fields and buttons a service adds to documents and catalogs
//! (`ext.define`, `ext.list`, `ext.remove`). The rules are in [`crate::platform::ext`].

mod define;
mod list;
mod remove;
mod service_create;
mod service_list;
mod service_token_create;

pub use define::{ExtDefine, ExtDefineInput};
pub use list::{ExtList, ExtListInput};
pub use remove::{ExtRemove, ExtRemoveInput};
pub use service_create::{ServiceCreate, ServiceCreateInput};
pub use service_list::ServiceList;
pub use service_token_create::{ServiceTokenCreate, ServiceTokenCreateInput};

use schemars::JsonSchema;
use serde::Serialize;

use crate::app::CoreBuilder;
use crate::error::{Error, Result};
use crate::platform::ext::service::{Service, ServiceCode};
use crate::usecase::{Code, Secret};
use crate::users::{AgentGrant, IssuedAgentToken};

const LABELS: &[(&str, &str)] = &[
    ("service", "Сервіс"),
    ("code", "Код сервісу"),
    ("name", "Назва сервісу"),
    ("contract", "Версія контракту"),
    ("roles", "Права сервісу"),
    ("targetKind", "Документ чи довідник"),
    ("target", "Вид документа чи довідник"),
    ("definition", "Поля й дії"),
];

crate::receipt! {
    /// What a method that issues a token of a service wrote: the token (a [`Secret`]: the receipt
    /// is never kept, a repeat of its `requestId` is refused) and the code of the service.
    pub struct ServiceTokenIssued {
        pub token: Secret<String>,
        pub service: Code,
    }
}

impl ServiceTokenIssued {
    fn of(issued: IssuedAgentToken, service: &str) -> Result<ServiceTokenIssued> {
        Ok(ServiceTokenIssued {
            token: issued.token,
            service: Code::new(service)?,
        })
    }

    fn answer(&self, ctx: &dyn crate::InteractiveReads) -> Result<serde_json::Value> {
        Ok(serde_json::to_value(IssuedServiceToken {
            token: self.token.clone(),
            service: ctx.ext_service(self.service.as_str())?,
        })?)
    }
}

/// The token of a service, shown once, and the service.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ExtServiceToken")]
pub struct IssuedServiceToken {
    pub token: Secret<String>,
    pub service: Service,
}

/// The service a declaration belongs to: the one named, or the calling service itself.
fn service_or_caller(named: Option<&str>, actor: &crate::Actor) -> Result<ServiceCode> {
    let own = || actor.agent.as_ref().and_then(AgentGrant::service);
    let code = named
        .or_else(own)
        .ok_or_else(|| Error::field("service", "Не заповнено поле «Сервіс»"))?;
    ServiceCode::of_param("service", code)
}

pub(crate) fn register(app: &mut CoreBuilder<'_>) {
    app.usecase(ServiceList)
        .usecase(ServiceCreate)
        .usecase(ServiceTokenCreate)
        .usecase(ExtList)
        .usecase(ExtDefine)
        .usecase(ExtRemove);
}
