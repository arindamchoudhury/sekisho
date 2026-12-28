//! Webhook endpoints, for admins: making, changing and testing them, and what
//! was sent to each. The URL is never answered back, and the secret only once.

use std::collections::HashMap;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_store::webhooks::{
    Delivery, EventType, LoggedAttempt, NewWebhook, SigningSecret, Webhook, WebhookFormat,
    WebhookPatch,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;

use super::keys::emails;
use super::{ApiError, ApiJson, Fields};
use crate::alerts::deliver::reachable;
use crate::app::AppState;
use crate::auth::Caller;

/// How many deliveries a page has without a `limit`, and at most.
const PAGE: i64 = 50;
const PAGE_MAX: i64 = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewWebhookBody {
    name: String,
    url: String,
    /// `standard` when left out.
    #[serde(default)]
    format: Option<String>,
    /// Empty is every type.
    #[serde(default)]
    events: Vec<String>,
    /// Null is the whole install.
    #[serde(default)]
    environment: Option<String>,
    #[serde(default)]
    include_person_names: bool,
    #[serde(default)]
    allow_private_network: bool,
}

/// What is left out stays as it is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookPatchBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    events: Option<Vec<String>>,
    #[serde(default)]
    include_person_names: Option<bool>,
    #[serde(default)]
    allow_private_network: Option<bool>,
    #[serde(default)]
    disabled: Option<bool>,
}

#[derive(Serialize)]
pub struct WebhookBody {
    id: Uuid,
    name: String,
    /// All that is shown of the URL.
    url_host: String,
    format: &'static str,
    events: Vec<&'static str>,
    environment: Option<String>,
    include_person_names: bool,
    allow_private_network: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    disabled_at: Option<OffsetDateTime>,
    disabled_reason: Option<&'static str>,
    /// Until when the secret before the last rotation signs too; null when it
    /// no longer does.
    #[serde(with = "time::serde::rfc3339::option")]
    previous_secret_until: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    /// The email of the admin who made it.
    created_by: Option<String>,
}

impl WebhookBody {
    fn new(webhook: Webhook, emails: &HashMap<Uuid, String>) -> Self {
        let now = OffsetDateTime::now_utc();
        Self {
            id: webhook.id,
            name: webhook.name,
            url_host: webhook.url_host,
            format: webhook.format.as_str(),
            events: webhook.events.iter().map(|e| e.as_str()).collect(),
            environment: webhook.environment.map(|e| e.name),
            include_person_names: webhook.include_person_names,
            allow_private_network: webhook.allow_private_network,
            disabled_at: webhook.disabled_at,
            disabled_reason: webhook.disabled_reason.map(|r| r.as_str()),
            previous_secret_until: webhook.previous_secret_until.filter(|until| *until > now),
            created_at: webhook.created_at,
            created_by: emails.get(&webhook.created_by).cloned(),
        }
    }
}

/// An endpoint with its new secret, which is never shown again.
#[derive(Serialize)]
pub struct WebhookWithSecretBody {
    #[serde(flatten)]
    webhook: WebhookBody,
    secret: String,
}

impl WebhookWithSecretBody {
    fn new(webhook: WebhookBody, secret: &SigningSecret) -> Self {
        Self {
            webhook,
            secret: secret.text().expose().to_owned(),
        }
    }
}

#[derive(Serialize)]
pub struct DeliveryBody {
    id: Uuid,
    /// What its receiver gets in the `webhook-id` header.
    webhook_id: Uuid,
    event_type: &'static str,
    #[serde(with = "time::serde::rfc3339")]
    occurred_at: OffsetDateTime,
    state: &'static str,
    attempts: i16,
    #[serde(with = "time::serde::rfc3339::option")]
    next_attempt_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    finished_at: Option<OffsetDateTime>,
    log: Vec<AttemptBody>,
}

#[derive(Serialize)]
pub struct AttemptBody {
    #[serde(with = "time::serde::rfc3339")]
    started_at: OffsetDateTime,
    status: Option<i16>,
    error: Option<String>,
    duration_ms: i64,
}

