//! Webhooks (D362, D363): the endpoints alerts go to, the outbox they are
//! written to, and the queue and log of their deliveries. `sekisho-server`
//! sends them.
//!
//! [`enqueue`] writes an alert in the transaction of what it tells of, so one
//! exists exactly when the other does. A delivery is then claimed by leasing
//! its endpoint ([`Store::claim_delivery`]), sent with no transaction or
//! connection held, and settled ([`Store::finish_attempt`]). It is sent at
//! least once: what a crash leaves behind is sent again after the lease, with
//! the same ID.
//!
//! **Locks are taken in one order everywhere:** an environment, a budget or an
//! entry, then endpoints, then an outbox row, then deliveries.
//!
//! A URL and a secret are sealed as provider keys are. The types here that
//! hold one don't print it, and no error quotes it.

use std::collections::HashMap;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sekisho_core::audit::{AuditContext, AuditEvent, EnvRef, Target};
use sekisho_core::keys::random_bytes;
use sekisho_core::names::EnvName;
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use serde_json::{Value, json};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::{Duration, OffsetDateTime};
use url::Url;
use uuid::Uuid;

use crate::audit::change::{WebhookRecord, change_event};
use crate::audit::record;
use crate::error::{FieldError, bad_column, check, check_label};
use crate::{Result, Store, StoreError};

/// How often a delivery is tried, the first time included.
pub const MAX_ATTEMPTS: i16 = 8;

/// How long a claimed endpoint is one replica's: longer than an attempt takes.
pub const LEASE: Duration = Duration::seconds(60);

/// How long the secret before a rotation signs too.
pub const PREVIOUS_SECRET_SIGNS: Duration = Duration::hours(24);

/// What an alert tells of: a closed list, which receivers filter on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventType {
    BudgetThresholdCrossed,
    BudgetExhausted,
    EntryQuarantined,
    EntryQuarantineLifted,
    AuditWriteFailed,
    /// An admin's test of one endpoint, whatever types it gets.
    Test,
}

impl EventType {
    /// Those an endpoint can choose.
    pub const CHOICES: [Self; 5] = [
        Self::BudgetThresholdCrossed,
        Self::BudgetExhausted,
        Self::EntryQuarantined,
        Self::EntryQuarantineLifted,
        Self::AuditWriteFailed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BudgetThresholdCrossed => "budget.threshold_crossed",
            Self::BudgetExhausted => "budget.exhausted",
            Self::EntryQuarantined => "catalog.entry_quarantined",
            Self::EntryQuarantineLifted => "catalog.entry_quarantine_lifted",
            Self::AuditWriteFailed => "audit.write_failed",
            Self::Test => "webhook.test",
        }
    }

    /// The type an endpoint chose by its name; the test isn't one.
    pub fn choice(name: &str) -> Option<Self> {
        Self::CHOICES.into_iter().find(|t| t.as_str() == name)
    }

    fn stored(name: &str) -> Result<Self> {
        Self::choice(name)
            .or_else(|| (name == Self::Test.as_str()).then_some(Self::Test))
            .ok_or_else(|| bad_column("webhook event type", name))
    }
}

/// What the body looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WebhookFormat {
    /// The type, the time and the data, for a program.
    #[default]
    Standard,
    /// One line of text, for Slack, Mattermost, Google Chat and the like.
    Chat,
    /// One line in an Adaptive Card, for a Microsoft Teams flow.
    Teams,
}

impl WebhookFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Chat => "chat",
            Self::Teams => "teams",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Self::Standard, Self::Chat, Self::Teams]
            .into_iter()
            .find(|f| f.as_str() == name)
    }
}

/// Why an endpoint gets nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisabledReason {
    Admin,
    /// Its receiver answered 410.
    Gone,
}

impl DisabledReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Gone => "gone",
        }
    }
}

/// Where a delivery stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryState {
    /// It waits for its next attempt, or is being sent.
    Pending,
    /// A 2xx.
    Delivered,
    /// The last attempt failed, or the receiver answered 410.
    Failed,
    /// Its endpoint was disabled first.
    Cancelled,
}

impl DeliveryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    fn stored(name: &str) -> Result<Self> {
        [
            Self::Pending,
            Self::Delivered,
            Self::Failed,
            Self::Cancelled,
        ]
        .into_iter()
        .find(|s| s.as_str() == name)
        .ok_or_else(|| bad_column("webhook delivery state", name))
    }
}

/// What a webhook's messages are signed with, as Standard Webhooks writes it:
/// `whsec_` and the key's bytes in base64.
#[derive(Clone, PartialEq, Eq)]
pub struct SigningSecret(Vec<u8>);

const SECRET_PREFIX: &str = "whsec_";

impl SigningSecret {
    fn generate() -> Self {
        Self(random_bytes::<32>().to_vec())
    }

    pub fn parse(text: &str) -> Option<Self> {
        let key = STANDARD.decode(text.strip_prefix(SECRET_PREFIX)?).ok()?;
        (!key.is_empty()).then_some(Self(key))
    }

