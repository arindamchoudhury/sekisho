//! A person's connections to MCP servers, and the OAuth client an admin
//! gives a server.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_core::secret::Secret;
use sekisho_mcp::ConnectError;
use sekisho_store::{ConnectionInfo, EntryKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;

use super::{ApiError, ApiJson};
use crate::app::AppState;
use crate::auth::Caller;

#[derive(Serialize)]
pub struct ConnectionBody {
    id: Uuid,
    server: String,
    source: String,
    url: String,
    /// What the server granted.
    scopes: Vec<String>,
    needs_sign_in: bool,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

impl From<ConnectionInfo> for ConnectionBody {
    fn from(c: ConnectionInfo) -> Self {
        Self {
            id: c.id,
            server: c.entry.name.as_str().to_owned(),
            source: c.entry.source.as_str().to_owned(),
            url: c.url,
            scopes: c.scopes,
            needs_sign_in: c.needs_sign_in,
            updated_at: c.updated_at,
        }
    }
}

pub async fn list(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Vec<ConnectionBody>>, ApiError> {
    let found = state.store().connections(caller.user.id).await?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

/// A server on an environment's endpoint that signs people in, and the
/// caller's connection to it.
#[derive(Serialize)]
pub struct ServerSignInBody {
    /// Its name on the endpoint.
    server: String,
    source: String,
    url: String,
    /// None when they haven't connected it, or connected another URL or
    /// scope cap.
    connection: Option<ConnectionBody>,
}

/// The servers of an environment the caller may use that sign people in.
pub async fn in_environment(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<Json<Vec<ServerSignInBody>>, ApiError> {
    let env = EnvName::parse(&name).map_err(|_| ApiError::NotFound)?;
    let found = sekisho_mcp::sign_ins(&state.auth().connections, caller.user.id, &env)
        .await
        .map_err(|e| match e {
            ConnectError::Store(e) => e.into(),
            _ => ApiError::NotFound,
        })?;
    Ok(Json(
        found
            .into_iter()
            .map(|(server, connection)| ServerSignInBody {
                server: server.target,
                source: server.entry.source.as_str().to_owned(),
                url: server.url,
                connection: connection.map(Into::into),
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectRequest {
    environment: String,
    /// The server's name on the environment's endpoint.
    server: String,
}

#[derive(Serialize)]
pub struct LinkBody {
    url: String,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: OffsetDateTime,
}

/// A one-time link for the caller to open in a browser.
pub async fn create(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ApiJson(body): ApiJson<ConnectRequest>,
) -> Result<Json<LinkBody>, ApiError> {
    let env = EnvName::parse(&body.environment).map_err(|_| ApiError::NotFound)?;
    let link = sekisho_mcp::connect_link(
        &state.auth().connections,
        caller.user.id,
        &env,
        &body.server,
        None,
    )
    .await;
    match link {
        Ok((url, expires_at)) => Ok(Json(LinkBody {
            url: url.into(),
            expires_at,
        })),
        Err(ConnectError::Store(e)) => Err(e.into()),
        Err(ConnectError::NoSuchServer) => Err(ApiError::NotFound),
        Err(e) => Err(ApiError::Conflict(e.to_string())),
    }
}

/// Deletes the caller's connection; says whether the server revoked it.
pub async fn delete(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::NotFound)?;
    let revoked = sekisho_mcp::disconnect(&state.auth().connections, caller.user.id, id, &ctx)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(json!({ "revoked": revoked })))
}

fn server_key(source: &str, name: &str) -> Result<EntryKey, ApiError> {
    Ok(EntryKey {
        kind: EntryKind::McpServer,
        source: SourceName::parse(source).map_err(|_| ApiError::NotFound)?,
        name: EntryName::parse(name).map_err(|_| ApiError::NotFound)?,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OAuthClientRequest {
    issuer: String,
    client_id: String,
    client_secret: String,
}

/// Whether an issuer is a URL that holds no credentials, which would reach
/// the audit, and no query or fragment, which RFC 8414 doesn't allow it. It
/// is kept as typed: issuers are compared as text.
fn plain_issuer(issuer: &str) -> bool {
    Url::parse(issuer).is_ok_and(|url| {
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

/// The client an admin registered at the server's authorization server. The
/// secret is never returned.
pub async fn put_client(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    Path((source, name)): Path<(String, String)>,
    ApiJson(body): ApiJson<OAuthClientRequest>,
) -> Result<Json<Value>, ApiError> {
    let key = server_key(&source, &name)?;
    let https = body.issuer.starts_with("https://")
        || (state.catalog().allow_plain_http && body.issuer.starts_with("http://"));
    if !https || body.client_id.is_empty() || body.client_secret.is_empty() {
        return Err(ApiError::BadRequest(
            "give an https:// issuer, a client_id and a client_secret".into(),
        ));
    }
    if !plain_issuer(&body.issuer) {
        return Err(ApiError::BadRequest(
            "the issuer must be a URL without a user name, password, query or fragment".into(),
        ));
    }
    state
        .store()
        .set_admin_oauth_client(
            state.secret_box(),
            &key,
            &body.issuer,
            &body.client_id,
            &Secret::new(body.client_secret),
            &ctx,
        )
        .await?;
    tracing::info!(server = %name, by = %caller.user.id, "set a server's OAuth client");
    Ok(Json(
        json!({ "issuer": body.issuer, "client_id": body.client_id }),
    ))
}

pub async fn delete_client(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ctx: AuditContext,
    Path((source, name)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let key = server_key(&source, &name)?;
    state.store().delete_admin_oauth_client(&key, &ctx).await?;
    tracing::info!(server = %name, by = %caller.user.id, "removed a server's OAuth client");
    Ok(StatusCode::NO_CONTENT)
}
