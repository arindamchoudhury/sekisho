//! The `extAuthz` hook (HTTP): agentgateway forwards each request's method,
//! path and `Authorization` header; a 2xx answer lets the request through and
//! any other answer goes back to the client as is.
//!
//! agentgateway's `llm:` block adds two headers to the hook request from its
//! config (`addRequestHeaders`), overwriting any copy the client sent:
//! `x-sekisho-env`, the environment segment of the client's path
//! (`/env/<env>/…`), and `x-sekisho-model`, the model the request names
//! (`llm.requestModel`, from the body, or from the path for Gemini).
//!
//! Checks, in order: a well-formed `Bearer` credential (else 401). For an
//! environment key: known, with the right secret (else 403 `unknown_key`),
//! for the calling route's environment (`x-sekisho-env`), active, and owned
//! by someone who may use the environment (else 403 with a reason). For a
//! session token: valid and unexpired, its session not ended and its user
//! enabled (else 401 with a reason), and its user may use the environment
//! (else 403 `no_access`). Then the model: a POST to a model endpoint (else
//! 404 `not_found`), naming a model the environment lists (else 404
//! `model_not_found`, the same answer whether or not Sekisho has the model
//! elsewhere), which the client's API reaches (else 400 `api_not_served`,
//! naming the APIs that do). Then no used-up budget (else 402, D234). So a caller
//! learns nothing about an environment's models before its access is
//! checked. The model refusals carry no `reason`.
//!
//! An MCP route (`/env/<env>/mcp`) takes its environment from the path. In
//! order: an `Origin`, if sent, must be the gateway's (else 403
//! `bad_origin`, D282); the credential, where a session token must be for
//! this endpoint (D252) and every 401 says where the endpoint's metadata is;
//! the key's environment and state; access; the method (POST, GET or
//! DELETE, else 404). No model or budget check. An allowed request gets a
//! subject token and the servers the caller can use now. A2A routes answer
//! 404 until they are built.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::{AUTHORIZATION, ORIGIN, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use sekisho_core::access::can_use;
use sekisho_core::formats::{ClientApi, ProviderKind, reaches};
use sekisho_core::names::EnvName;
use sekisho_core::routes::{RouteKind, mcp_resource, resource_metadata_url};
use sekisho_core::subject_token::{self, Subject, SubjectCredential, SubjectKey};
use sekisho_store::{BudgetStatus, Store, StoreError};
use serde_json::json;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::Url;

use crate::cache::{AuthCache, CachedEnvironment};
use crate::credential::{Accept, Authenticated, Refusal, authenticate, refusal};
use crate::ratelimit::Payer;

/// The header each route adds to the hook request, naming its environment.
pub const ROUTE_ENV_HEADER: &str = "x-sekisho-env";

/// The header agentgateway adds to the hook request, naming the model the
/// request asks for (`llm.requestModel`).
pub const ROUTE_MODEL_HEADER: &str = "x-sekisho-model";

/// What every hook needs.
#[derive(Clone)]
pub struct HooksState {
    pub cache: Arc<AuthCache>,
    pub store: Store,
    /// The current time; tests fix it.
    pub clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
    pub mcp: McpAuthz,
}

/// What checking an MCP route needs beyond the rest.
#[derive(Clone)]
pub struct McpAuthz {
    /// Signs the subject token the gateway passes on.
    pub subject_key: SubjectKey,
    /// Where clients reach the gateway.
    pub gateway_url: String,
}

/// Answers any method on any path.
pub fn router(state: HooksState) -> Router {
    Router::new().fallback(check).with_state(state)
}