    pub fn text(&self) -> Secret {
        Secret::new(format!("{SECRET_PREFIX}{}", STANDARD.encode(&self.0)))
    }

    /// The bytes that sign, not their text.
    pub fn key(&self) -> &[u8] {
        &self.0
    }

    fn seal(&self, secret_box: &SecretBox) -> Vec<u8> {
        secret_box.seal(self.text().expose().as_bytes())
    }

    fn open(secret_box: &SecretBox, sealed: &[u8]) -> Option<Self> {
        let text = secret_box.open(sealed).ok()?;
        Self::parse(std::str::from_utf8(&text).ok()?)
    }
}

/// Shows nothing, not even the length.
impl fmt::Debug for SigningSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SigningSecret")
    }
}

/// An endpoint, without its URL and secrets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Webhook {
    pub id: Uuid,
    pub name: String,
    /// The URL's host, with the port when it names one.
    pub url_host: String,
    pub format: WebhookFormat,
    /// The types it gets; empty is every type.
    pub events: Vec<EventType>,
    /// The environment whose alerts it gets; `None` is the whole install.
    pub environment: Option<EnvRef>,
    pub include_person_names: bool,
    pub allow_private_network: bool,
    pub disabled_at: Option<OffsetDateTime>,
    pub disabled_reason: Option<DisabledReason>,
    /// Until when the secret before the last rotation signs too.
    pub previous_secret_until: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub created_by: Uuid,
}

impl Webhook {
    /// The record of a change to this endpoint.
    fn event(
        &self,
        ctx: &AuditContext,
        name: &'static str,
        before: Option<&Self>,
        after: Option<&Self>,
        now: OffsetDateTime,
    ) -> AuditEvent {
        let target = Target {
            kind: "webhook",
            id: Some(self.id.to_string()),
            name: Some(self.name.clone()),
        };
        let (before, after) = (
            before.map(WebhookRecord::from),
            after.map(WebhookRecord::from),
        );
        let event = change_event(ctx, name, target, before.as_ref(), after.as_ref(), now);
        match &self.environment {
            Some(environment) => event.with_environment(environment.clone()),
            None => event,
        }
    }

    pub(crate) fn deleted(&self, ctx: &AuditContext, now: OffsetDateTime) -> AuditEvent {
        self.event(ctx, "webhook.deleted", Some(self), None, now)
    }
}

/// An endpoint to make. The caller checked where its URL leads.
#[derive(Clone)]
pub struct NewWebhook {
    pub name: String,
    pub url: Url,
    pub format: WebhookFormat,
    pub events: Vec<EventType>,
    pub environment: Option<EnvName>,
    pub include_person_names: bool,
    pub allow_private_network: bool,
}

impl fmt::Debug for NewWebhook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewWebhook")
            .field("name", &self.name)
            .field("url_host", &url_host(&self.url))
            .finish_non_exhaustive()
    }
}

/// What to change of an endpoint. The caller checked where a new URL leads.
#[derive(Clone, Default)]
pub struct WebhookPatch {
    pub name: Option<String>,
    pub url: Option<Url>,
    pub format: Option<WebhookFormat>,
    pub events: Option<Vec<EventType>>,
    pub include_person_names: Option<bool>,
    pub allow_private_network: Option<bool>,
    pub disabled: Option<bool>,
}

impl fmt::Debug for WebhookPatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebhookPatch")
            .field("name", &self.name)
            .field("url_host", &self.url.as_ref().map(url_host))
            .field("disabled", &self.disabled)
            .finish_non_exhaustive()
    }
}

/// Something that happened, for the endpoints it concerns.
#[derive(Clone, Debug)]
pub struct Alert<'a> {
    pub event_type: EventType,
    /// IDs, names and numbers the records have too; never a person's name.
    pub data: Value,
    /// The person it is about. Only an endpoint that asks for names gets it.
    pub person_name: Option<String>,
    /// The environments it concerns. The whole install's endpoints get it
    /// too, and alone when there is none.
    pub environments: &'a [Uuid],
    pub occurred_at: OffsetDateTime,
}

/// What a delivery says, to be written in its endpoint's format.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub endpoint_name: String,
    pub format: WebhookFormat,
    pub include_person_names: bool,
    pub event_type: EventType,
    pub data: Value,
    pub person_name: Option<String>,
    pub occurred_at: OffsetDateTime,
}

/// A delivery that is this replica's to send, until `claimed_until`.
#[derive(Clone)]
pub struct Claim {
    pub endpoint: Uuid,
    pub delivery: Uuid,
    /// The same at every attempt, and for every endpoint.
    pub webhook_id: Uuid,
    /// Which attempt this is, from 1.
    pub attempt: i16,
    pub allow_private_network: bool,
    pub message: Message,
    claimed_until: OffsetDateTime,
    url_sealed: Vec<u8>,
    secret_sealed: Vec<u8>,
    /// While it signs too.
    previous_secret_sealed: Option<Vec<u8>>,
}

