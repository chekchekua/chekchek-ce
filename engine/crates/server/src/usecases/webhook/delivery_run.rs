//! `webhook.delivery.run {service}` → `{service}`: the events of a service whose delivery failed or
//! stopped are sent again at once, not after the pause. The sender (`crate::webhooks::delivery`) sees
//! the write and sends within seconds; the method does not wait for it. For a person only.

use engine::Error;
use engine::ext::service::{Service, ServiceCode, WebhookChange};
use schemars::JsonSchema;
use serde::Serialize;

use crate::usecases::{Ctx, ServerUseCase};

engine::input! {
    pub struct WebhookDeliveryRunInput {
        service: ["trim", "required", "string"],
    }
}

/// The service whose delivery began again.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "WebhookDelivery")]
pub struct WebhookDeliveryRunOutput {
    pub service: Service,
}

#[derive(Default)]
pub struct WebhookDeliveryRun;

impl ServerUseCase for WebhookDeliveryRun {
    const NAME: &'static str = "webhook.delivery.run";
    const EFFECT: engine::usecase::Effect = engine::usecase::Effect::Access;
    const ACCESS: crate::usecases::ServerAccess = crate::usecases::ServerAccess::Base(
        engine::usecase::Access::special(&engine::access::ADMIN_USERS),
    );
    const DESCRIPTION: &'static str = "Спробувати доставити події сервісу знову";
    const DETAILS: &'static str = "Знімає паузу після невдалої спроби чи зупинку. Події йдуть за кілька секунд, з першої непідтвердженої; якщо стрічка їх уже не має, сервіс дістане `RESYNC`. Чим скінчилася спроба, показує `ext.service.list`.";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const APP_MODE_ONLY: bool = false;
    const AGENT: engine::usecase::AgentPolicy = engine::usecase::AgentPolicy::Never;
    const SINCE: &'static str = engine::usecase::API_NEXT;
    const ERRORS: &'static [engine::usecase::ErrorCode] = &[
        engine::usecase::ErrorCode::Business,
        engine::usecase::ErrorCode::NotFound,
    ];
    type Input = WebhookDeliveryRunInput;
    const RECEIPT: Option<crate::usecases::ServerReceipt> =
        Some(crate::usecases::ServerReceipt::Record);
    type Output = WebhookDeliveryRunOutput;

    fn result_schema() -> Option<serde_json::Value> {
        engine::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: WebhookDeliveryRunInput,
        ctx: &mut Ctx<'_>,
    ) -> Result<WebhookDeliveryRunOutput, Error> {
        let code = ServiceCode::of_param("service", &input.service)?;
        let base = super::base_of(ctx)?;
        let service = super::change::<Self>(ctx, &base, &code, WebhookChange::Retry)?;
        Ok(WebhookDeliveryRunOutput { service })
    }
}
