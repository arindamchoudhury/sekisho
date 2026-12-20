//! `POST /oauth/exchange` (RFC 8693, D255): the gateway shows a subject
//! token and gets the person's credential for one server, only for the URL
//! it is about to call (D292).

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sekisho_core::access::can_use;
use sekisho_core::keys::{KeyState, hash_secret, verify_secret};
use sekisho_core::subject_token::{self, Subject, SubjectCredential};
use sekisho_store::{ConnectionKey, EnvServer, ServerSignIn, StoreError};
use serde_json::json;
use time::OffsetDateTime;
use url::form_urlencoded;

use crate::services::Services;
use crate::{McpState, Upstream, upstream_token};

const CLIENT: &str = "sekisho-gateway";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
const JWT: &str = "urn:ietf:params:oauth:token-type:jwt";
const ACCESS_TOKEN: &str = "urn:ietf:params:oauth:token-type:access_token";
const AUDIENCE: &str = "urn:sekisho:mcp:";
/// A token with less than this left is refreshed first, and the gateway
/// keeps none (`cache.maxEntries: 0`).
const EXPIRES_IN: u32 = 60;

/// An RFC 6749 error, and nothing else: the reason may name a secret.
#[derive(Clone, Copy)]
enum Refused {
    Client,
    Request,
    GrantType,
    Grant,
    Target,
    Unavailable,
}

impl From<StoreError> for Refused {
    fn from(error: StoreError) -> Self {
        tracing::error!(%error, "the store failed during a token exchange");
        Refused::Unavailable
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        let (status, error) = match self {
            Refused::Client => (StatusCode::UNAUTHORIZED, "invalid_client"),
            Refused::Request => (StatusCode::BAD_REQUEST, "invalid_request"),
            Refused::GrantType => (StatusCode::BAD_REQUEST, "unsupported_grant_type"),
            Refused::Grant => (StatusCode::BAD_REQUEST, "invalid_grant"),
            Refused::Target => (StatusCode::BAD_REQUEST, "invalid_target"),
            Refused::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable"),
        };
        let mut response = (status, Json(json!({ "error": error }))).into_response();
        if status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                header::HeaderValue::from_static("Basic"),
            );
        }
        response
    }
}

fn is_gateway(headers: &HeaderMap, secret: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("basic"))
        .and_then(|(_, encoded)| STANDARD.decode(encoded).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|pair| {
            let (id, presented) = pair.split_once(':')?;
            Some(id == CLIENT && verify_secret(presented, &hash_secret(secret)))
        })
        .unwrap_or(false)
}

pub(crate) async fn exchange(
    State(services): State<Services>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !is_gateway(&headers, &services.secrets.exchange_secret) {
        return Refused::Client.into_response();
    }
    match answer(&services, &body).await {
        Ok(token) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "access_token": token,
                "issued_token_type": ACCESS_TOKEN,
                "token_type": "Bearer",
                "expires_in": EXPIRES_IN,
            })),
        )
            .into_response(),
        Err(refused) => refused.into_response(),
    }
}

async fn answer(services: &Services, body: &[u8]) -> Result<String, Refused> {
    let form: Vec<(String, String)> = form_urlencoded::parse(body).into_owned().collect();
    let all = |name: &str| -> Vec<&str> {
        form.iter()
            .filter(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .collect()
    };
    let one = |name: &str| match all(name)[..] {
        [value] => Ok(value),
        _ => Err(Refused::Request),
    };
    if one("grant_type")? != GRANT {
        return Err(Refused::GrantType);
    }
    if one("subject_token_type")? != JWT {
        return Err(Refused::Request);
    }
    let now = OffsetDateTime::now_utc();
    // Only a subject token: a Sekisho access token or key is not one.
    let subject = subject_token::verify(&services.secrets.subject_key, one("subject_token")?, now)
        .ok_or(Refused::Grant)?;
    let (env, target) = one("audience")
        .ok()
        .and_then(|a| a.strip_prefix(AUDIENCE))
        .and_then(|a| a.split_once(':'))
        .ok_or(Refused::Target)?;
    if env != subject.env.as_str() {
        return Err(Refused::Target);
    }
    // The credential first, so nothing is said about servers to a caller
    // who may no longer call.
    let environment = may_still_call(&services.mcp, &subject, now).await?;
    let server = server(&services.mcp, environment, target).await?;
    let [resource] = all("resource")[..] else {
        return Err(Refused::Target);
    };
    if resource != server.url {
        tracing::warn!(
            environment = env,
            target,
            "a gateway is on an old config: it asked for a token for another URL"
        );
        return Err(Refused::Target);
    }
    let key = ConnectionKey {
        user: subject.user,
        entry: server.entry_id,
        url: server.url,
        cap: server.cap,
    };
    match upstream_token(&services.mcp, &key).await {
        Upstream::Token(token) => Ok(token.expose().to_owned()),
        Upstream::NotConnected | Upstream::NeedsSignIn => Err(Refused::Grant),
        Upstream::Unavailable => Err(Refused::Unavailable),
    }
}

/// Checks the session or key and the person's access as the store has them
/// now, and gives the environment's ID.
async fn may_still_call(
    mcp: &McpState,
    subject: &Subject,
    now: OffsetDateTime,
) -> Result<uuid::Uuid, Refused> {
    match &subject.credential {
        SubjectCredential::Session(session) => {
            if !mcp.store.session_live(session, &subject.user, now).await? {
                return Err(Refused::Grant);
            }
        }
        // Acting as an agent (D342): no connected account is ever the
        // agent's to use, whoever acts.
        SubjectCredential::Delegated { .. } => return Err(Refused::Grant),
        // Whether it may use connections is read, not taken from the token.
        SubjectCredential::Key { id, .. } => {
            let allowed = mcp.store.find_key(id).await?.is_some_and(|(key, _)| {
                key.owner == subject.user
                    && key.environment == subject.env
                    && key.personal_connections
                    && key.state(now) == KeyState::Active
            });
            if !allowed {
                return Err(Refused::Grant);
            }
        }
    }
    let person = match mcp.store.user(&subject.user).await {
        Ok(person) => person,
        Err(StoreError::NotFound) => return Err(Refused::Grant),
        Err(e) => return Err(e.into()),
    };
    match mcp.store.get_environment(&subject.env).await {
        Ok(env) if can_use(&person.access(), &env.spec.access_groups) => Ok(env.id),
        Ok(_) | Err(StoreError::NotFound) => Err(Refused::Grant),
        Err(e) => Err(e.into()),
    }
}

/// The environment's current, unquarantined server `target`, if it takes a
/// person's credential.
async fn server(mcp: &McpState, env: uuid::Uuid, target: &str) -> Result<EnvServer, Refused> {
    mcp.store
        .env_servers(&[env])
        .await?
        .remove(&env)
        .and_then(Result::ok)
        .into_iter()
        .flatten()
        .find(|s| s.target == target)
        .filter(|s| {
            matches!(
                s.sign_in,
                ServerSignIn::OAuth | ServerSignIn::PersonalHeader { .. }
            )
        })
        .ok_or(Refused::Target)
}
