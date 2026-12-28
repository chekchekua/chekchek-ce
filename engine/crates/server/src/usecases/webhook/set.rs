//! `webhook.set {service, url?}` → `{service, secret?}`: an administrator gives a service the
//! address the program calls. The first address comes with the secret that signs the requests, shown
//! once; another address keeps the secret, so a service that moves goes on working. Without `url`
//! the address and the secret are removed. Neither a service nor an AI agent may call it: an
//! address is where the program sends data of the company.

use engine::Error;
use engine::ext::service::{Service, ServiceCode, WebhookChange};
use engine::usecase::Secret;
use schemars::JsonSchema;
use serde::Serialize;

use crate::usecases::{Ctx, ServerUseCase};
use crate::webhooks::address::ServiceUrl;
use crate::webhooks::seal::new_secret;

engine::input! {
    pub struct WebhookSetInput {
        service: ["trim", "required", "string"],
        url: ["trim", "string"],
    }
}

/// The service and, when a secret was made, the secret.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "WebhookSettings")]
pub struct WebhookSetOutput {
    /// Shown only in this answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<Secret<String>>,
    pub service: Service,
}

#[derive(Default)]
pub struct WebhookSet;

impl ServerUseCase for WebhookSet {
    const NAME: &'static str = "webhook.set";
    const EFFECT: engine::usecase::Effect = engine::usecase::Effect::Access;
    const ACCESS: crate::usecases::ServerAccess = crate::usecases::ServerAccess::Base(
        engine::usecase::Access::special(&engine::access::ADMIN_USERS),
    );
    const DESCRIPTION: &'static str = "Задати адресу для повідомлень сервісу";
    const DETAILS: &'static str = "Разом з першою адресою відповідь містить секрет підпису (`secret`), його показано один раз. Нова адреса секрету не змінює: його замінює `webhook.secret.create`. Адреса — лише `https` і лише в інтернеті: адреси локальної мережі не приймаються, перенаправлення не виконуються. Без `url` адресу й секрет прибрано, програма нічого не надсилає.";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const APP_MODE_ONLY: bool = false;
    const AGENT: engine::usecase::AgentPolicy = engine::usecase::AgentPolicy::Never;
    const SINCE: &'static str = engine::usecase::API_NEXT;
    type Input = WebhookSetInput;
    const RECEIPT: Option<crate::usecases::ServerReceipt> =
        Some(crate::usecases::ServerReceipt::Credential);
    type Output = WebhookSetOutput;

    fn result_schema() -> Option<serde_json::Value> {
        engine::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: WebhookSetInput,
        ctx: &mut Ctx<'_>,
    ) -> Result<WebhookSetOutput, Error> {
        let code = ServiceCode::of_param("service", &input.service)?;
        let url = match input.url.as_deref() {
            None | Some("") => None,
            Some(text) => Some(ServiceUrl::parse(text).map_err(|why| Error::field("url", why))?),
        };
        let base = super::base_of(ctx)?;
        let Some(url) = url else {
            let service = super::change::<Self>(ctx, &base, &code, WebhookChange::Remove)?;
            return Ok(WebhookSetOutput {
                secret: None,
                service,
            });
        };

        let app = ctx.app();
        let stored = ctx.with_base_read(&base, |conn| {
            let read = engine::ReadCtx::new(app, conn);
            read.ext_service(code.as_str())?;
            read.service_webhook_secret(code.as_str())
        })?;
        let sealer = ctx.services().webhooks.sealer();
        // The secret of a copied or moved database does not open here: a new one is needed.
        let keeps = match stored {
            Some(sealed) => sealer.open(&base, code.as_str(), &sealed)?.is_some(),
            None => false,
        };
        let secret = (!keeps).then(new_secret).transpose()?;
        let sealed = secret
            .as_deref()
            .map(|s| sealer.seal(&base, code.as_str(), s))
            .transpose()?;

        let address = WebhookChange::Address {
            url: url.as_str(),
            secret: sealed.as_deref(),
        };
        let service = super::change::<Self>(ctx, &base, &code, address)?;
        Ok(WebhookSetOutput {
            secret: secret.map(Secret::new),
            service,
        })
    }
}
