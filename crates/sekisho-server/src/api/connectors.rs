//! Identity providers' connectors at Dex, for admins. A connector's config
//! holds its secrets, so it goes to Dex and is never returned, logged or
//! recorded.
//!
//! Connectors live at Dex, so there is no transaction for the record of a
//! change to join: once Dex has answered, it goes through the audit writer. If
//! Dex may have made a change and never answered, the record says `unknown`.
//! Only the deletion of a connector Dex no longer has is recorded in the
//! store's own transaction.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use sekisho_auth::dex::{DEX_TIMEOUT, DexConnector, DexError};
use sekisho_core::audit::{AuditContext, Outcome, Target};
use sekisho_core::names::ConnectorId;
use sekisho_store::audit::change::{ConnectorRecord, change_event};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::time::timeout;

use super::{ApiError, ApiJson, Fields};
use crate::app::AppState;
use crate::auth::Caller;

/// The connector types Sekisho supports (design 9.1). No SAML in release 1
/// (D123): Dex v2.46.1 gives a SAML sign-in no refresh token, so it couldn't
/// be checked again; identity providers connect through OIDC instead.
pub const TYPES: [&str; 6] = ["github", "gitlab", "google", "microsoft", "ldap", "oidc"];
const NAME_MAX_CHARS: usize = 100;

#[derive(Serialize)]
pub struct ConnectorBody {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    name: String,
}