impl From<LoggedAttempt> for AttemptBody {
    fn from(attempt: LoggedAttempt) -> Self {
        Self {
            started_at: attempt.started_at,
            status: attempt.status,
            error: attempt.error,
            duration_ms: attempt.duration_ms,
        }
    }
}

impl From<Delivery> for DeliveryBody {
    fn from(delivery: Delivery) -> Self {
        Self {
            id: delivery.id,
            webhook_id: delivery.webhook_id,
            event_type: delivery.event_type.as_str(),
            occurred_at: delivery.occurred_at,
            state: delivery.state.as_str(),
            attempts: delivery.attempts,
            next_attempt_at: delivery.next_attempt_at,
            finished_at: delivery.finished_at,
            log: delivery.log.into_iter().map(AttemptBody::from).collect(),
        }
    }
}

/// The delivery that was queued.
#[derive(Serialize)]
pub struct QueuedBody {
    id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageQuery {
    limit: Option<i64>,
    /// A delivery's ID: only those made before it.
    before: Option<Uuid>,
}

fn id_of(text: &str) -> Result<Uuid, ApiError> {
    Uuid::parse_str(text).map_err(|_| ApiError::NotFound)
}

fn format_of(name: &str) -> Result<WebhookFormat, &'static str> {
    WebhookFormat::parse(name).ok_or("use standard, chat or teams")
}

/// The types, each once.
fn events_of(names: &[String]) -> Result<Vec<EventType>, String> {
    let mut events = Vec::new();
    for name in names {
        let Some(event) = EventType::choice(name) else {
            let known = EventType::CHOICES.map(EventType::as_str).join(", ");
            return Err(format!("has an unknown event type; use any of {known}"));
        };
        if !events.contains(&event) {
            events.push(event);
        }
    }
    Ok(events)
}

