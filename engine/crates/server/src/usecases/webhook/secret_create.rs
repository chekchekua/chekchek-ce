//! `webhook.secret.create {service}` → `{service, secret}`: another secret for the address a service
//! has, shown once. The one before it stops signing at once, so the service refuses the messages
//! until it gets the new one; they are sent again meanwhile. For a person only.

use engine::Error;
use engine::ext::service::{Service, ServiceCode, WebhookChange};
use engine::usecase::Secret;
use schemars::JsonSchema;
use serde::Serialize;

use crate::usecases::{Ctx, ServerUseCase};
use crate::webhooks::seal::new_secret;

engine::input! {
    pub struct WebhookSecretCreateInput {
        service: ["trim", "required", "string"],
    }
}

/// The service and its new secret.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "WebhookSecret")]
pub struct WebhookSecretCreateOutput {
    /// Shown only in this answer.
    pub secret: Secret<String>,
    pub service: Service,
}

#[derive(Default)]
pub struct WebhookSecretCreate;

impl ServerUseCase for WebhookSecretCreate {
    const NAME: &'static str = "webhook.secret.create";
    const EFFECT: engine::usecase::Effect = engine::usecase::Effect::Access;
    const ACCESS: crate::usecases::ServerAccess = crate::usecases::ServerAccess::Base(
        engine::usecase::Access::special(&engine::access::ADMIN_USERS),
    );
    const DESCRIPTION: &'static str = "Новий секрет підпису сервісу";
    const DETAILS: &'static str = "Секрет показано один раз; попередній одразу перестає діяти. Повідомлення, які сервіс відхилить, доки не дістане новий секрет, програма надішле знову.";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const APP_MODE_ONLY: bool = false;
    const AGENT: engine::usecase::AgentPolicy = engine::usecase::AgentPolicy::Never;
    const SINCE: &'static str = engine::usecase::API_NEXT;
    const ERRORS: &'static [engine::usecase::ErrorCode] = &[
        engine::usecase::ErrorCode::Business,
        engine::usecase::ErrorCode::NotFound,
    ];
    type Input = WebhookSecretCreateInput;
    const RECEIPT: Option<crate::usecases::ServerReceipt> =
        Some(crate::usecases::ServerReceipt::Credential);
    type Output = WebhookSecretCreateOutput;

    fn result_schema() -> Option<serde_json::Value> {
        engine::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: WebhookSecretCreateInput,
        ctx: &mut Ctx<'_>,
    ) -> Result<WebhookSecretCreateOutput, Error> {
        let code = ServiceCode::of_param("service", &input.service)?;
        let base = super::base_of(ctx)?;
        let secret = new_secret()?;
        let sealed = ctx
            .services()
            .webhooks
            .sealer()
            .seal(&base, code.as_str(), &secret)?;

        let service = super::change::<Self>(ctx, &base, &code, WebhookChange::Secret(&sealed))?;
        Ok(WebhookSecretCreateOutput {
            secret: Secret::new(secret),
            service,
        })
    }
}