impl From<DexConnector> for ConnectorBody {
    fn from(c: DexConnector) -> Self {
        Self {
            id: c.id.to_string(),
            kind: c.kind,
            name: c.name,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectorPut {
    #[serde(rename = "type")]
    kind: String,
    name: String,
    config: Value,
}

/// A Dex call with Dex's timeout.
async fn dex<T>(call: impl Future<Output = Result<T, DexError>>) -> Result<T, DexError> {
    timeout(DEX_TIMEOUT, call)
        .await
        .unwrap_or_else(|_| Err(DexError::NoAnswer("gRPC call timed out".to_owned())))
}

/// The answer for a Dex call that failed; it never quotes what was sent.
fn failed(error: DexError) -> ApiError {
    match error {
        DexError::Invalid(_) => {
            // Dex's message may quote the config, so it stays out of the log.
            tracing::warn!("Dex refused a connector change");
            let mut fields = Fields::default();
            fields.push("config", "Dex refused this connector's config");
            fields.fail()
        }
        DexError::NoAnswer(_) => {
            tracing::warn!(%error, "Dex didn't answer about connectors");
            ApiError::Unavailable("the sign-in service didn't answer; try again".into())
        }
        DexError::Refused(_) | DexError::Unavailable(_) | DexError::Unreachable(_) => {
            tracing::warn!(%error, "Dex couldn't be asked about connectors");
            ApiError::Unavailable("the sign-in service can't be reached; try again".into())
        }
    }
}

/// Runs `work` on a task of its own, so a caller that hangs up can't leave a
/// connector changed at Dex with no record of it and its people signed in.
async fn on_task<T: Send + 'static>(
    work: impl Future<Output = Result<T, ApiError>> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::spawn(work).await.unwrap_or_else(|error| {
        tracing::error!(%error, "a connector change failed");
        Err(ApiError::Internal)
    })
}

/// The connector as Dex has it, for its record. Read before a change: when
/// Dex can't say, nothing is changed.
async fn as_it_is(state: &AppState, id: &ConnectorId) -> Result<Option<ConnectorRecord>, ApiError> {
    let connectors = dex(state.dex().connectors()).await.map_err(failed)?;
    Ok(connectors.iter().find(|c| c.id == *id).map(described))
}

fn described(c: &DexConnector) -> ConnectorRecord {
    ConnectorRecord {
        id: c.id.to_string(),
        kind: c.kind.clone(),
        name: c.name.clone(),
    }
}

/// The connector a record is about, as people see it on the sign-in page.
fn target(connector: &ConnectorRecord) -> Target {
    Target {
        kind: "connector",
        id: Some(connector.id.clone()),
        name: Some(connector.name.clone()),
    }
}

fn connector_id(id: &str) -> Result<ConnectorId, ApiError> {
    ConnectorId::parse(id).map_err(|_| ApiError::NotFound)
}

pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<ConnectorBody>>, ApiError> {
    let connectors = dex(state.dex().connectors()).await.map_err(failed)?;
    Ok(Json(connectors.into_iter().map(Into::into).collect()))
}

/// Creates the connector or replaces it.
pub async fn put(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ConnectorPut>,
) -> Result<Json<ConnectorBody>, ApiError> {
    let mut fields = Fields::default();
    let id = fields.check("id", ConnectorId::parse(&id));
    if !TYPES.contains(&body.kind.as_str()) {
        fields.push("type", format!("use one of {}", TYPES.join(", ")));
    }
    let name = body.name.trim();
    if name.is_empty()
        || name.chars().count() > NAME_MAX_CHARS
        || name.chars().any(char::is_control)
    {
        fields.push("name", "use 1 to 100 characters, no control characters");
    }
    if !body.config.is_object() {
        fields.push("config", "must be an object, as Dex's connector config");
    }
    let Some(id) = id else {
        return Err(fields.fail());
    };
    fields.finish()?;
    let connector = DexConnector {
        id,
        kind: body.kind,
        name: name.to_owned(),
    };
    let before = as_it_is(&state, &connector.id).await?;
    on_task(async move {
        let answer = dex(state.dex().put_connector(&connector, &body.config)).await;
        let (created, outcome, unanswered) = match answer {
            Ok(created) => (created, Outcome::Success, None),
            Err(e @ DexError::NoAnswer(_)) => (before.is_none(), Outcome::Unknown, Some(e)),
            Err(e) => return Err(failed(e)),
        };
        let after = described(&connector);
        let now = OffsetDateTime::now_utc();
        let target = target(&after);
        let mut event = if created {
            change_event(&ctx, "connector.created", target, None, Some(&after), now)
        } else {
            // The states leave the config out, so a new client secret alone
            // would look like no change.
            change_event(
                &ctx,
                "connector.updated",
                target,
                before.as_ref(),
                Some(&after),
                now,
            )
            .with_details(json!({ "config_replaced": true }))
        };
        event.outcome = outcome;
        state.audit().submit(event);
        if let Some(e) = unanswered {
            return Err(failed(e));
        }
        tracing::info!(connector = %connector.id, by = %caller.user.id, "saved a connector");
        Ok(Json(connector.into()))
    })
    .await
}

/// Deletes the connector. The people whose latest sign-in came through it
/// are treated as refused at their identity provider: their sessions end and
/// their keys are invalid until they sign in another way. That is done too
/// when Dex no longer has the connector but some of them still have access:
/// an earlier deletion got no answer, or failed after it.
pub async fn delete(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = connector_id(&id)?;
    // It would end the admin's own session, and could leave them no way to
    // sign in.
    if caller.user.dex_connector.as_deref() == Some(id.as_str()) {
        return Err(ApiError::Conflict(format!(
            "you signed in through {id}; another admin can delete it, or sign in another way \
             first"
        )));
    }
    let before = as_it_is(&state, &id).await?;
    on_task(async move {
        let Some(before) = before else {
            return already_gone(&state, &id, &ctx).await;
        };
        let answer = dex(state.dex().delete_connector(&id)).await;
        let (outcome, unanswered) = match answer {
            Ok(true) => (Outcome::Success, None),
            Ok(false) => return already_gone(&state, &id, &ctx).await,
            Err(e @ DexError::NoAnswer(_)) => (Outcome::Unknown, Some(e)),
            Err(e) => return Err(failed(e)),
        };
        let now = OffsetDateTime::now_utc();
        let mut event = change_event(
            &ctx,
            "connector.deleted",
            target(&before),
            Some(&before),
            None,
            now,
        );
        event.outcome = outcome;
        state.audit().submit(event);
        // It may still be there, so nobody's sessions end.
        if let Some(e) = unanswered {
            return Err(failed(e));
        }
        let ended = state
            .store()
            .connector_deleted(id.as_str(), now, &ctx)
            .await?;
        tracing::info!(connector = %id, by = %caller.user.id, ended, "deleted a connector");
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

/// Ends the access of the people of a connector Dex no longer has. Without
/// any it is an unknown connector. Only Sekisho changes here, so the record
/// commits with it.
async fn already_gone(
    state: &AppState,
    id: &ConnectorId,
    ctx: &AuditContext,
) -> Result<StatusCode, ApiError> {
    let now = OffsetDateTime::now_utc();
    if !state
        .store()
        .connector_already_gone(id.as_str(), now, ctx)
        .await?
    {
        return Err(ApiError::NotFound);
    }
    tracing::info!(connector = %id, "ended the access of a deleted connector's people");
    Ok(StatusCode::NO_CONTENT)
}
