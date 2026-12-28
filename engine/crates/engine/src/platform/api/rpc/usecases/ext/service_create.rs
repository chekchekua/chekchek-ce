//! `ext.service.create {code, name, roles?, contract?}` — an administrator registers an external
//! service: its user of the kind «Сервіс» with the roles and its token, shown once. No token may call the method
//! (`x-agent: NEVER`): neither an AI agent nor a service registers services.

use crate::ctx::WriteCtx;
use crate::error::Result;
use crate::platform::ext::service::{NewService, ServiceCode};
use crate::usecase::Command;

use super::{IssuedServiceToken, ServiceTokenIssued};

crate::input! {
    #[derive(Debug)]
    pub struct ServiceCreateInput {
        code: ["trim", "required", "string"],
        name: ["trim", "required", "string", {"max_length": 100}],
        roles: {"list_of": ["required", "string"]},
        contract: ["trim", "string"],
    }
}

pub struct ServiceCreate;

impl Command for ServiceCreate {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Access;
    const NAME: &'static str = "ext.service.create";
    const DESCRIPTION: &'static str = "Зареєструвати зовнішній сервіс";
    const DETAILS: &'static str = "Відповідь містить токен сервісу, його показано один раз. Сервіс — користувач виду «Сервіс»; він працює лише через API зі своїм токеном, і журнал змін позначає його дії «через сервіс». `roles` — коди ролей (`access.role.list`), які визначають, що він читає й записує; без них сервіс — «Адміністратор» з усіма правами, тож завжди називайте потрібні ролі. Змінити їх — `access.userRoles.set`, вимкнути сервіс — `user.disable`. `contract` — версія контракту, на яку сервіс написано; без неї — чинна.";
    const AGENT: crate::usecase::AgentPolicy = crate::usecase::AgentPolicy::Never;
    const ACCESS: crate::usecase::Access =
        crate::usecase::Access::special(&crate::platform::access::ADMIN_USERS);
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const SINCE: &'static str = crate::usecase::API_NEXT;
    const SECRET_REPEAT: &'static str =
        "Сервіс уже зареєстровано цим запитом; новий токен видає ext.serviceToken.create";
    type Input = ServiceCreateInput;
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
        input: ServiceCreateInput,
        ctx: &mut WriteCtx<'_>,
    ) -> Result<ServiceTokenIssued> {
        let code = ServiceCode::of_param("code", &input.code)?;
        let issued = ctx.register_service(&NewService {
            code: code.clone(),
            name: input.name,
            roles: input.roles,
            contract: input.contract,
        })?;
        ServiceTokenIssued::of(issued, code.as_str())
    }
}