enum Decision {
    Allow {
        payer: Payer,
        env: EnvName,
    },
    /// With a reason for a session token.
    Unauthorized(Option<&'static str>),
    Forbidden(&'static str),
    /// Not a POST to a model endpoint.
    NotFound,
    /// The environment doesn't list the model; `None` when the request
    /// names none.
    ModelNotFound(Option<String>),
    /// The client's API doesn't reach the model.
    ApiNotServed {
        model: String,
        api: ClientApi,
        kind: ProviderKind,
    },
    BudgetExhausted(BudgetStatus),
    Unavailable,
    AllowMcp {
        payer: Payer,
        env: EnvName,
        subject: String,
        targets: Vec<String>,
    },
    /// An MCP route's 401, with its `WWW-Authenticate` value.
    McpUnauthorized {
        reason: Option<&'static str>,
        challenge: String,
    },
    BadOrigin,
}

async fn check(State(state): State<HooksState>, req: Request) -> Response {
    let decision = decide(&state, req.method(), req.uri().path(), req.headers()).await;
    if !decision.status().is_success() {
        tracing::debug!(path = req.uri().path(), status = ?decision.status(), "request refused");
    }
    decision.into_response()
}

/// The value of exactly one `Authorization` header.
fn single_authorization(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok()
}

/// The environment of the route that called the hook. agentgateway adds
/// `x-sekisho-env` to the hook request (`addRequestHeaders`) from the
/// client's path, overwriting any copy the client sent. The path itself
/// is read only for its API ([`model_refusal`]).
fn route_environment(headers: &HeaderMap) -> Option<EnvName> {
    let mut values = headers.get_all(ROUTE_ENV_HEADER).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    EnvName::parse(value.to_str().ok()?).ok()
}

/// The model the request names: exactly one non-empty `x-sekisho-model`.
fn route_model(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(ROUTE_MODEL_HEADER).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok().filter(|model| !model.is_empty())
}

/// Why the request may not reach the model it names, if it may not: it
/// must be a POST to a model endpoint (as the gateway's authorization rule
/// admits too), for a model the environment lists, through an API that
/// reaches it. `path` is the client's, without its query.
fn model_refusal(
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    env: &CachedEnvironment,
) -> Option<Decision> {
    let Some(api) = ClientApi::of_route(path).filter(|_| method == Method::POST) else {
        return Some(Decision::NotFound);
    };
    let named = route_model(headers);
    let Some((model, kind)) = named.and_then(|m| env.models.get_key_value(m)) else {
        return Some(Decision::ModelNotFound(named.map(str::to_owned)));
    };
    (!reaches(api, *kind, model)).then(|| Decision::ApiNotServed {
        model: model.clone(),
        api,
        kind: *kind,
    })
}

/// Whether the request's `Origin`, if it sends one, is the gateway's.
fn own_origin(headers: &HeaderMap, gateway_url: &str) -> bool {
    let mut values = headers.get_all(ORIGIN).iter();
    let Some(value) = values.next() else {
        return true;
    };
    let ours = Url::parse(gateway_url).map(|url| url.origin().ascii_serialization());
    values.next().is_none() && ours.is_ok_and(|ours| value.as_bytes() == ours.as_bytes())
}

/// Why a credential was refused, as every route answers it.
fn refused_credential(refused: Refusal) -> Decision {
    match refused {
        Refusal::Malformed => Decision::Unauthorized(None),
        Refusal::UnknownKey => Decision::Forbidden("unknown_key"),
        Refusal::InvalidToken | Refusal::TokenExpired | Refusal::SessionEnded => {
            Decision::Unauthorized(Some(refused.reason()))
        }
        Refusal::Unavailable => Decision::Unavailable,
    }
}

/// An MCP route's decision. Its 401 is built from the path alone, so it
/// doesn't tell whether the environment exists.
async fn decide_mcp(
    state: &HooksState,
    method: &Method,
    env: EnvName,
    headers: &HeaderMap,
) -> Decision {
    let gateway = &state.mcp.gateway_url;
    if !own_origin(headers, gateway) {
        return Decision::BadOrigin;
    }
    let now = (state.clock)();
    let authorization = single_authorization(headers);
    let resource = mcp_resource(gateway, &env);
    let accept = Accept::Resource(&resource);
    let authenticated = authenticate(&state.cache, &state.store, authorization, now, accept).await;
    let (payer, credential, env, personal) = match authenticated {
        Authenticated::Refused(refused) => {
            return match refused_credential(refused) {
                Decision::Unauthorized(reason) => {
                    let mut challenge = format!(
                        "Bearer resource_metadata=\"{}\"",
                        resource_metadata_url(gateway, &env)
                    );
                    let sent = authorization
                        .and_then(|value| value.split_once(' '))
                        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"));
                    if sent {
                        challenge.push_str(", error=\"invalid_token\"");
                    }
                    Decision::McpUnauthorized { reason, challenge }
                }
                other => other,
            };
        }
        Authenticated::Key { key, owner } => {
            let Some(env) = (env == key.environment)
                .then(|| state.cache.environment(&env))
                .flatten()
            else {
                return Decision::Forbidden("wrong_environment");
            };
            if let Some(reason) = refusal(&key, now) {
                return Decision::Forbidden(reason);
            }
            if !can_use(&owner.access, &env.access_groups) {
                return Decision::Forbidden("invalid");
            }
            let payer = Payer {
                person: owner.id,
                key: Some(key.id.clone()),
            };
            let credential = SubjectCredential::Key {
                id: key.id,
                personal_connections: key.personal_connections,
            };
            (payer, credential, env.name, key.personal_connections)
        }
        Authenticated::Session { user, session } => {
            let Some(env) = state.cache.environment(&env) else {
                return Decision::Forbidden("wrong_environment");
            };
            if !can_use(&user.access, &env.access_groups) {
                return Decision::Forbidden("no_access");
            }
            let payer = Payer {
                person: user.id,
                key: None,
            };
            (payer, SubjectCredential::Session(session), env.name, true)
        }
    };
    if !matches!(*method, Method::POST | Method::GET | Method::DELETE) {
        return Decision::NotFound;
    }
    let targets = state.cache.mcp_targets(&env, payer.person, personal);
    let subject = Subject {
        user: payer.person,
        credential,
        env: env.clone(),
    };
    Decision::AllowMcp {
        subject: subject_token::issue(&state.mcp.subject_key, &subject, now),
        payer,
        env,
        targets,
    }
}

async fn decide(state: &HooksState, method: &Method, path: &str, headers: &HeaderMap) -> Decision {
    match RouteKind::of(path) {
        Some(RouteKind::Mcp(env)) => return decide_mcp(state, method, env, headers).await,
        Some(RouteKind::A2a { .. }) => return Decision::NotFound,
        Some(RouteKind::Model) | None => {}
    }
    let now = (state.clock)();
    let route = route_environment(headers);
    let authenticated = authenticate(
        &state.cache,
        &state.store,
        single_authorization(headers),
        now,
        Accept::Sekisho,
    )
    .await;
    let (payer, env) = match authenticated {
        Authenticated::Refused(refused) => return refused_credential(refused),
        Authenticated::Key { key, owner } => {
            let Some(env) = route
                .filter(|env| *env == key.environment)
                .and_then(|env| state.cache.environment(&env))
            else {
                return Decision::Forbidden("wrong_environment");
            };
            if let Some(reason) = refusal(&key, now) {
                return Decision::Forbidden(reason);
            }
            if !can_use(&owner.access, &env.access_groups) {
                return Decision::Forbidden("invalid");
            }
            let payer = Payer {
                person: owner.id,
                key: Some(key.id),
            };
            (payer, env)
        }
        Authenticated::Session { user, .. } => {
            let Some(env) = route.and_then(|env| state.cache.environment(&env)) else {
                return Decision::Forbidden("wrong_environment");
            };
            if !can_use(&user.access, &env.access_groups) {
                return Decision::Forbidden("no_access");
            }
            let payer = Payer {
                person: user.id,
                key: None,
            };
            (payer, env)
        }
    };
    if let Some(refusal) = model_refusal(method, path, headers, &env) {
        return refusal;
    }
    let env = env.name;
    match exhausted_budget(&state.store, &env, &payer, now).await {
        Ok(None) => Decision::Allow { payer, env },
        Ok(Some(status)) => Decision::BudgetExhausted(status),
        Err(error) => {
            tracing::warn!(%error, "budget check failed; refusing the request");
            Decision::Unavailable
        }
    }
}

/// The used-up budget among those the request counts against, if any: the
/// one that resets last, since the request stays refused until then.
///
/// Reads PostgreSQL on every request (two indexed queries). Plan 6 can cache
/// this if the latency target needs it.
pub async fn exhausted_budget(
    store: &Store,
    env: &EnvName,
    payer: &Payer,
    now: OffsetDateTime,
) -> Result<Option<BudgetStatus>, StoreError> {
    let budgets = store
        .applicable_budgets(env, payer.key.as_ref(), payer.person)
        .await?;
    if budgets.is_empty() {
        return Ok(None);
    }
    Ok(store
        .status(&budgets, now)
        .await?
        .into_iter()
        .filter(BudgetStatus::exhausted)
        .max_by(|a, b| {
            a.resets_at
                .cmp(&b.resets_at)
                .then_with(|| b.budget.name.cmp(&a.budget.name))
        }))
}

fn forbidden_message(reason: &str) -> &'static str {
    match reason {
        "revoked" => "this key was revoked",
        "expired" => "this key has expired",
        "suspended" => "this key is suspended",
        "wrong_environment" => "this key is not for this environment",
        "invalid" => "this key's owner may not use this environment",
        "no_access" => "you may not use this environment",
        _ => "unknown key",
    }
}

/// The client APIs that reach a model, in [`ClientApi::ALL`]'s order, as a
/// phrase: "the A", "the A or the B", "the A, the B or the C". Messages and
/// Chat Completions reach every model, so the list is never empty.
fn apis_reaching(kind: ProviderKind, model: &str) -> String {
    let apis: Vec<String> = ClientApi::ALL
        .into_iter()
        .filter(|api| reaches(*api, kind, model))
        .map(|api| format!("the {}", api.described()))
        .collect();
    match apis.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => "no API".to_owned(),
    }
}

