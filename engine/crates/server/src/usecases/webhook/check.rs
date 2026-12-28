//! `webhook.check {service}` → `{accepted, message}`: a signed trial message `{"kind": "CHECK"}` to
//! the address of a service, through the same door as every other request, and how it ended, in words.
//! A refusal is a result, not an error of the method. The message has no data of the books, and
//! neither the log of events nor the state of the delivery changes. For a person only.

use engine::Error;
use engine::ext::service::ServiceCode;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::usecases::{Ctx, ServerUseCase};
use crate::webhooks::door::Failure;

/// The longest text of a service that is shown.
const MAX_TEXT: usize = 300;

engine::input! {
    pub struct WebhookCheckInput {
        service: ["trim", "required", "string"],
    }
}

/// How a trial message ended.
#[derive(Debug, Default, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebhookCheckOutput {
    /// The service answered 2xx.
    pub accepted: bool,
    /// What happened, for the administrator.
    pub message: String,
}

#[derive(Default)]
pub struct WebhookCheck;

impl ServerUseCase for WebhookCheck {
    const NAME: &'static str = "webhook.check";
    const EFFECT: engine::usecase::Effect = engine::usecase::Effect::External;
    const ACCESS: crate::usecases::ServerAccess = crate::usecases::ServerAccess::Base(
        engine::usecase::Access::special(&engine::access::ADMIN_USERS),
    );
    const DESCRIPTION: &'static str = "Надіслати сервісу пробне повідомлення";
    const DETAILS: &'static str = "Повідомлення `{kind: CHECK, service}` підписане, як усі, і не містить даних обліку. Відмова сервісу — результат (`accepted: false` і причина словами), а не помилка. Стрічка подій і стан доставки не змінюються.";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const APP_MODE_ONLY: bool = false;
    const AGENT: engine::usecase::AgentPolicy = engine::usecase::AgentPolicy::Never;
    const SINCE: &'static str = engine::usecase::API_NEXT;
    const ERRORS: &'static [engine::usecase::ErrorCode] = &[
        engine::usecase::ErrorCode::Business,
        engine::usecase::ErrorCode::NotFound,
    ];
    type Input = WebhookCheckInput;
    const RECEIPT: Option<crate::usecases::ServerReceipt> =
        Some(crate::usecases::ServerReceipt::Record);
    type Output = WebhookCheckOutput;

    fn result_schema() -> Option<serde_json::Value> {
        engine::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: WebhookCheckInput,
        ctx: &mut Ctx<'_>,
    ) -> Result<WebhookCheckOutput, Error> {
        let code = ServiceCode::of_param("service", &input.service)?;
        let base = super::base_of(ctx)?;
        let app = ctx.app();
        let (service, sealed) = ctx.with_base_read(&base, |conn| {
            let read = engine::ReadCtx::new(app, conn);
            Ok((
                read.ext_service(code.as_str())?,
                read.service_webhook_secret(code.as_str())?,
            ))
        })?;
        let super::Way { url, secret } = super::way_to(ctx, &base, &service, sealed.as_deref())?;
        let body = serde_json::to_vec(&json!({"kind": "CHECK", "service": code.as_str()}))?;

        let webhooks = &ctx.services().webhooks;
        let turn = webhooks.turn()?;
        let (door, now) = (webhooks.door(), ctx.services().now());
        ctx.deferred = Some(Box::new(move || {
            let _turn = turn;
            let answer = door.post(&url, &secret, now, &body)?;
            Ok(serde_json::to_value(outcome(answer))?)
        }));
        Ok(WebhookCheckOutput::default())
    }
}

/// What the administrator reads about the answer.
fn outcome(answer: Result<Vec<u8>, Failure>) -> WebhookCheckOutput {
    match answer {
        Ok(body) => WebhookCheckOutput {
            accepted: true,
            message: match text_of(&body) {
                Some(text) => format!("Сервіс прийняв повідомлення й відповів: «{text}»"),
                None => "Сервіс прийняв повідомлення".into(),
            },
        },
        Err(Failure(why)) => WebhookCheckOutput {
            accepted: false,
            message: format!("Сервіс не прийняв повідомлення: {why}"),
        },
    }
}

/// The text `message` of an answer. An answer to a trial message is free, so one without it is no
/// mistake.
fn text_of(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Said {
        message: String,
    }
    let said: Said = serde_json::from_slice(body).ok()?;
    let text = said.message.trim();
    let short = !text.is_empty() && text.chars().count() <= MAX_TEXT;
    short.then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_of_the_service_is_told_in_words() {
        let accepted = |body: &str| outcome(Ok(body.as_bytes().to_vec()));
        for silent in ["", "ok", "{}", r#"{"message": 1}"#, r#"{"message": " "}"#] {
            assert_eq!(accepted(silent).message, "Сервіс прийняв повідомлення");
        }
        let said = accepted(r#"{"message": "Угод: 17", "more": 1}"#);
        assert!(said.accepted && said.message.ends_with("«Угод: 17»"));
        let long = json!({"message": "я".repeat(MAX_TEXT + 1)}).to_string();
        assert_eq!(accepted(&long).message, "Сервіс прийняв повідомлення");

        let refused = outcome(Err(Failure("сервіс відповів 500".into())));
        assert!(!refused.accepted && refused.message.ends_with("сервіс відповів 500"));
    }
}
