//! What the record of a refusal (D354, D359) says of a request that reaches
//! Sekisho itself: the sign-in routes here, and the admin API.

use std::net::SocketAddr;

use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap, StatusCode};
use ipnet::IpNet;
use sekisho_core::audit::{Actor, Credential, CredentialKind};
use sekisho_core::client_address::client_address;
use sekisho_hooks::authz::refusal;
use sekisho_hooks::context::{RequestContext, request_context};
use uuid::Uuid;

use crate::AuthState;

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

/// A credential that didn't authenticate.
pub(crate) const AUTH_REFUSED: &str = "auth.refused";
/// An authenticated caller refused.
pub(crate) const ACCESS_REFUSED: &str = "access.refused";
pub(crate) const REFRESH_REFUSED: &str = "token.refresh_refused";
pub(crate) const EXCHANGE_REFUSED: &str = "token.exchange_refused";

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
            context: api_context(headers, extensions, trusted, "oauth"),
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
        let credential = session.map(|session| Credential {
            kind: CredentialKind::Session,
            id: session.to_string(),
        });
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
