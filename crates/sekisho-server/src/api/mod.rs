//! The API (`/api/v1`) and the gateway agents' endpoint (`/internal`).
//!
//! `/api/v1/me` routes are for any signed-in person, and those machines
//! read (an environment's delivery and files, spend, reference checks) for
//! environment keys too. The audit's are for any signed-in person, who gets
//! their own records, and everyone's as an admin or an auditor; and for audit
//! keys, which work nowhere else (D383). The agents' are for those who may run
//! or manage one; every other `/api/v1` route is for admins. JSON fields are
//! snake_case and named like the store's validation fields. Money is an exact
//! USD decimal string; times are RFC 3339. The records of the audit are the
//! exception: they have the field names of `sekisho_core::semconv`, as their
//! exports do.

mod agent_grants;
mod agent_keys;
mod agents;
mod audit;
mod audit_export;
mod audit_keys;
mod audit_settings;
pub mod audited;
mod budgets;
mod catalog_entries;
mod catalog_sources;
mod check;
mod connections;
mod connectors;
mod delivery;
mod environments;
mod gateway;
mod git_mode;
mod groups;
mod key_settings;
mod keys;
mod local_accounts;
mod mcp_settings;
mod me;
mod models;
mod obot_vmcps;
mod package_registries;
mod providers;
mod registry_credentials;
mod sign_in_settings;
mod signing_keys;
mod users;
mod webhooks;

use std::fmt::Display;