impl fmt::Debug for Claim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Claim")
            .field("endpoint", &self.endpoint)
            .field("delivery", &self.delivery)
            .field("webhook_id", &self.webhook_id)
            .field("attempt", &self.attempt)
            .finish_non_exhaustive()
    }
}

/// Where a claimed delivery goes, and what signs it.
#[derive(Clone)]
pub struct Destination {
    pub url: Url,
    /// The newest first.
    pub secrets: Vec<SigningSecret>,
}

impl fmt::Debug for Destination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Destination")
            .field("url_host", &url_host(&self.url))
            .finish_non_exhaustive()
    }
}

impl Claim {
    /// Opens the URL and the secrets. The error is for the delivery log.
    pub fn open(&self, secret_box: &SecretBox) -> Result<Destination, &'static str> {
        let url = open_url(secret_box, &self.url_sealed).ok_or(
            "the endpoint's URL can't be opened with SEKISHO_ENCRYPTION_KEY; give it again",
        )?;
        let open = |sealed: &Vec<u8>| SigningSecret::open(secret_box, sealed);
        let current = open(&self.secret_sealed).ok_or(
            "the endpoint's secret can't be opened with SEKISHO_ENCRYPTION_KEY; rotate it",
        )?;
        // One before the rotation that this asked for can't be opened either,
        // and mustn't keep the new one from signing.
        let previous = self.previous_secret_sealed.as_ref().and_then(open);
        let secrets = std::iter::once(current).chain(previous).collect();
        Ok(Destination { url, secrets })
    }
}

/// How one attempt went.
#[derive(Clone, Debug)]
pub struct Attempt {
    pub started_at: OffsetDateTime,
    pub duration: std::time::Duration,
    /// The answer's; `None` when none came.
    pub status: Option<u16>,
    /// Why no answer came. Never holds the URL.
    pub error: Option<String>,
    /// When to try again if this one failed; `None` is never.
    pub retry_at: Option<OffsetDateTime>,
}

/// A delivery and its attempts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub id: Uuid,
    pub webhook_id: Uuid,
    pub event_type: EventType,
    pub occurred_at: OffsetDateTime,
    pub state: DeliveryState,
    /// Since it was last asked for; `log` has those before too.
    pub attempts: i16,
    pub next_attempt_at: Option<OffsetDateTime>,
    pub finished_at: Option<OffsetDateTime>,
    /// Oldest first.
    pub log: Vec<LoggedAttempt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedAttempt {
    pub started_at: OffsetDateTime,
    pub status: Option<i16>,
    pub error: Option<String>,
    pub duration_ms: i64,
}

/// What people see of a URL.
fn url_host(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

fn open_url(secret_box: &SecretBox, sealed: &[u8]) -> Option<Url> {
    let text = secret_box.open(sealed).ok()?;
    Url::parse(std::str::from_utf8(&text).ok()?).ok()
}

/// Expands to the query of endpoints up to its filter.
macro_rules! select_webhooks {
    () => {
        "select w.id, w.name, w.url_host, w.format, w.events, w.environment_id, \
         e.name as environment, w.include_person_names, w.allow_private_network, \
         w.disabled_at, w.disabled_reason, w.previous_secret_until, w.created_at, w.created_by \
         from webhook_endpoints w left join environments e on e.id = w.environment_id"
    };
}

fn from_row(row: &PgRow) -> Result<Webhook> {
    let format: String = row.try_get("format")?;
    let events: Vec<String> = row.try_get("events")?;
    let environment = match row.try_get::<Option<Uuid>, _>("environment_id")? {
        Some(id) => Some(EnvRef {
            id,
            name: row.try_get("environment")?,
        }),
        None => None,
    };
    let reason: Option<String> = row.try_get("disabled_reason")?;
    let disabled_reason = match reason.as_deref() {
        None => None,
        Some("admin") => Some(DisabledReason::Admin),
        Some("gone") => Some(DisabledReason::Gone),
        Some(other) => return Err(bad_column("webhook disabled reason", other)),
    };
    Ok(Webhook {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        url_host: row.try_get("url_host")?,
        format: format_from(&format)?,
        events: events
            .iter()
            .map(|name| EventType::stored(name))
            .collect::<Result<_>>()?,
        environment,
        include_person_names: row.try_get("include_person_names")?,
        allow_private_network: row.try_get("allow_private_network")?,
        disabled_at: row.try_get("disabled_at")?,
        disabled_reason,
        previous_secret_until: row.try_get("previous_secret_until")?,
        created_at: row.try_get("created_at")?,
        created_by: row.try_get("created_by")?,
    })
}

fn format_from(name: &str) -> Result<WebhookFormat> {
    WebhookFormat::parse(name).ok_or_else(|| bad_column("webhook format", name))
}

fn names_of(events: &[EventType]) -> Vec<&'static str> {
    events.iter().map(|e| e.as_str()).collect()
}