/// What a URL must be before anyone asks where it leads. The errors never hold
/// any of it.
fn url_of(state: &AppState, text: &str) -> Result<Url, String> {
    let url = Url::parse(text).map_err(|e| format!("not a URL: {e}"))?;
    match url.scheme() {
        "https" => {}
        "http" if state.catalog().allow_plain_http => {}
        _ => return Err("must begin with https://".to_owned()),
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err("must have a host".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("must not have a user name or a password".to_owned());
    }
    if url.fragment().is_some() {
        return Err("must not have a part after #".to_owned());
    }
    Ok(url)
}

/// Checks where `url` leads now; what is wrong is `field`'s fault.
async fn check_reachable(
    state: &AppState,
    field: &str,
    url: &Url,
    allow_private: bool,
) -> Result<(), ApiError> {
    let own = &state.auth().connections.own;
    let mut fields = Fields::default();
    fields.check(field, reachable(url, allow_private, own).await);
    fields.finish()
}

pub async fn create(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    ApiJson(body): ApiJson<NewWebhookBody>,
) -> Result<(StatusCode, Json<WebhookWithSecretBody>), ApiError> {
    let mut fields = Fields::default();
    let url = fields.check("url", url_of(&state, &body.url));
    let format = match &body.format {
        Some(name) => fields.check("format", format_of(name)),
        None => Some(WebhookFormat::default()),
    };
    let events = fields.check("events", events_of(&body.events));
    let environment = match &body.environment {
        Some(name) => fields.check("environment", EnvName::parse(name)).map(Some),
        None => Some(None),
    };
    let (Some(url), Some(format), Some(events), Some(environment)) =
        (url, format, events, environment)
    else {
        return Err(fields.fail());
    };
    check_reachable(&state, "url", &url, body.allow_private_network).await?;
    let new = NewWebhook {
        name: body.name,
        url,
        format,
        events,
        environment,
        include_person_names: body.include_person_names,
        allow_private_network: body.allow_private_network,
    };
    let me = caller.user.id;
    let (webhook, secret) = state
        .store()
        .create_webhook(state.secret_box(), new, me, &ctx)
        .await?;
    let emails = HashMap::from([(me, caller.user.email)]);
    let webhook = WebhookBody::new(webhook, &emails);
    let body = WebhookWithSecretBody::new(webhook, &secret);
    Ok((StatusCode::CREATED, Json(body)))
}

pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<WebhookBody>>, ApiError> {
    let webhooks = state.store().list_webhooks().await?;
    let emails = emails(&state).await?;
    let body = webhooks.into_iter().map(|w| WebhookBody::new(w, &emails));
    Ok(Json(body.collect()))
}

pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<WebhookBody>, ApiError> {
    let webhook = state.store().webhook(id_of(&id)?).await?;
    Ok(Json(WebhookBody::new(webhook, &emails(&state).await?)))
}

pub async fn update(
    State(state): State<AppState>,
    ctx: AuditContext,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<WebhookPatchBody>,
) -> Result<Json<WebhookBody>, ApiError> {
    let id = id_of(&id)?;
    let store = state.store();
    let mut fields = Fields::default();
    let patch = WebhookPatch {
        name: body.name,
        url: body
            .url
            .and_then(|url| fields.check("url", url_of(&state, &url))),
        format: body
            .format
            .and_then(|format| fields.check("format", format_of(&format))),
        events: body
            .events
            .and_then(|events| fields.check("events", events_of(&events))),
        include_person_names: body.include_person_names,
        allow_private_network: body.allow_private_network,
        disabled: body.disabled,
    };
    fields.finish()?;
    if patch.url.is_some() || patch.allow_private_network.is_some() {
        let allow_private = match patch.allow_private_network {
            Some(allow) => allow,
            None => store.webhook(id).await?.allow_private_network,
        };
        let (field, url) = match &patch.url {
            Some(url) => ("url", url.clone()),
            None => (
                "allow_private_network",
                store.webhook_url(state.secret_box(), id).await?,
            ),
        };
        check_reachable(&state, field, &url, allow_private).await?;
    }
    let webhook = store
        .update_webhook(state.secret_box(), id, patch, &ctx)
        .await?;
    Ok(Json(WebhookBody::new(webhook, &emails(&state).await?)))
}

pub async fn delete(
    State(state): State<AppState>,
    ctx: AuditContext,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state.store().delete_webhook(id_of(&id)?, &ctx).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A new secret. The old one signs too for 24 hours, so that the receiver can
/// be changed meanwhile.
pub async fn rotate_secret(
    State(state): State<AppState>,
    ctx: AuditContext,
    Path(id): Path<String>,
) -> Result<Json<WebhookWithSecretBody>, ApiError> {
    let (webhook, secret) = state
        .store()
        .rotate_webhook_secret(state.secret_box(), id_of(&id)?, &ctx)
        .await?;
    let webhook = WebhookBody::new(webhook, &emails(&state).await?);
    Ok(Json(WebhookWithSecretBody::new(webhook, &secret)))
}

/// Queues a test event for this endpoint alone, whatever types it gets.
pub async fn test(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<QueuedBody>), ApiError> {
    let id = state.store().enqueue_test(id_of(&id)?).await?;
    Ok((StatusCode::ACCEPTED, Json(QueuedBody { id })))
}

pub async fn redeliver(
    State(state): State<AppState>,
    Path((id, delivery)): Path<(String, String)>,
) -> Result<(StatusCode, Json<QueuedBody>), ApiError> {
    let (webhook, id) = (id_of(&id)?, id_of(&delivery)?);
    state.store().redeliver(webhook, id).await?;
    Ok((StatusCode::ACCEPTED, Json(QueuedBody { id })))
}

/// The delivery log, newest first.
pub async fn deliveries(
    State(state): State<AppState>,
    Path(id): Path<String>,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Json<Vec<DeliveryBody>>, ApiError> {
    let id = id_of(&id)?;
    let Query(page) = query.map_err(|e| ApiError::BadRequest(e.body_text()))?;
    let limit = page.limit.unwrap_or(PAGE);
    if !(1..=PAGE_MAX).contains(&limit) {
        let mut fields = Fields::default();
        fields.push("limit", format!("must be from 1 to {PAGE_MAX}"));
        return Err(fields.fail());
    }
    let deliveries = state
        .store()
        .webhook_deliveries(id, page.before, limit)
        .await?;
    Ok(Json(
        deliveries.into_iter().map(DeliveryBody::from).collect(),
    ))
}