use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router, middleware};
use sekisho_auth::refusals::{api_context, audit_context};
use sekisho_core::audit::AuditContext;
use sekisho_store::{FieldError, StoreError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::json;

use crate::app::AppState;
use crate::auth::{
    AuditCaller, Caller, RefusedFor, audit_key_actor, person, require_admin, require_audit_reader,
    require_gateway, require_person_or_key, require_user, session_credential,
};

pub(crate) fn router(state: AppState) -> Router {
    let me = Router::new()
        .route("/api/v1/me", get(me::me))
        .route("/api/v1/me/environments", get(me::environments))
        .route("/api/v1/me/keys", get(me::keys).post(me::create_key))
        .route("/api/v1/me/keys/{id}/{action}", post(me::act))
        .route(
            "/api/v1/me/connections",
            get(connections::list).post(connections::create),
        )
        .route("/api/v1/me/connections/{id}", delete(connections::delete))
        .route(
            "/api/v1/me/environments/{name}/connections",
            get(connections::in_environment),
        )
        .route_layer(middleware::from_fn_with_state(state.clone(), require_user));
    // An admin, an auditor and an audit key read all of the audit, and anyone
    // else what is theirs (D382, D383). Nothing else lets an audit key in.
    let audits = Router::new()
        .route("/api/v1/audit/events", get(audit::events))
        .route("/api/v1/audit/calls", get(audit::calls))
        .route("/api/v1/audit/calls/{request_id}", get(audit::request))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_audit_reader,
        ));
    // Agents (D334-D336): any signed-in person may ask, and each route works
    // out from the person's levels on that agent what they may do; a person
    // with no level on an agent gets the answer for one that isn't there.
    let agents = Router::new()
        .route("/api/v1/me/agents", get(agents::mine))
        .route(
            "/api/v1/agents/{name}",
            get(agents::get).patch(agents::patch),
        )
        .route(
            "/api/v1/agents/{name}/access/{level}",
            put(agents::give).delete(agents::take),
        )
        .route(
            "/api/v1/agents/{name}/keys",
            get(agent_keys::list).post(agent_keys::create),
        )
        .route(
            "/api/v1/agents/{name}/keys/{id}/{action}",
            post(agent_keys::act),
        )
        .route(
            "/api/v1/agents/{name}/grants",
            get(agent_grants::list).post(agent_grants::request),
        )
        .route(
            "/api/v1/agents/{name}/grants/{kind}/{source}/{entry}/{tool}",
            delete(agent_grants::revoke),
        )
        .route("/api/v1/grants/pending", get(agent_grants::pending))
        .route(
            "/api/v1/grants/{agent}/{kind}/{source}/{entry}/{tool}/{action}",
            post(agent_grants::decide),
        )
        .route("/api/v1/agents/{name}/budgets", post(agents::create_budget))
        .route(
            "/api/v1/agents/{name}/budgets/{id}",
            delete(agents::delete_budget),
        )
        .route_layer(middleware::from_fn_with_state(state.clone(), require_user));
    // What machines read: for people and for environment keys (D198, D212).
    let machines = Router::new()
        .route(
            "/api/v1/me/environments/{name}/delivery",
            get(delivery::delivery),
        )
        .route(
            "/api/v1/me/environments/{name}/blobs/{sha256}",
            get(delivery::blob),
        )
        .route("/api/v1/me/spend", get(me::spend))
        .route("/api/v1/check/references", post(check::references))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_person_or_key,
        ));
    let admin = Router::new()
        .route("/api/v1/agents", get(agents::list).post(agents::create))
        .route("/api/v1/agents/{name}/disable", post(agents::disable))
        .route("/api/v1/agents/{name}/enable", post(agents::enable))
        .route(
            "/api/v1/providers",
            get(providers::list).post(providers::create),
        )
        .route(
            "/api/v1/providers/{name}",
            patch(providers::update).delete(providers::delete),
        )
        .route("/api/v1/provider-presets", get(providers::list_presets))
        .route("/api/v1/models", get(models::list).post(models::create))
        .route("/api/v1/models/{name}", delete(models::delete))
        .route("/api/v1/environments", get(environments::list))
        .route(
            "/api/v1/git-mode",
            get(git_mode::get)
                .put(git_mode::put)
                .delete(git_mode::delete),
        )
        .route(
            "/api/v1/environments/{name}/proposals",
            post(git_mode::propose),
        )
        .route(
            "/api/v1/environments/{name}",
            get(environments::get)
                .put(environments::put)
                .patch(environments::patch)
                .delete(environments::delete),
        )
        // Keys are made by their owners, on /api/v1/me/keys.
        .route("/api/v1/environments/{name}/keys", get(keys::list))
        .route("/api/v1/keys/{id}/{action}", post(keys::act))
        .route("/api/v1/budgets", get(budgets::list).post(budgets::create))
        .route("/api/v1/budgets/{id}", delete(budgets::delete))
        .route("/api/v1/budgets/{id}/status", get(budgets::status))
        .route("/api/v1/users", get(users::list))
        .route("/api/v1/users/{id}", get(users::get).patch(users::patch))
        .route("/api/v1/users/{id}/offboard", post(users::offboard))
        .route("/api/v1/groups", get(groups::list).post(groups::create))
        .route("/api/v1/groups/{name}", delete(groups::delete))
        .route(
            "/api/v1/groups/{name}/members/{user}",
            put(groups::add_member).delete(groups::remove_member),
        )
        .route("/api/v1/local-accounts", post(local_accounts::create))
        .route(
            "/api/v1/local-accounts/{id}",
            delete(local_accounts::delete),
        )
        .route(
            "/api/v1/local-accounts/{id}/reset",
            post(local_accounts::reset),
        )
        .route("/api/v1/connectors", get(connectors::list))
        .route(
            "/api/v1/connectors/{id}",
            put(connectors::put).delete(connectors::delete),
        )
        .route(
            "/api/v1/audit-keys",
            get(audit_keys::list).post(audit_keys::create),
        )
        .route("/api/v1/audit-keys/{id}/revoke", post(audit_keys::revoke))
        .route("/api/v1/signing-keys/rotate", post(signing_keys::rotate))
        .route(
            "/api/v1/key-settings",
            get(key_settings::get).put(key_settings::put),
        )
        .route(
            "/api/v1/sign-in-settings",
            get(sign_in_settings::get).put(sign_in_settings::put),
        )
        .route(
            "/api/v1/log-level",
            get(audit_settings::get_log_level).put(audit_settings::put_log_level),
        )
        .route(
            "/api/v1/audit-retention",
            get(audit_settings::get_audit_retention).put(audit_settings::put_audit_retention),
        )
        .route(
            "/api/v1/legal-hold",
            get(audit_settings::get_legal_hold).put(audit_settings::put_legal_hold),
        )
        .route(
            "/api/v1/mcp-settings",
            get(mcp_settings::get).put(mcp_settings::put),
        )
        .route(
            "/api/v1/package-registries",
            get(package_registries::get).put(package_registries::put),
        )
        .route(
            "/api/v1/catalog-sources",
            get(catalog_sources::list).post(catalog_sources::create),
        )
        .route(
            "/api/v1/catalog-sources/import-obot",
            post(catalog_sources::import_obot),
        )
        .route(
            "/api/v1/catalog-sources/{name}",
            get(catalog_sources::get)
                .patch(catalog_sources::update)
                .delete(catalog_sources::delete),
        )
        .route(
            "/api/v1/catalog-sources/{name}/sync",
            post(catalog_sources::sync),
        )
        .route(
            "/api/v1/catalog-sources/{name}/syncs/latest",
            get(catalog_sources::latest_sync),
        )
        .route(
            "/api/v1/catalog-sources/{name}/apply",
            post(catalog_sources::apply),
        )
        .route(
            "/api/v1/catalog-sources/{name}/vmcps",
            get(obot_vmcps::list),
        )
        .route(
            "/api/v1/catalog-sources/{name}/vmcps/{key}/environment",
            post(obot_vmcps::create),
        )
        .route(
            "/api/v1/catalog/mcp-servers/{source}/{name}/oauth-client",
            put(connections::put_client).delete(connections::delete_client),
        )
        .route(
            "/api/v1/catalog/a2a-agents/{source}/{name}/credential",
            put(catalog_entries::put_agent_credential)
                .delete(catalog_entries::delete_agent_credential),
        )
        .route("/api/v1/catalog/{kind}", get(catalog_entries::list))
        .route(
            "/api/v1/catalog/{kind}/{source}/{name}",
            get(catalog_entries::get).patch(catalog_entries::patch),
        )
        .route(
            "/api/v1/catalog/{kind}/{source}/{name}/files/{*path}",
            get(catalog_entries::file),
        )
        .route(
            "/api/v1/catalog/{kind}/{source}/{name}/quarantine",
            post(catalog_entries::quarantine).delete(catalog_entries::lift),
        )
        .route(
            "/api/v1/registry-credentials",
            get(registry_credentials::list),
        )
        .route(
            "/api/v1/registry-credentials/{host}",
            put(registry_credentials::put).delete(registry_credentials::delete),
        )
        .route(
            "/api/v1/webhooks",
            get(webhooks::list).post(webhooks::create),
        )
        .route(
            "/api/v1/webhooks/{id}",
            get(webhooks::get)
                .patch(webhooks::update)
                .delete(webhooks::delete),
        )
        .route(
            "/api/v1/webhooks/{id}/rotate-secret",
            post(webhooks::rotate_secret),
        )
        .route("/api/v1/webhooks/{id}/test", post(webhooks::test))
        .route(
            "/api/v1/webhooks/{id}/deliveries",
            get(webhooks::deliveries),
        )
        .route(
            "/api/v1/webhooks/{id}/deliveries/{delivery}/redeliver",
            post(webhooks::redeliver),
        )
        .route_layer(middleware::from_fn_with_state(state.clone(), require_admin));
    let internal = Router::new()
        .route("/internal/gateway/config", get(gateway::config))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_gateway,
        ));
    me.merge(audits)
        .merge(agents)
        .merge(machines)
        .merge(admin)
        .merge(internal)
        .with_state(state)
}

