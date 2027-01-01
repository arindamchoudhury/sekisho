//! What the record of a refusal (D354, D359) says of a request that reaches
//! Sekisho itself: the sign-in routes here, and the admin API.

use std::net::{IpAddr, SocketAddr};

use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap, StatusCode};
use ipnet::IpNet;
use sekisho_core::audit::{
    Actor, ActorKind, AuditContext, AuditEvent, Credential, CredentialKind, Outcome, URL_MAX, cut,
};
use sekisho_core::client_address::client_address;
use sekisho_hooks::authz::refusal;
use sekisho_hooks::context::{RequestContext, request_context};
use serde_json::json;
use uuid::Uuid;

use crate::AuthState;

/// What the records of these pages call their route.
const ROUTE: &str = "oauth";

/// What a request says of its client. Its address is the connection's, or the
/// one a trusted proxy names (D277); a request served without connection
/// information has none.
pub fn api_context(
    headers: &HeaderMap,
    extensions: &Extensions,
    trusted: &[IpNet],
    route: &'static str,
) -> RequestContext {
    let mut context = request_context(headers, &[], route);
    // No gateway is in front to name the peer: a header that does is the
    // client's own words.
    context.client_address =
        extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(peer)| {
                let lines: Vec<_> = headers
                    .get_all("x-forwarded-for")
                    .iter()
                    .map(|value| String::from_utf8_lossy(value.as_bytes()))
                    .collect();
                let lines: Vec<&str> = lines.iter().map(AsRef::as_ref).collect();
                client_address(peer.ip(), &lines, trusted)
            });
    context
}

/// Who acts, for what the store records with a change (D358): `actor`, from
/// the client [`api_context`] read.
pub fn audit_context(actor: Actor, context: &RequestContext) -> AuditContext {
    AuditContext {
        actor,
        credential: None,
        client_address: context.client_address,
        user_agent: context.user_agent.clone(),
        request_id: None,
    }
}

/// Whoever visits the sign-in pages: nobody, until they sign in.
pub(crate) fn visitor(
    state: &AuthState,
    headers: &HeaderMap,
    extensions: &Extensions,
) -> AuditContext {
    let context = api_context(headers, extensions, &state.mcp.trusted_proxies, ROUTE);
    audit_context(Actor::anonymous(), &context)
}

/// The same visit by `user`, who is known now.
pub(crate) async fn known(state: &AuthState, user: Uuid, ctx: &AuditContext) -> AuditContext {
    let actor = match state.store.user(&user).await {
        Ok(user) => Actor::person(user.id, user.email),
        // The person is known whether or not their name can be read.
        Err(_) => Actor {
            kind: ActorKind::Person,
            id: Some(user),
            name: None,
            on_behalf_of: None,
        },
    };
    ctx.acting(actor, None)
}

/// Records a sign-in that didn't succeed (`auth.failed`), with the flow and
/// the client it was for, where they are known.
pub(crate) fn sign_in_failed(
    state: &AuthState,
    reason: &'static str,
    of: Option<(&'static str, Option<&str>)>,
    ctx: &AuditContext,
) {
    let mut details = json!({});
    if let Some((flow, client_id)) = of {
        details["flow"] = flow.into();
        if let Some(client_id) = client_id {
            details["client_id"] = cut(client_id, URL_MAX).into();
        }
    }
    let event = ctx
        .event("auth.failed", Outcome::Failure, state.now())
        .with_reason(reason)
        .with_route(ROUTE)
        .with_details(details);
    state.audit.refused(event);
}

/// Records a client that got no approval (`account.client_denied`).
pub(crate) fn consent_refused(state: &AuthState, event: AuditEvent) {
    state.audit.refused(event.with_route(ROUTE));
}

/// A credential that didn't authenticate.
pub(crate) const AUTH_REFUSED: &str = "auth.refused";
/// An authenticated caller refused.
pub(crate) const ACCESS_REFUSED: &str = "access.refused";
pub(crate) const REFRESH_REFUSED: &str = "token.refresh_refused";
pub(crate) const EXCHANGE_REFUSED: &str = "token.exchange_refused";

pub(crate) fn session_credential(session: Uuid) -> Credential {
    Credential {
        kind: CredentialKind::Session,
        id: session.to_string(),
    }
}

/// Records the refusals of one request to the sign-in routes.
pub(crate) struct Refusals<'a> {
    state: &'a AuthState,
    context: RequestContext,
}

impl<'a> Refusals<'a> {
    pub fn new(state: &'a AuthState, headers: &HeaderMap, extensions: &Extensions) -> Self {
        let trusted = &state.mcp.trusted_proxies;
        Self {
            state,
            context: api_context(headers, extensions, trusted, ROUTE),
        }
    }

    /// The client's address, for its limits.
    pub fn client_address(&self) -> Option<IpAddr> {
        self.context.client_address
    }

    /// Who acts, for what the store records of this request.
    pub fn context(&self, actor: Actor, credential: Option<Credential>) -> AuditContext {
        AuditContext {
            credential,
            ..audit_context(actor, &self.context)
        }
    }

    /// Records a client [`client_of`](crate::tokens::client_of) didn't know;
    /// its other answers are failures, not refusals.
    pub async fn unknown_client(&self, answer: StatusCode) {
        if answer == StatusCode::UNAUTHORIZED {
            self.record(AUTH_REFUSED, "invalid_client", None, None)
                .await;
        }
    }

    /// One refusal. `user` and `session` are given only where Sekisho's own
    /// records name them for the credential presented.
    pub async fn record(
        &self,
        event: &'static str,
        reason: &'static str,
        user: Option<Uuid>,
        session: Option<Uuid>,
    ) {
        let actor = match user {
            Some(user) => match self.state.store.user(&user).await {
                Ok(user) => Actor::person(user.id, user.email),
                Err(_) => Actor::anonymous(),
            },
            None => Actor::anonymous(),
        };
        let credential = session.map(session_credential);
        let record = refusal(
            event,
            reason,
            &self.context,
            credential,
            actor,
            None,
            self.state.now(),
        );
        self.state.audit.refused(record);
    }
}