/// The endpoint, on `conn`; NotFound when there is none.
async fn webhook_in(conn: &mut PgConnection, id: Uuid) -> Result<Webhook> {
    let row = sqlx::query(concat!(select_webhooks!(), " where w.id = $1"))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(StoreError::NotFound)?;
    from_row(&row)
}

/// The endpoint, locked for a change until the transaction ends.
async fn webhook_for_change(conn: &mut PgConnection, id: Uuid) -> Result<Webhook> {
    let row = sqlx::query(concat!(
        select_webhooks!(),
        " where w.id = $1 for update of w"
    ))
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(StoreError::NotFound)?;
    from_row(&row)
}

/// Locks the endpoint against being disabled or deleted, and refuses one that
/// is disabled.
async fn enabled(conn: &mut PgConnection, id: Uuid) -> Result<()> {
    let disabled: bool = sqlx::query_scalar(
        "select disabled_at is not null from webhook_endpoints where id = $1 for share",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or(StoreError::NotFound)?;
    if disabled {
        return Err(StoreError::Conflict(
            "the webhook is disabled; enable it first".into(),
        ));
    }
    Ok(())
}

/// Deletes the endpoints of an environment that is being deleted, and answers
/// them for its records. The caller has locked the environment and its budgets.
pub(crate) async fn delete_webhooks_of(
    conn: &mut PgConnection,
    environment: Uuid,
) -> Result<Vec<Webhook>> {
    let rows = sqlx::query(concat!(
        select_webhooks!(),
        " where w.environment_id = $1 order by w.id for update of w"
    ))
    .bind(environment)
    .fetch_all(&mut *conn)
    .await?;
    sqlx::query("delete from webhook_endpoints where environment_id = $1")
        .bind(environment)
        .execute(conn)
        .await?;
    rows.iter().map(from_row).collect()
}

/// Queues `alert` for every endpoint it concerns: enabled, of its environments
/// or the whole install, and choosing its type or none. Call it in the
/// transaction of what happened; with no such endpoint it writes nothing.
///
/// An endpoint being disabled or deleted at that moment is waited for and
/// looked at again, so it neither fails that transaction nor gets a delivery
/// left behind.
pub async fn enqueue(conn: &mut PgConnection, alert: &Alert<'_>) -> Result<()> {
    let endpoints: Vec<Uuid> = sqlx::query_scalar(
        "select id from webhook_endpoints \
         where disabled_at is null \
           and (events = '{}' or $1 = any(events)) \
           and (environment_id is null or environment_id = any($2)) \
         order by id for share",
    )
    .bind(alert.event_type.as_str())
    .bind(alert.environments)
    .fetch_all(&mut *conn)
    .await?;
    if endpoints.is_empty() {
        return Ok(());
    }
    queue(conn, alert, &endpoints).await?;
    Ok(())
}

/// Writes the outbox row and a delivery due now for each endpoint, which the
/// caller has locked. The deliveries' IDs, in the endpoints' order.
async fn queue(
    conn: &mut PgConnection,
    alert: &Alert<'_>,
    endpoints: &[Uuid],
) -> Result<Vec<Uuid>> {
    let message = Uuid::now_v7();
    sqlx::query(
        "insert into webhook_outbox (id, event_type, data, person_name, occurred_at) \
         values ($1, $2, $3::jsonb, $4, $5)",
    )
    .bind(message)
    .bind(alert.event_type.as_str())
    .bind(alert.data.to_string())
    .bind(&alert.person_name)
    .bind(alert.occurred_at)
    .execute(&mut *conn)
    .await?;
    let deliveries: Vec<Uuid> = endpoints.iter().map(|_| Uuid::now_v7()).collect();
    // Due by the database's clock, which the sender goes by too.
    sqlx::query(
        "insert into webhook_deliveries (id, endpoint_id, outbox_id, next_attempt_at) \
         select id, endpoint_id, $3, now() from unnest($1::uuid[], $2::uuid[]) \
         as t (id, endpoint_id)",
    )
    .bind(&deliveries)
    .bind(endpoints)
    .bind(message)
    .execute(conn)
    .await?;
    Ok(deliveries)
}

/// Ends every delivery to the endpoint that still waits, as it is disabled.
async fn cancel_pending(conn: &mut PgConnection, id: Uuid, now: OffsetDateTime) -> Result<()> {
    sqlx::query(
        "update webhook_deliveries \
         set state = 'cancelled', next_attempt_at = null, finished_at = $2 \
         where endpoint_id = $1 and state = 'pending'",
    )
    .bind(id)
    .bind(now)
    .execute(conn)
    .await?;
    Ok(())
}

impl Store {
    /// Makes an endpoint. The secret is answered here, once.
    ///
    /// Validation on `name` and `environment`.
    pub async fn create_webhook(
        &self,
        secret_box: &SecretBox,
        new: NewWebhook,
        created_by: Uuid,
        ctx: &AuditContext,
    ) -> Result<(Webhook, SigningSecret)> {
        let mut errors = Vec::new();
        check_label(&mut errors, "name", &new.name);
        check(errors)?;
        let secret = SigningSecret::generate();
        let mut tx = self.pool.begin().await?;
        let environment: Option<Uuid> = match &new.environment {
            Some(name) => {
                // Locked against deletion, which would miss this endpoint.
                let id =
                    sqlx::query_scalar("select id from environments where name = $1 for key share")
                        .bind(name.as_str())
                        .fetch_optional(&mut *tx)
                        .await?;
                let id = id.ok_or_else(|| {
                    let message = format!("no environment named {name}");
                    StoreError::Validation(vec![FieldError::new("environment", message)])
                })?;
                Some(id)
            }
            None => None,
        };
        let id: Uuid = sqlx::query_scalar(
            "insert into webhook_endpoints (name, url_sealed, url_host, secret_sealed, format, \
             events, environment_id, include_person_names, allow_private_network, created_by) \
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) returning id",
        )
        .bind(&new.name)
        .bind(secret_box.seal(new.url.as_str().as_bytes()))
        .bind(url_host(&new.url))
        .bind(secret.seal(secret_box))
        .bind(new.format.as_str())
        .bind(names_of(&new.events))
        .bind(environment)
        .bind(new.include_person_names)
        .bind(new.allow_private_network)
        .bind(created_by)
        .fetch_one(&mut *tx)
        .await?;
        let made = webhook_in(&mut tx, id).await?;
        let now = OffsetDateTime::now_utc();
        let event = made.event(ctx, "webhook.created", None, Some(&made), now);
        record(&mut tx, &event).await?;
        tx.commit().await?;
        Ok((made, secret))
    }

    /// Every endpoint, by name.
    pub async fn list_webhooks(&self) -> Result<Vec<Webhook>> {
        sqlx::query(concat!(select_webhooks!(), " order by w.name, w.id"))
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(from_row)
            .collect()
    }

    pub async fn webhook(&self, id: Uuid) -> Result<Webhook> {
        webhook_in(&mut *self.pool.acquire().await?, id).await
    }

    /// The endpoint's URL, to check it again when `allow_private_network`
    /// alone changes. Validation, for that field, when it can't be opened.
    pub async fn webhook_url(&self, secret_box: &SecretBox, id: Uuid) -> Result<Url> {
        let sealed: Vec<u8> =
            sqlx::query_scalar("select url_sealed from webhook_endpoints where id = $1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(StoreError::NotFound)?;
        open_url(secret_box, &sealed).ok_or_else(|| {
            let message = "the URL can't be opened with SEKISHO_ENCRYPTION_KEY; give `url` too";
            StoreError::Validation(vec![FieldError::new("allow_private_network", message)])
        })
    }

    /// Changes an endpoint. Its waiting deliveries go to a new URL; disabling
    /// it cancels them, and enabling it brings none back.
    pub async fn update_webhook(
        &self,
        secret_box: &SecretBox,
        id: Uuid,
        patch: WebhookPatch,
        ctx: &AuditContext,
    ) -> Result<Webhook> {
        if let Some(name) = &patch.name {
            let mut errors = Vec::new();
            check_label(&mut errors, "name", name);
            check(errors)?;
        }
        let now = OffsetDateTime::now_utc();
        let mut tx = self.pool.begin().await?;
        let before = webhook_for_change(&mut tx, id).await?;
        let mut after = before.clone();
        if let Some(name) = patch.name {
            after.name = name;
        }
        if let Some(format) = patch.format {
            after.format = format;
        }
        if let Some(events) = patch.events {
            after.events = events;
        }
        if let Some(include) = patch.include_person_names {
            after.include_person_names = include;
        }
        if let Some(allow) = patch.allow_private_network {
            after.allow_private_network = allow;
        }
        match patch.disabled {
            Some(true) if before.disabled_at.is_none() => {
                after.disabled_at = Some(now);
                after.disabled_reason = Some(DisabledReason::Admin);
                cancel_pending(&mut tx, id, now).await?;
            }
            Some(false) => {
                after.disabled_at = None;
                after.disabled_reason = None;
            }
            _ => {}
        }
        if let Some(url) = &patch.url {
            after.url_host = url_host(url);
            sqlx::query("update webhook_endpoints set url_sealed = $2 where id = $1")
                .bind(id)
                .bind(secret_box.seal(url.as_str().as_bytes()))
                .execute(&mut *tx)
                .await?;
        } else if after == before {
            return Ok(before);
        }
        sqlx::query(
            "update webhook_endpoints set name = $2, url_host = $3, format = $4, events = $5, \
             include_person_names = $6, allow_private_network = $7, disabled_at = $8, \
             disabled_reason = $9 where id = $1",
        )
        .bind(id)
        .bind(&after.name)
        .bind(&after.url_host)
        .bind(after.format.as_str())
        .bind(names_of(&after.events))
        .bind(after.include_person_names)
        .bind(after.allow_private_network)
        .bind(after.disabled_at)
        .bind(after.disabled_reason.map(DisabledReason::as_str))
        .execute(&mut *tx)
        .await?;
        let mut event = after.event(ctx, "webhook.updated", Some(&before), Some(&after), now);
        if patch.url.is_some() {
            // Whether it is another one isn't said: that would tell whoever
            // reads the audit something about a secret.
            event = event.with_details(json!({ "url_replaced": true }));
        }
        record(&mut tx, &event).await?;
        // Read back so that times carry the database's precision.
        let after = webhook_in(&mut tx, id).await?;
        tx.commit().await?;
        Ok(after)
    }

    /// Deletes an endpoint with its deliveries.
    pub async fn delete_webhook(&self, id: Uuid, ctx: &AuditContext) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let gone = webhook_for_change(&mut tx, id).await?;
        sqlx::query("delete from webhook_endpoints where id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        record(&mut tx, &gone.deleted(ctx, OffsetDateTime::now_utc())).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Gives the endpoint a new secret, answered here once. The one it
    /// replaces signs too for [`PREVIOUS_SECRET_SIGNS`]; one before that ends
    /// at once.
    pub async fn rotate_webhook_secret(
        &self,
        secret_box: &SecretBox,
        id: Uuid,
        ctx: &AuditContext,
    ) -> Result<(Webhook, SigningSecret)> {
        let now = OffsetDateTime::now_utc();
        let secret = SigningSecret::generate();
        let mut tx = self.pool.begin().await?;
        let before = webhook_for_change(&mut tx, id).await?;
        sqlx::query(
            "update webhook_endpoints set previous_secret_sealed = secret_sealed, \
             previous_secret_until = $3, secret_sealed = $2 where id = $1",
        )
        .bind(id)
        .bind(secret.seal(secret_box))
        .bind(now + PREVIOUS_SECRET_SIGNS)
        .execute(&mut *tx)
        .await?;
        let after = webhook_in(&mut tx, id).await?;
        let event = after
            .event(
                ctx,
                "webhook.secret_rotated",
                Some(&before),
                Some(&after),
                now,
            )
            .with_details(json!({ "secret_replaced": true }));
        record(&mut tx, &event).await?;
        tx.commit().await?;
        Ok((after, secret))
    }

    /// Queues the test event for this endpoint alone, whatever types it gets.
    /// The delivery's ID; Conflict for a disabled endpoint.
    pub async fn enqueue_test(&self, id: Uuid) -> Result<Uuid> {
        let mut tx = self.pool.begin().await?;
        enabled(&mut tx, id).await?;
        let alert = Alert {
            event_type: EventType::Test,
            data: json!({ "webhook_endpoint_id": id }),
            person_name: None,
            environments: &[],
            occurred_at: OffsetDateTime::now_utc(),
        };
        let deliveries = queue(&mut tx, &alert, &[id]).await?;
        tx.commit().await?;
        deliveries.first().copied().ok_or(StoreError::NotFound)
    }

    /// Sends a delivery again, from the first attempt and with the same
    /// `webhook-id`. Its log stays. Conflict for a disabled endpoint, NotFound
    /// for another endpoint's delivery.
    pub async fn redeliver(&self, endpoint: Uuid, delivery: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        enabled(&mut tx, endpoint).await?;
        // The deletion of old messages locks them first, then looks at their
        // deliveries: it either sees this one waiting or was here before.
        sqlx::query(
            "select 1 from webhook_outbox where id = \
             (select outbox_id from webhook_deliveries where id = $1) for share",
        )
        .bind(delivery)
        .execute(&mut *tx)
        .await?;
        let asked = sqlx::query(
            "update webhook_deliveries set state = 'pending', attempts = 0, \
             next_attempt_at = now(), finished_at = null \
             where id = $1 and endpoint_id = $2",
        )
        .bind(delivery)
        .bind(endpoint)
        .execute(&mut *tx)
        .await?;
        if asked.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        tx.commit().await?;
        Ok(())
    }

    /// The endpoint's deliveries with their attempts, newest first, at most
    /// `limit` and only those made before `before`.
    pub async fn webhook_deliveries(
        &self,
        endpoint: Uuid,
        before: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<Delivery>> {
        let mut conn = self.pool.acquire().await?;
        webhook_in(&mut conn, endpoint).await?;
        // The IDs are UUIDs of version 7, in the order they were made.
        let rows = sqlx::query(
            "select d.id, d.outbox_id, o.event_type, o.occurred_at, d.state, d.attempts, \
             d.next_attempt_at, d.finished_at \
             from webhook_deliveries d join webhook_outbox o on o.id = d.outbox_id \
             where d.endpoint_id = $1 and ($2::uuid is null or d.id < $2) \
             order by d.id desc limit $3",
        )
        .bind(endpoint)
        .bind(before)
        .bind(limit)
        .fetch_all(&mut *conn)
        .await?;
        let mut deliveries = Vec::with_capacity(rows.len());
        for row in &rows {
            let event_type: String = row.try_get("event_type")?;
            let state: String = row.try_get("state")?;
            deliveries.push(Delivery {
                id: row.try_get("id")?,
                webhook_id: row.try_get("outbox_id")?,
                event_type: EventType::stored(&event_type)?,
                occurred_at: row.try_get("occurred_at")?,
                state: DeliveryState::stored(&state)?,
                attempts: row.try_get("attempts")?,
                next_attempt_at: row.try_get("next_attempt_at")?,
                finished_at: row.try_get("finished_at")?,
                log: Vec::new(),
            });
        }
        let ids: Vec<Uuid> = deliveries.iter().map(|d| d.id).collect();
        let attempts = sqlx::query(
            "select delivery_id, started_at, status, error, duration_ms from webhook_attempts \
             where delivery_id = any($1) order by started_at, id",
        )
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await?;
        let mut logs: HashMap<Uuid, Vec<LoggedAttempt>> = HashMap::new();
        for row in &attempts {
            let attempt = LoggedAttempt {
                started_at: row.try_get("started_at")?,
                status: row.try_get("status")?,
                error: row.try_get("error")?,
                duration_ms: row.try_get("duration_ms")?,
            };
            let delivery = row.try_get("delivery_id")?;
            logs.entry(delivery).or_default().push(attempt);
        }
        for delivery in &mut deliveries {
            delivery.log = logs.remove(&delivery.id).unwrap_or_default();
        }
        Ok(deliveries)
    }

    /// Claims the oldest due delivery of the endpoint that waits longest, for
    /// [`LEASE`]: one delivery at a time goes to an endpoint, from one
    /// replica. `None` when nothing is due.
    ///
    /// One whose last attempt was sent and never heard of ends here as failed.
    pub async fn claim_delivery(&self, now: OffsetDateTime) -> Result<Option<Claim>> {
        loop {
            let mut tx = self.pool.begin().await?;
            let endpoint = sqlx::query(
                "update webhook_endpoints set claimed_until = $1 + $2 \
                 where id = (select w.id from webhook_endpoints w \
                     where w.disabled_at is null \
                       and (w.claimed_until is null or w.claimed_until <= $1) \
                       and exists (select from webhook_deliveries d \
                           where d.endpoint_id = w.id and d.state = 'pending' \
                             and d.next_attempt_at <= $1) \
                     order by (select min(d.next_attempt_at) from webhook_deliveries d \
                         where d.endpoint_id = w.id and d.state = 'pending'), w.id \
                     limit 1 for update skip locked) \
                 returning id, name, format, include_person_names, allow_private_network, \
                     claimed_until, url_sealed, secret_sealed, \
                     case when previous_secret_until > $1 then previous_secret_sealed end \
                         as previous_secret_sealed",
            )
            .bind(now)
            .bind(LEASE)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(endpoint) = endpoint else {
                return Ok(None);
            };
            let id: Uuid = endpoint.try_get("id")?;
            let delivery = sqlx::query(
                "select d.id, d.outbox_id, d.attempts, o.event_type, o.data::text as data, \
                 o.person_name, o.occurred_at \
                 from webhook_deliveries d join webhook_outbox o on o.id = d.outbox_id \
                 where d.endpoint_id = $1 and d.state = 'pending' and d.next_attempt_at <= $2 \
                 order by d.next_attempt_at, d.id limit 1 for update of d",
            )
            .bind(id)
            .bind(now)
            .fetch_optional(&mut *tx)
            .await?;
            // Another replica settled it since the endpoint was chosen.
            let Some(delivery) = delivery else {
                tx.rollback().await?;
                continue;
            };
            let delivery_id: Uuid = delivery.try_get("id")?;
            let made: i16 = delivery.try_get("attempts")?;
            if made >= MAX_ATTEMPTS {
                sqlx::query(
                    "update webhook_deliveries \
                     set state = 'failed', next_attempt_at = null, finished_at = $2 where id = $1",
                )
                .bind(delivery_id)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                release(&mut tx, id).await?;
                tx.commit().await?;
                tracing::warn!(
                    webhook = %id,
                    delivery = %delivery_id,
                    "a webhook delivery failed: its last attempt was cut off"
                );
                continue;
            }
            let attempt = made + 1;
            sqlx::query("update webhook_deliveries set attempts = $2 where id = $1")
                .bind(delivery_id)
                .bind(attempt)
                .execute(&mut *tx)
                .await?;
            let format: String = endpoint.try_get("format")?;
            let event_type: String = delivery.try_get("event_type")?;
            let data: String = delivery.try_get("data")?;
            let claim = Claim {
                endpoint: id,
                delivery: delivery_id,
                webhook_id: delivery.try_get("outbox_id")?,
                attempt,
                allow_private_network: endpoint.try_get("allow_private_network")?,
                message: Message {
                    endpoint_name: endpoint.try_get("name")?,
                    format: format_from(&format)?,
                    include_person_names: endpoint.try_get("include_person_names")?,
                    event_type: EventType::stored(&event_type)?,
                    data: serde_json::from_str(&data)
                        .map_err(|e| StoreError::Db(sqlx::Error::Decode(e.into())))?,
                    person_name: delivery.try_get("person_name")?,
                    occurred_at: delivery.try_get("occurred_at")?,
                },
                claimed_until: endpoint.try_get("claimed_until")?,
                url_sealed: endpoint.try_get("url_sealed")?,
                secret_sealed: endpoint.try_get("secret_sealed")?,
                previous_secret_sealed: endpoint.try_get("previous_secret_sealed")?,
            };
            tx.commit().await?;
            return Ok(Some(claim));
        }
    }

    /// Settles an attempt: gives the lease up, keeps the attempt in the log,
    /// and ends the delivery or sets its next attempt. The state it left the
    /// delivery in, or `None` when it changed none.
    ///
    /// When the lease is another's by now, that one's attempt decides and this
    /// writes nothing. A delivery that was cancelled or asked for again
    /// meanwhile stays as it is.
    pub async fn finish_attempt(
        &self,
        claim: &Claim,
        attempt: &Attempt,
        now: OffsetDateTime,
    ) -> Result<Option<DeliveryState>> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(concat!(
            select_webhooks!(),
            " where w.id = $1 and w.claimed_until = $2 for update of w"
        ))
        .bind(claim.endpoint)
        .bind(claim.claimed_until)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tracing::debug!(
                webhook = %claim.endpoint,
                delivery = %claim.delivery,
                "a webhook attempt ended after its lease; nothing is kept of it"
            );
            return Ok(None);
        };
        let endpoint = from_row(&row)?;
        release(&mut tx, claim.endpoint).await?;
        let ours: Option<bool> = sqlx::query_scalar(
            "select state = 'pending' and attempts = $2 from webhook_deliveries \
             where id = $1 for update",
        )
        .bind(claim.delivery)
        .bind(claim.attempt)
        .fetch_optional(&mut *tx)
        .await?;
        if ours.is_some() {
            sqlx::query(
                "insert into webhook_attempts (id, delivery_id, started_at, status, error, \
                 duration_ms) values ($1, $2, $3, $4, $5, $6)",
            )
            .bind(Uuid::now_v7())
            .bind(claim.delivery)
            .bind(attempt.started_at)
            .bind(attempt.status.and_then(|s| i16::try_from(s).ok()))
            .bind(&attempt.error)
            .bind(i64::try_from(attempt.duration.as_millis()).unwrap_or(i64::MAX))
            .execute(&mut *tx)
            .await?;
        }
        let delivered = attempt.status.is_some_and(|s| (200..300).contains(&s));
        // A 410 is about the URL that was called, not the one put in its place.
        let gone = attempt.status == Some(410)
            && sqlx::query_scalar("select url_sealed = $2 from webhook_endpoints where id = $1")
                .bind(claim.endpoint)
                .bind(&claim.url_sealed)
                .fetch_one(&mut *tx)
                .await?;
        let retry_at = attempt
            .retry_at
            .filter(|_| !gone && claim.attempt < MAX_ATTEMPTS);
        let state = match (delivered, retry_at) {
            (true, _) => DeliveryState::Delivered,
            (false, Some(_)) => DeliveryState::Pending,
            (false, None) => DeliveryState::Failed,
        };
        if ours == Some(true) {
            let waits = state == DeliveryState::Pending;
            sqlx::query(
                "update webhook_deliveries \
                 set state = $2, next_attempt_at = $3, finished_at = $4 where id = $1",
            )
            .bind(claim.delivery)
            .bind(state.as_str())
            .bind(retry_at.filter(|_| waits))
            .bind((!waits).then_some(now))
            .execute(&mut *tx)
            .await?;
        }
        if gone && endpoint.disabled_at.is_none() {
            let after = Webhook {
                disabled_at: Some(now),
                disabled_reason: Some(DisabledReason::Gone),
                ..endpoint.clone()
            };
            sqlx::query(
                "update webhook_endpoints set disabled_at = $2, disabled_reason = 'gone' \
                 where id = $1",
            )
            .bind(claim.endpoint)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            cancel_pending(&mut tx, claim.endpoint, now).await?;
            let event = after
                .event(
                    &AuditContext::system(),
                    "webhook.disabled",
                    Some(&endpoint),
                    Some(&after),
                    now,
                )
                .with_details(json!({ "status": 410 }));
            record(&mut tx, &event).await?;
        }
        tx.commit().await?;
        Ok((ours == Some(true)).then_some(state))
    }
}

/// Gives the endpoint's lease up.
async fn release(conn: &mut PgConnection, endpoint: Uuid) -> Result<()> {
    sqlx::query("update webhook_endpoints set claimed_until = null where id = $1")
        .bind(endpoint)
        .execute(conn)
        .await?;
    Ok(())
}
