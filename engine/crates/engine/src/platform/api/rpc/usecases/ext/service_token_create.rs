//! `ext.serviceToken.create {service}` — a new token of an external service; the tokens before it
//! stop working at once. For a person only (`x-agent: NEVER`).

use crate::ctx::WriteCtx;
use crate::error::Result;
use crate::platform::ext::service::ServiceCode;
use crate::usecase::Command;

use super::{IssuedServiceToken, ServiceTokenIssued};

crate::input! {
    #[derive(Debug)]
    pub struct ServiceTokenCreateInput {
        service: ["trim", "required", "string"],
    }
}

pub struct ServiceTokenCreate;

impl Command for ServiceTokenCreate {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Access;
    const NAME: &'static str = "ext.serviceToken.create";
    const DESCRIPTION: &'static str = "Новий токен сервісу";
    const DETAILS: &'static str = "Токен показано один раз; попередній перестає діяти.";
    const AGENT: crate::usecase::AgentPolicy = crate::usecase::AgentPolicy::Never;
    const ACCESS: crate::usecase::Access =
        crate::usecase::Access::special(&crate::platform::access::ADMIN_USERS);
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const SINCE: &'static str = crate::usecase::API_NEXT;
    const SECRET_REPEAT: &'static str = "Токен уже видано цим запитом; видайте новий";
    type Input = ServiceTokenCreateInput;
    type Output = ServiceTokenIssued;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<IssuedServiceToken>()
    }

    fn respond(
        &self,
        done: &ServiceTokenIssued,
        ctx: &dyn crate::InteractiveReads,
    ) -> Result<serde_json::Value> {
        done.answer(ctx)
    }

    fn execute(
        &self,
        input: ServiceTokenCreateInput,
        ctx: &mut WriteCtx<'_>,
    ) -> Result<ServiceTokenIssued> {
        let code = ServiceCode::of_param("service", &input.service)?;
        let issued = ctx.renew_service_token(&code)?;
        ServiceTokenIssued::of(issued, code.as_str())
    }
}
