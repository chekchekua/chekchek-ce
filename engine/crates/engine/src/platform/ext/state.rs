//! What an administrator sees of a service (`ext.service.list`): its key, its roles and how the
//! events reach it. Everything is computed from what is stored already: the token, the roles of the
//! user of the service, its consumer of the event log ([`consumers`]) and its webhook.

use schemars::JsonSchema;
use serde::Serialize;

use super::service::Service;
use crate::CodeEnum;
use crate::ctx::ReadCtx;
use crate::error::Result;
use crate::platform::access::store;
use crate::platform::events::{Consumer, ConsumerState, consumers, log};

/// How the events reach a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, CodeEnum)]
pub enum DeliveryState {
    /// The service is disabled: it gets nothing and its key does not work.
    #[value(code = "OFF", label = "Вимкнено")]
    Off,
    /// It has no address and has never asked for the events.
    #[value(code = "IDLE", label = "Подій не отримує")]
    Idle,
    /// It has no address and reads the events itself (`events.since`).
    #[value(code = "PULL", label = "Забирає сам")]
    Pull,
    /// The program sends the events to its address.
    #[value(code = "SENDING", label = "Доходять")]
    Sending,
    /// The last attempt failed, the next one is at `nextAttemptAt`.
    #[value(code = "RETRYING", label = "Чекає повтору")]
    Retrying,
    /// The attempts stopped: an administrator starts them again (`webhook.delivery.run`).
    #[value(code = "STOPPED", label = "Зупинено")]
    Stopped,
}

crate::labelled_codes!(DeliveryState, "ServiceDeliveryState");

/// The live key of a service, without the key itself.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ExtServiceKey")]
pub struct ServiceKey {
    /// The last 4 characters of the key: to recognise it.
    pub hint: String,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
}

/// A role of a service.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "ExtServiceRole")]
pub struct ServiceRole {
    pub code: String,
    pub name: String,
}

/// The delivery of the events to a service.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ExtServiceDelivery")]
pub struct Delivery {
    pub state: DeliveryState,
    /// The events after the last confirmed one; none if the service must read everything again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<i64>,
    /// The service is owed `RESYNC`: it has no place in the log or its place is gone.
    pub resync: bool,
    /// When the service last took events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_confirmed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_attempt_at: Option<String>,
    /// Why the last attempt failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// A service as an administrator sees it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ExtServiceView")]
pub struct ServiceView {
    #[serde(flatten)]
    pub service: Service,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<ServiceKey>,
    pub roles: Vec<ServiceRole>,
    pub delivery: Delivery,
}

impl ReadCtx<'_> {
    /// The registered services with their state, by code.
    pub fn service_views(&self) -> Result<Vec<ServiceView>> {
        let roles = store::roles(self.conn())?;
        let mut out = Vec::new();
        for service in self.services()? {
            let user = &service.user.id;
            let key = self.agent_tokens(Some(user), false)?.into_iter().next();
            let given = store::user_roles(self.conn(), user)?;
            out.push(ServiceView {
                key: key.map(|t| ServiceKey {
                    hint: t.token_hint,
                    created_at: t.created_at,
                    last_used_at: t.last_used_at,
                }),
                roles: given
                    .iter()
                    .filter_map(|id| roles.iter().find(|r| r.id == *id))
                    .map(|r| ServiceRole {
                        code: r.code.clone(),
                        name: r.name.clone(),
                    })
                    .collect(),
                delivery: self.delivery_of(&service)?,
                service,
            });
        }
        Ok(out)
    }

    fn delivery_of(&self, service: &Service) -> Result<Delivery> {
        let consumer = consumers::find(self.conn(), &service.code)?
            // Somebody else may have taken the code for a reader of their own.
            .filter(|c| c.user == Some(service.user.id));
        let state = state_of(service, consumer.as_ref());
        let Some(consumer) = consumer else {
            return Ok(Delivery {
                state,
                waiting: None,
                resync: false,
                last_confirmed_at: None,
                next_attempt_at: None,
                last_error: None,
            });
        };

        let place = self.place_in_log(&consumer)?;
        Ok(Delivery {
            state,
            waiting: place,
            resync: place.is_none(),
            last_confirmed_at: consumers::confirmed_at(self.conn(), &consumer.code)?,
            next_attempt_at: consumer
                .retry_at
                .filter(|_| state == DeliveryState::Retrying),
            last_error: consumer.last_error,
        })
    }

    /// How many events are after the place of the consumer; `None` if the log cannot go on from it.
    fn place_in_log(&self, consumer: &Consumer) -> Result<Option<i64>> {
        let Some(place) = &consumer.position else {
            return Ok(None);
        };
        let end = log::end(self.conn())?;
        let known = consumer.state == ConsumerState::Active
            && place.generation() == end.generation()
            && place.seq() <= end.seq()
            && place.seq() >= log::purged(self.conn())?;
        Ok(known.then(|| end.seq() - place.seq()))
    }
}

fn state_of(service: &Service, consumer: Option<&Consumer>) -> DeliveryState {
    if service.user.disabled {
        return DeliveryState::Off;
    }
    match &service.webhook {
        None if consumer.is_none() => DeliveryState::Idle,
        None => DeliveryState::Pull,
        Some(hook) if hook.stopped_at.is_some() => DeliveryState::Stopped,
        Some(hook) if hook.failing_since.is_some() => DeliveryState::Retrying,
        Some(_) => DeliveryState::Sending,
    }
}
