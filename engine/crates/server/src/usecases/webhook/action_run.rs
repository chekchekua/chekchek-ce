//! `webhook.action.run {service, action, doc}` → `{message?, patch?, draft?}`: the user pressed a
//! button of a service on the form of a document. The program sends the document as it is on the
//! form to the service, waits up to 10 seconds and returns the answer to the form.
//!
//! * **Nothing is written.** The form applies the values and the user saves the document the usual
//!   way (`doc.save`), with every check of it; an answer that is wrong for the document is refused
//!   there like a value typed by hand.
//! * **Only on input.** The method is the only caller of the door for a document, runs after the
//!   connection is given back, and the door refuses a call from a transaction: a posting or the
//!   closing never waits for a service.
//! * The caller must be able to edit documents of the type; the effect `EXTERNAL` keeps every token
//!   out (an AI agent, another service).

use engine::Error;
use engine::ext::defs::TargetKind;
use engine::ext::service::ServiceCode;
use engine::usecase::{DocInput, InputCtx, Validate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::usecases::{Ctx, ServerUseCase};
use crate::webhooks::door::Failure;

/// The longest message of a service.
const MAX_MESSAGE: usize = 1_000;

/// `{service, action, doc}`.
pub struct ActionRunInput {
    service: String,
    action: String,
    doc: DocInput,
}

fn extra() -> Value {
    json!({
        "service": ["required", "trim", "string"],
        "action": ["required", "trim", "string"],
    })
}

impl Validate for ActionRunInput {
    fn validate(data: Value, ctx: &InputCtx<'_>) -> Result<Self, Error> {
        let doc = DocInput::validate_with(data, ctx, &extra())?;
        let text = |key: &str| {
            doc.params
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| Error::field(key, "Не заповнено обов'язкове поле"))
        };
        Ok(ActionRunInput {
            service: text("service")?,
            action: text("action")?,
            doc,
        })
    }

    fn schema() -> Value {
        let mut schema = DocInput::schema();
        if let (Some(m), Value::Object(extra)) = (schema.as_object_mut(), extra()) {
            m.extend(extra);
        }
        schema
    }
}

/// The values of a document an answer changes: the fields of the header, and whole table parts.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[schemars(rename = "WebhookPatch")]
pub struct Patch {
    /// The new values by the name of a field; `null` clears one.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub header: Map<String, Value>,
    /// The new rows by the name of a table part, in place of the rows of the form.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub tables: std::collections::BTreeMap<String, Vec<Map<String, Value>>>,
}

/// A document the service proposes to create: the form opens it, not saved.
#[derive(Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(rename = "WebhookDraft")]
pub struct Draft {
    /// The code of the document type.
    #[serde(rename = "type")]
    pub doc_type: String,
    #[serde(flatten)]
    pub values: DraftValues,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
#[schemars(rename = "WebhookDraftValues")]
pub struct DraftValues {
    pub header: Map<String, Value>,
    pub tables: std::collections::BTreeMap<String, Vec<Map<String, Value>>>,
}

/// The answer of a service to a button; all its parts are optional.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[schemars(rename = "WebhookAnswer")]
pub struct Answer {
    /// A text for the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The values for the document on the form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<Patch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<Draft>,
}

#[derive(Default)]
pub struct WebhookActionRun;

impl ServerUseCase for WebhookActionRun {
    const NAME: &'static str = "webhook.action.run";
    const EFFECT: engine::usecase::Effect = engine::usecase::Effect::External;
    const ACCESS: crate::usecases::ServerAccess = crate::usecases::ServerAccess::Base(
        engine::usecase::Access::document(
            engine::access::DocAction::Edit,
            engine::usecase::Target::Body("doc"),
        )
        .rule(engine::usecase::Rule::New("doc")),
    );
    const DESCRIPTION: &'static str = "Виконати дію сервісу над документом форми";
    const DETAILS: &'static str = "Нічого не записується. Програма надсилає документ сервісу й чекає до 10 с. Відповідь — значення для форми, повідомлення або чернетка; зберігає документ користувач (`doc.save`) зі звичайними перевірками.";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const APP_MODE_ONLY: bool = false;
    const SINCE: &'static str = engine::usecase::API_NEXT;
    const ERRORS: &'static [engine::usecase::ErrorCode] = &[
        engine::usecase::ErrorCode::Business,
        engine::usecase::ErrorCode::NotFound,
    ];
    type Input = ActionRunInput;
    const RECEIPT: Option<crate::usecases::ServerReceipt> =
        Some(crate::usecases::ServerReceipt::Record);
    type Output = Answer;