/// Every error answer: `{"error": <code>, "message": ..., "fields"?: [...]}`.
#[derive(Debug)]
pub enum ApiError {
    /// No usable credential; the message says what to send.
    Unauthorized(String),
    /// Signed in, but not an admin.
    Forbidden,
    /// Signed in and allowed to see the thing, but not to do this to it; the
    /// message says what is needed.
    Denied(String),
    NotFound,
    BadRequest(String),
    /// A page's cursor that is broken, or another query's.
    InvalidCursor,
    Validation(Vec<FieldError>),
    Conflict(String),
    InUse(String),
    /// Something Sekisho depends on, such as Dex, can't be reached.
    Unavailable(String),
    Internal,
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::NotFound => ApiError::NotFound,
            StoreError::Conflict(m) => ApiError::Conflict(m),
            StoreError::InUse(m) => ApiError::InUse(m),
            StoreError::Validation(f) => ApiError::Validation(f),
            // Details go to the log, not to the client.
            StoreError::Db(_) | StoreError::Secret(_) => {
                tracing::error!(error = %e, "request failed");
                ApiError::Internal
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            ApiError::Unauthorized(m) => (StatusCode::UNAUTHORIZED, "unauthorized", m.clone()),
            ApiError::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "only admins may do this".to_owned(),
            ),
            ApiError::Denied(m) => (StatusCode::FORBIDDEN, "forbidden", m.clone()),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found", "not found".to_owned()),
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, "bad_request", m.clone()),
            ApiError::InvalidCursor => (
                StatusCode::BAD_REQUEST,
                "invalid_cursor",
                "this cursor isn't one of this query's pages; start again without it".to_owned(),
            ),
            ApiError::Validation(_) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "validation",
                "some fields are invalid".to_owned(),
            ),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, "conflict", m.clone()),
            ApiError::InUse(m) => (
                StatusCode::CONFLICT,
                "in_use",
                format!("still in use by {m}"),
            ),
            ApiError::Unavailable(m) => (StatusCode::SERVICE_UNAVAILABLE, "unavailable", m.clone()),
            ApiError::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal error; see the server log".to_owned(),
            ),
        };
        let mut body = json!({ "error": code, "message": message });
        if let ApiError::Validation(fields) = &self {
            body["fields"] = fields
                .iter()
                .map(|f| json!({ "field": f.field, "message": f.message }))
                .collect();
        }
        let mut response = (status, Json(body)).into_response();
        // A write refused for what it would let a key do is recorded by the
        // check in front of the handler (D359); the answer is as it was.
        if let ApiError::Validation(fields) = &self
            && let Some(code) = fields.iter().find_map(|f| f.code)
        {
            response.extensions_mut().insert(RefusedFor(code));
        }
        if status == StatusCode::UNAUTHORIZED {
            // RFC 6750 section 3.
            response.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static("Bearer realm=\"sekisho\""),
            );
        }
        response
    }
}