impl Decision {
    fn status(&self) -> StatusCode {
        match self {
            Decision::Allow { .. } | Decision::AllowMcp { .. } => StatusCode::OK,
            Decision::Unauthorized(_) | Decision::McpUnauthorized { .. } => {
                StatusCode::UNAUTHORIZED
            }
            Decision::Forbidden(_) | Decision::BadOrigin => StatusCode::FORBIDDEN,
            Decision::NotFound | Decision::ModelNotFound(_) => StatusCode::NOT_FOUND,
            Decision::ApiNotServed { .. } => StatusCode::BAD_REQUEST,
            // D234: not 429, which coding tools retry for minutes.
            Decision::BudgetExhausted(_) => StatusCode::PAYMENT_REQUIRED,
            Decision::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

fn set(headers: &mut HeaderMap, name: &'static str, value: &str) {
    match HeaderValue::from_str(value) {
        Ok(value) => {
            headers.insert(HeaderName::from_static(name), value);
        }
        Err(_) => tracing::debug!(header = name, "value is not a valid header; left out"),
    }
}

/// Who an allowed request comes from, for the gateway to pass on.
fn caller_headers(payer: &Payer, env: &EnvName) -> HeaderMap {
    let mut headers = HeaderMap::new();
    // `none` for a session: the charge then names no key.
    set(
        &mut headers,
        "x-sekisho-key",
        payer.key.as_ref().map_or("none", |k| k.as_str()),
    );
    set(&mut headers, "x-sekisho-person", &payer.person.to_string());
    set(&mut headers, "x-sekisho-env", env.as_str());
    headers
}

impl IntoResponse for Decision {
    fn into_response(self) -> Response {
        let status = self.status();
        let body = match self {
            Decision::Allow { payer, env } => {
                return (status, caller_headers(&payer, &env)).into_response();
            }
            Decision::AllowMcp {
                payer,
                env,
                subject,
                targets,
            } => {
                let mut headers = caller_headers(&payer, &env);
                set(&mut headers, "x-sekisho-subject", &subject);
                // Empty rather than missing when there are none.
                set(&mut headers, "x-sekisho-mcp", &targets.join(","));
                return (status, headers).into_response();
            }
            Decision::McpUnauthorized { reason, challenge } => {
                let mut response = Decision::Unauthorized(reason).into_response();
                if let Ok(value) = HeaderValue::from_str(&challenge) {
                    response.headers_mut().insert(WWW_AUTHENTICATE, value);
                }
                return response;
            }
            Decision::BadOrigin => json!({
                "error": "forbidden",
                "reason": "bad_origin",
                "message": "this Origin may not call the gateway",
            }),
            Decision::Unauthorized(None) => json!({
                "error": "unauthorized",
                "message": "send Authorization: Bearer <a sek_ environment key or a session token>",
            }),
            Decision::Unauthorized(Some(reason)) => json!({
                "error": "unauthorized",
                "reason": reason,
                "message": match reason {
                    "token_expired" => "the session token has expired; get a new one",
                    "session_ended" => "the session has ended; sign in again",
                    _ => "the session token is not valid; sign in again",
                },
            }),
            Decision::Forbidden(reason) => json!({
                "error": "forbidden",
                "reason": reason,
                "message": forbidden_message(reason),
            }),
            Decision::NotFound => json!({
                "error": "not_found",
                "message": "not a model endpoint",
            }),
            Decision::ModelNotFound(model) => json!({
                "error": "model_not_found",
                "message": match model {
                    Some(model) => format!("this environment has no model named {model}"),
                    None => "the request names no model".to_owned(),
                },
            }),
            Decision::ApiNotServed { model, api, kind } => json!({
                "error": "api_not_served",
                "message": format!(
                    "{model} can't be reached through the {}; use {}",
                    api.described(),
                    apis_reaching(kind, &model),
                ),
            }),
            Decision::BudgetExhausted(s) => {
                let resets_at = s
                    .resets_at
                    .format(&Rfc3339)
                    .expect("a UTC time always formats as RFC 3339");
                json!({
                    "error": "budget_exhausted",
                    "budget": s.budget.name,
                    "resets_at": resets_at,
                    "message": format!("Budget '{}' is used up until {resets_at}.", s.budget.name),
                })
            }
            Decision::Unavailable => json!({
                "error": "unavailable",
                "message": "Sekisho couldn't check this request; try again",
            }),
        };
        if status == StatusCode::PAYMENT_REQUIRED {
            // Read by the Stainless-generated SDKs that most coding tools
            // use: a retry can't help until the budget resets (D234).
            return (status, [("x-should-retry", "false")], Json(body)).into_response();
        }
        (status, Json(body)).into_response()
    }
}