    fn result_schema() -> Option<serde_json::Value> {
        engine::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: ActionRunInput, ctx: &mut Ctx<'_>) -> Result<Answer, Error> {
        Error::check(input.doc.pending_errors().to_vec())?;
        let doc = &input.doc.doc;
        let code = ServiceCode::of_param("service", &input.service)?;
        let base = super::base_of(ctx)?;
        let app = ctx.app();
        let (service, sealed) = ctx.with_base_read(&base, |conn| {
            let read = engine::ReadCtx::new(app, conn);
            let service = read.ext_service(code.as_str())?;
            let declared = read
                .ext_definition(code.as_str(), TargetKind::Document, &doc.doc_type)?
                .is_some_and(|d| d.declaration.actions.iter().any(|a| a.code == input.action));
            if !declared {
                return Err(Error::field(
                    "action",
                    format!(
                        "Сервіс «{}» не має дії «{}» для цього документа",
                        service.user.name, input.action
                    ),
                ));
            }
            Ok((service, read.service_webhook_secret(code.as_str())?))
        })?;

        let super::Way { url, secret } = super::way_to(ctx, &base, &service, sealed.as_deref())?;
        let name = service.user.name;
        let webhooks = &ctx.services().webhooks;
        let actor = ctx.actor();
        let body = serde_json::to_vec(&json!({
            "kind": "ACTION",
            "service": code.as_str(),
            "action": input.action,
            "user": {"id": actor.user_id, "name": actor.user_name},
            "doc": doc,
        }))?;

        let turn = webhooks.turn()?;
        let (door, now) = (webhooks.door(), ctx.services().now());
        ctx.deferred = Some(Box::new(move || {
            let _turn = turn;
            let answer = door
                .post(&url, &secret, now, &body)?
                .and_then(|bytes| read_answer(&bytes))
                .map_err(|Failure(why)| {
                    Error::business(format!("Сервіс «{name}»: {why}. Документ не змінено"))
                })?;
            Ok(serde_json::to_value(answer)?)
        }));
        Ok(Answer::default())
    }
}

/// The answer in `bytes`: an empty body is an answer without parts.
fn read_answer(bytes: &[u8]) -> Result<Answer, Failure> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Answer::default());
    }
    let wrong = |e: serde_json::Error| Failure(format!("відповідь не за контрактом ({e})"));
    // An object first: serde would read an array as the fields of the answer in their order.
    let object: serde_json::Map<String, Value> = serde_json::from_slice(bytes).map_err(wrong)?;
    let answer: Answer = serde_json::from_value(Value::Object(object)).map_err(wrong)?;
    if let Some(m) = &answer.message
        && m.chars().count() > MAX_MESSAGE
    {
        return Err(Failure(format!(
            "повідомлення довше за {MAX_MESSAGE} символів"
        )));
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_values_a_message_or_a_draft_and_nothing_else() {
        assert_eq!(read_answer(b" \n").unwrap(), Answer::default());
        let full = json!({
            "message": "Готово",
            "patch": {"header": {"ext.crm.stage": "WON"}, "tables": {"goods": [{"qty": "1"}]}},
            "draft": {"type": "customer_order", "header": {}, "tables": {}},
        });
        let read = read_answer(full.to_string().as_bytes()).unwrap();
        assert_eq!(serde_json::to_value(read).unwrap(), full);
        for wrong in [
            "<html>",
            "[]",
            r#"{"entries": []}"#,
            r#"{"patch": {"status": "POSTED"}}"#,
            r#"{"patch": {"header": []}}"#,
            r#"{"draft": {}}"#,
        ] {
            assert!(read_answer(wrong.as_bytes()).is_err(), "{wrong}");
        }
        let long = json!({"message": "я".repeat(1_001)}).to_string();
        assert!(read_answer(long.as_bytes()).is_err());
    }
}