/// Who acts, for what a handler records (D358): the signed-in person the check
/// in front let through, with their session, or the audit key. It works only on
/// the routes that check one of these.
impl FromRequestParts<AppState> for AuditContext {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let (actor, credential) = if let Some(caller) = parts.extensions.get::<Caller>() {
            (person(&caller.user), session_credential(caller.session))
        } else if let Some(AuditCaller::Key(key)) = parts.extensions.get::<AuditCaller>() {
            audit_key_actor(key)
        } else {
            tracing::error!("a handler that records who acts isn't behind a sign-in check");
            return Err(ApiError::Internal);
        };
        let context = api_context(
            &parts.headers,
            &parts.extensions,
            state.trusted_proxies(),
            "api",
        );
        let mut acting = audit_context(actor, &context);
        acting.credential = Some(credential);
        Ok(acting)
    }
}

/// `Json<T>` whose rejections are JSON `bad_request` answers.
pub(crate) struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(value)| ApiJson(value))
            .map_err(|e| ApiError::BadRequest(e.body_text()))
    }
}

/// Collects field errors while converting a request body.
#[derive(Default)]
pub(crate) struct Fields(Vec<FieldError>);

impl Fields {
    pub(crate) fn push(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.0.push(FieldError::new(field, message));
    }

    /// The value, or `None` after recording why it is invalid.
    pub(crate) fn check<T, E: Display>(&mut self, field: &str, result: Result<T, E>) -> Option<T> {
        result.map_err(|e| self.push(field, e.to_string())).ok()
    }

    /// A value that must be present.
    pub(crate) fn required(&mut self, field: &str, value: Option<String>) -> Option<String> {
        if value.as_deref().is_none_or(|v| v.trim().is_empty()) {
            self.push(field, "required");
            return None;
        }
        value
    }

    /// `Validation` with everything collected (call when a value is missing).
    pub(crate) fn fail(self) -> ApiError {
        ApiError::Validation(self.0)
    }

    pub(crate) fn finish(self) -> Result<(), ApiError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(self.fail())
        }
    }
}

/// Tells a present `null` (`Some(None)`) from an absent field (`None`,
/// with `#[serde(default)]`) in `Option<Option<T>>` fields.
pub(crate) fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    /// The store's coded refusal of a write is marked for the record; the
    /// code is not part of the answer.
    #[tokio::test]
    async fn a_coded_validation_is_marked_for_the_record() {
        let field = |code| FieldError {
            field: "mcp_servers".into(),
            message: "too many tools".into(),
            code,
        };
        let coded = ApiError::Validation(vec![field(Some("key_limits"))]).into_response();
        assert_eq!(
            coded.extensions().get::<RefusedFor>().map(|r| r.0),
            Some("key_limits")
        );
        let plain = ApiError::Validation(vec![field(None)]).into_response();
        assert!(plain.extensions().get::<RefusedFor>().is_none());
        let body = axum::body::to_bytes(coded.into_body(), 4096).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("key_limits"));
    }
}
