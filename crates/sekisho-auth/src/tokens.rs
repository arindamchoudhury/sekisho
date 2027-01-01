//! The token endpoint (authorisation codes, device codes, refresh tokens and
//! the CLI's exchange, [`crate::exchange`]) and RFC 7009 revocation.
//!
//! Every refresh re-checks the person at Dex while the session's row is
//! locked, then rotates the refresh token. Errors are RFC 6749 JSON, never
//! cached.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Extensions, HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use sekisho_core::audit::{Actor, AuditContext};
use sekisho_core::delegated_token;
use sekisho_core::routes::parse_mcp_resource;
use sekisho_core::session_token::{
    AUDIENCE, SessionClaims, SigningKey, issue, looks_like_jwt, unverified_audience, verify,
    verify_for_resource,
};
use sekisho_store::{CodeGrant, RefreshCheck, Session, StoreError};
use serde_json::{Value, json};
use time::OffsetDateTime;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::AuthState;
use crate::clients::{
    self, AUTHORIZATION_CODE, Client, ClientError, DEVICE_CODE, REFRESH_TOKEN, TOKEN_EXCHANGE,
};
use crate::consent::may_use;
use crate::device;
use crate::exchange;
use crate::limits::too_many;
use crate::oauth::{Params, s256};
use crate::refusals::{
    ACCESS_REFUSED, AUTH_REFUSED, REFRESH_REFUSED, Refusals, known, session_credential, visitor,
};
use crate::revalidate::{Revalidation, record, revalidate_session};

/// An RFC 6749 error answer.
pub(crate) fn oauth_error(status: StatusCode, error: &str, description: Option<&str>) -> Response {
    let mut body = json!({ "error": error });
    if let Some(d) = description {
        body["error_description"] = Value::from(d);
    }
    no_store(status, body)
}

pub(crate) fn no_store(status: StatusCode, body: Value) -> Response {
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::PRAGMA, "no-cache"),
        ],
        Json(body),
    )
        .into_response()
}

pub(crate) fn invalid_request(description: &str) -> Response {
    oauth_error(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        Some(description),
    )
}

pub(crate) fn invalid_grant() -> Response {
    oauth_error(StatusCode::BAD_REQUEST, "invalid_grant", None)
}

pub(crate) fn server_error(e: &StoreError) -> Response {
    error!(error = %e, "the store failed at the token endpoint");
    oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", None)
}

fn unavailable(description: &str) -> Response {
    oauth_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "temporarily_unavailable",
        Some(description),
    )
}

/// The request's form parameters, or the `invalid_request` description.
pub(crate) fn form(headers: &HeaderMap, body: &[u8]) -> Result<Params, String> {
    let is_form = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| {
            v.trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
        });
    if !is_form {
        return Err("send the parameters as application/x-www-form-urlencoded".to_owned());
    }
    Params::parse(body).map_err(|name| format!("{name} is given twice"))
}

/// A verifier as RFC 7636 section 4.1 allows: 43 to 128 unreserved
/// characters.
fn is_verifier(s: &str) -> bool {
    (43..=128).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~'))
}

/// Whether a code's grant holds for this exchange: the same client and
/// redirect URI, and the verifier of its challenge.
fn grant_holds(grant: &CodeGrant, client_id: &str, redirect_uri: &str, verifier: &str) -> bool {
    grant.client_id == client_id
        && grant.redirect_uri == redirect_uri
        && is_verifier(verifier)
        && s256(verifier) == grant.code_challenge
}

/// Why no key can sign a token now.
pub(crate) enum NoKey {
    /// None has been made yet: the server makes one before it listens.
    NotYet,
    Failed(StoreError),
}

impl NoKey {
    pub(crate) fn answer(&self) -> Response {
        match self {
            Self::NotYet => {
                error!("no signing key signs yet");
                unavailable("Sekisho has no signing key yet")
            }
            Self::Failed(e) => server_error(e),
        }
    }
}

/// The key that signs at `now`.
pub(crate) async fn signing_key(
    state: &AuthState,
    now: OffsetDateTime,
) -> Result<SigningKey, NoKey> {
    match state.store.active_signing_key(&state.secret_box, now).await {
        Ok(Some(key)) => Ok(key),
        Ok(None) => Err(NoKey::NotYet),
        Err(e) => Err(NoKey::Failed(e)),
    }
}

pub(crate) fn invalid_target() -> Response {
    oauth_error(
        StatusCode::BAD_REQUEST,
        "invalid_target",
        Some("the resource isn't the one this sign-in is for"),
    )
}

/// Whether the request names no other resource than the sign-in's: it may
/// leave it out, but not change it (RFC 8707).
pub(crate) fn same_resource(params: &Params, bound: Option<&str>) -> bool {
    match params.resource() {
        Ok(None) => true,
        Ok(asked) => asked == bound,
        Err(()) => false,
    }
}

/// Whether the person may still use the environment the tokens are for.
/// Sekisho's own tokens are for none.
async fn still_allowed(
    state: &AuthState,
    user: Uuid,
    resource: Option<&str>,
) -> Result<bool, StoreError> {
    let Some(resource) = resource else {
        return Ok(true);
    };
    match parse_mcp_resource(state.cache.gateway_url(), resource) {
        Some(env) => may_use(&state.store, user, &env).await,
        None => Ok(false),
    }
}

/// The token answer: a new access token for the session, which never outlives
/// it, and its refresh token.
pub(crate) fn tokens(
    state: &AuthState,
    key: &SigningKey,
    session: &Session,
    refresh_token: &str,
    now: OffsetDateTime,
) -> Response {
    let exp = (now + state.access_lifetime).min(session.absolute_expires_at);
    let (iat, exp) = (now.unix_timestamp(), exp.unix_timestamp());
    let claims = SessionClaims {
        iss: state.issuer(),
        sub: session.user_id.to_string(),
        aud: session.resource.as_deref().unwrap_or(AUDIENCE).to_owned(),
        sid: session.id.to_string(),
        client_id: session.client_id.clone(),
        iat,
        exp,
    };
    no_store(
        StatusCode::OK,
        json!({
            "access_token": issue(key, &claims),
            "token_type": "Bearer",
            "expires_in": exp - iat,
            "refresh_token": refresh_token,
        }),
    )
}

/// The request's client, or the answer refusing it.
pub(crate) async fn client_of(state: &AuthState, params: &Params) -> Result<Client, Box<Response>> {
    let unknown = || {
        oauth_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            Some("unknown client"),
        )
    };
    let Some(id) = params.get("client_id") else {
        return Err(Box::new(unknown()));
    };
    match clients::resolve(state, id).await {
        Ok(Some(client)) => Ok(client),
        Ok(None) => Err(Box::new(unknown())),
        Err(ClientError::Store(e)) => Err(Box::new(server_error(&e))),
        Err(ClientError::Unavailable(why)) => {
            warn!(%why, "couldn't look up a client");
            Err(Box::new(unavailable(
                "Sekisho couldn't read the client's metadata document",
            )))
        }
        Err(ClientError::Refused(why)) => {
            warn!(%why, "refused a client");
            Err(Box::new(unknown()))
        }
    }
}

/// Marks an error answer that is no failure of the client's.
#[derive(Clone)]
pub(crate) struct NotAFailure;

/// `POST /oauth/token`. Only failures count against the address's limit
/// (D404): not what worked, a device's wait, Sekisho's own trouble, or a
/// client that hung up.
pub(crate) async fn token(
    State(state): State<AuthState>,
    headers: HeaderMap,
    extensions: Extensions,
    body: Bytes,
) -> Response {
    let refusals = Refusals::new(&state, &headers, &extensions);
    let params = form(&headers, &body);
    let limit = &state.mcp.limits.token_failure;
    let held = match limit.hold(refusals.client_address(), state.now()) {
        Ok(held) => held,
        Err(seconds) => {
            // A device stops at any other error (RFC 8628 section 3.5).
            let polls = matches!(&params, Ok(p) if p.get("grant_type") == Some(DEVICE_CODE));
            let error = if polls {
                "slow_down"
            } else {
                "temporarily_unavailable"
            };
            let why = "too many failed requests from this address; try again later";
            return too_many(error, why, seconds);
        }
    };
    let answer = match params {
        Ok(params) => answer(&state, &refusals, &params).await,
        Err(why) => invalid_request(&why),
    };
    let status = answer.status();
    if !status.is_success()
        && !status.is_server_error()
        && answer.extensions().get::<NotAFailure>().is_none()
    {
        held.keep();
    }
    answer
}

async fn answer(state: &AuthState, refusals: &Refusals<'_>, params: &Params) -> Response {
    let client = match client_of(state, params).await {
        Ok(client) => client,
        Err(refusal) => {
            refusals.unknown_client(refusal.status()).await;
            return *refusal;
        }
    };
    let client = &client;
    let Some(grant_type) = params.get("grant_type") else {
        return invalid_request("grant_type is missing");
    };
    if !matches!(
        grant_type,
        AUTHORIZATION_CODE | REFRESH_TOKEN | DEVICE_CODE | TOKEN_EXCHANGE
    ) {
        return oauth_error(StatusCode::BAD_REQUEST, "unsupported_grant_type", None);
    }
    if !client.allows(grant_type) {
        refusals
            .record(ACCESS_REFUSED, "unauthorized_client", None, None)
            .await;
        return oauth_error(StatusCode::BAD_REQUEST, "unauthorized_client", None);
    }
    match grant_type {
        AUTHORIZATION_CODE => redeem_code(state, refusals, client, params).await,
        DEVICE_CODE => device::redeem(state, refusals, client, params).await,
        TOKEN_EXCHANGE => exchange::redeem(state, refusals, params).await,
        _ => refresh(state, refusals, client, params).await,
    }
}

/// An authorisation code for a new session.
async fn redeem_code(
    state: &AuthState,
    refusals: &Refusals<'_>,
    client: &Client,
    params: &Params,
) -> Response {
    let (Some(code), Some(redirect_uri), Some(verifier)) = (
        params.get("code"),
        params.get("redirect_uri"),
        params.get("code_verifier"),
    ) else {
        return invalid_request("code, redirect_uri and code_verifier are required");
    };
    let now = state.now();
    // Whoever holds a stolen code is unknown: ending the session it opened is
    // Sekisho's doing.
    let system = refusals.context(Actor::system(), None);
    // Taking the code uses it up, whatever follows.
    let grant = match state.store.take_code(code, now, &system).await {
        Ok(Some(grant)) => grant,
        Ok(None) => {
            // A code used before has ended its session; say whose it was.
            let used = state.store.used_code(code).await.ok().flatten();
            let (user, session) = used.map_or((None, None), |(u, s)| (Some(u), s));
            refusals
                .record(AUTH_REFUSED, "invalid_grant", user, session)
                .await;
            return invalid_grant();
        }
        Err(e) => return server_error(&e),
    };
    let user = Some(grant.user);
    if !grant_holds(&grant, &client.id, redirect_uri, verifier) {
        refusals
            .record(AUTH_REFUSED, "invalid_grant", user, None)
            .await;
        return invalid_grant();
    }
    if !same_resource(params, grant.resource.as_deref()) {
        refusals
            .record(ACCESS_REFUSED, "invalid_target", user, None)
            .await;
        return invalid_target();
    }
    let person = match state.store.user(&grant.user).await {
        Ok(found) if found.disabled_at.is_none() => Actor::person(found.id, found.email),
        Ok(_) | Err(StoreError::NotFound) => {
            refusals
                .record(AUTH_REFUSED, "user_disabled", user, None)
                .await;
            return invalid_grant();
        }
        Err(e) => return server_error(&e),
    };
    match still_allowed(state, grant.user, grant.resource.as_deref()).await {
        Ok(true) => {}
        Ok(false) => {
            refusals
                .record(ACCESS_REFUSED, "no_access", user, None)
                .await;
            return invalid_grant();
        }
        Err(e) => return server_error(&e),
    }
    let key = match signing_key(state, now).await {
        Ok(key) => key,
        Err(no_key) => return no_key.answer(),
    };
    let ctx = refusals.context(person, None);
    let resource = grant.resource.as_deref();
    let (session, refresh_token) = match state
        .store
        .create_session_for(grant.user, &client.id, resource, now, &ctx)
        .await
    {
        Ok(created) => created,
        Err(e) => return server_error(&e),
    };
    match state
        .store
        .record_code_session(code, session.id, now, &system)
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            warn!(user = %grant.user, "an authorisation code came back while it was redeemed: its session has ended");
            refusals
                .record(AUTH_REFUSED, "invalid_grant", user, Some(session.id))
                .await;
            return invalid_grant();
        }
        Err(e) => return server_error(&e),
    }
    info!(user = %grant.user, session = %session.id, "opened a session");
    tokens(state, &key, &session, &refresh_token, now)
}

/// A refresh token for a new access token: the person is re-checked at Dex
/// and the refresh token rotates.
async fn refresh(
    state: &AuthState,
    refusals: &Refusals<'_>,
    client: &Client,
    params: &Params,
) -> Response {
    let Some(presented) = params.get("refresh_token") else {
        return invalid_request("refresh_token is missing");
    };
    let system = refusals.context(Actor::system(), None);
    let lock = match state
        .store
        .begin_refresh(presented, &client.id, state.now(), &system)
        .await
    {
        Ok(RefreshCheck::Live(lock)) => lock,
        Ok(RefreshCheck::ReusedInGrace) => {
            refused_refresh(state, refusals, presented, "refresh_reused").await;
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "invalid_grant",
                Some("refresh token rotation in progress"),
            );
        }
        Ok(RefreshCheck::Reused) => {
            info!("a rotated refresh token came back: its session has ended");
            refused_refresh(state, refusals, presented, "refresh_reused").await;
            return invalid_grant();
        }
        Ok(RefreshCheck::Ended) => {
            refused_refresh(state, refusals, presented, "session_ended").await;
            return invalid_grant();
        }
        Ok(RefreshCheck::Expired) => {
            refused_refresh(state, refusals, presented, "session_expired").await;
            return invalid_grant();
        }
        Ok(RefreshCheck::Unknown | RefreshCheck::OtherClient) => {
            refused_refresh(state, refusals, presented, "invalid_grant").await;
            return invalid_grant();
        }
        Err(e) => return server_error(&e),
    };
    let (user, held) = (lock.session().user_id, lock.session().id);
    let refused = async |reason: &'static str| {
        refusals
            .record(REFRESH_REFUSED, reason, Some(user), Some(held))
            .await;
    };
    // Dropping the lock rotates nothing.
    if !same_resource(params, lock.session().resource.as_deref()) {
        refused("invalid_target").await;
        return invalid_target();
    }
    if let Err(no_key) = signing_key(state, state.now()).await {
        return no_key.answer();
    }
    let (mut lock, identity) = match revalidate_session(state, lock).await {
        Ok(confirmed) => confirmed,
        Err(Revalidation::Refused) => {
            refused("idp_refused").await;
            return invalid_grant();
        }
        Err(Revalidation::Disabled) => {
            refused("user_disabled").await;
            return invalid_grant();
        }
        Err(Revalidation::Unreachable | Revalidation::Unavailable) => {
            refused("unavailable").await;
            return unavailable("the identity provider can't be asked right now; try again");
        }
        Err(Revalidation::Internal) => {
            return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", None);
        }
    };
    // Dex may have taken seconds: issue at the time of answering.
    let now = state.now();
    // The session's time may have run out meanwhile. What Dex said about the
    // person is stored at their next sign-in.
    if lock.session().absolute_expires_at <= now {
        if let Err(e) = lock.end("absolute_limit", now, &system).await {
            return server_error(&e);
        }
        if let Err(e) = lock.commit().await {
            return server_error(&e);
        }
        refused("session_expired").await;
        return invalid_grant();
    }
    let key = match signing_key(state, now).await {
        Ok(key) => key,
        Err(no_key) => return no_key.answer(),
    };
    let session = lock.session().clone();
    let refresh_token = match lock.rotate(now).await {
        Ok(token) => token,
        Err(e) => return server_error(&e),
    };
    if let Err(e) = lock.commit().await {
        return server_error(&e);
    }
    // Only now, with the session's row let go: storing who Dex confirmed
    // locks the person's row. A person disabled or refused meanwhile has had
    // this session ended.
    match record(state, session.user_id, identity).await {
        Ok(()) => {}
        Err(Revalidation::Refused) => {
            refused("idp_refused").await;
            return invalid_grant();
        }
        Err(Revalidation::Disabled) => {
            refused("user_disabled").await;
            return invalid_grant();
        }
        Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", None),
    }
    // After `record`, so the groups Dex just confirmed are the ones checked.
    match still_allowed(state, session.user_id, session.resource.as_deref()).await {
        Ok(true) => {}
        Ok(false) => {
            refused("no_access").await;
            return invalid_grant();
        }
        Err(e) => return server_error(&e),
    }
    tokens(state, &key, &session, &refresh_token, now)
}

/// Records a refresh token refused before its session was locked, naming the
/// session it belongs to where Sekisho knows it.
async fn refused_refresh(
    state: &AuthState,
    refusals: &Refusals<'_>,
    presented: &str,
    reason: &'static str,
) {
    let session = state.store.refresh_session(presented).await.ok().flatten();
    refusals
        .record(
            REFRESH_REFUSED,
            reason,
            session.as_ref().map(|s| s.user_id),
            session.as_ref().map(|s| s.id),
        )
        .await;
}

/// `POST /oauth/revoke` (RFC 7009): a refresh token, an access token or a
/// delegated token (D342) ends its session. Unknown tokens, and tokens of
/// another client, are answered 200 too.
pub(crate) async fn revoke(
    State(state): State<AuthState>,
    headers: HeaderMap,
    extensions: Extensions,
    body: Bytes,
) -> Response {
    let params = match form(&headers, &body) {
        Ok(params) => params,
        Err(why) => return invalid_request(&why),
    };
    let ctx = visitor(&state, &headers, &extensions);
    let Some(token) = params.get("token") else {
        return invalid_request("token is missing");
    };
    let revoked = match params.get("client_id") {
        None => Ok(()),
        Some(client) if looks_like_jwt(token) => revoke_access(&state, client, token, &ctx).await,
        Some(client) => state
            .store
            .end_session_by_refresh(token, client, state.now(), &ctx)
            .await
            .map(|ended| {
                if ended {
                    info!("a session was revoked by its refresh token");
                }
            }),
    };
    match revoked {
        Ok(()) => (StatusCode::OK, [(header::CACHE_CONTROL, "no-store")]).into_response(),
        Err(e) => server_error(&e),
    }
}

/// Whose session a token works in, and the client it was issued to.
struct Issued {
    client: String,
    person: String,
    session: String,
}

/// Reads a token that Sekisho signed and that hasn't expired: a delegated one,
/// Sekisho's own, or one bound to an MCP endpoint of this install.
fn issued_to(state: &AuthState, token: &str, now: OffsetDateTime) -> Option<Issued> {
    let key = |kid: &str| state.cache.public_key(kid);
    let issuer = state.issuer();
    let gateway = state.cache.gateway_url();
    if delegated_token::is_delegated(token) {
        let claims = delegated_token::verify(token, key, &issuer, gateway, now, None).ok()?;
        return Some(Issued {
            // It names no client: only the CLI is ever issued one.
            client: clients::CLI.to_owned(),
            // `sub` is the agent; the session is the person's.
            person: claims.act.sub,
            session: claims.sid,
        });
    }
    let resource =
        unverified_audience(token).filter(|aud| parse_mcp_resource(gateway, aud).is_some());
    let claims = match resource {
        Some(resource) => verify_for_resource(token, key, &issuer, &resource, now),
        None => verify(token, key, &issuer, now),
    }
    .ok()?;
    Some(Issued {
        client: claims.client_id,
        person: claims.sub,
        session: claims.sid,
    })
}

/// Ends the session of an access token, or of a delegated one, that Sekisho
/// issued to `client_id`. A token that fails verification, or has expired,
/// ends nothing.
async fn revoke_access(
    state: &AuthState,
    client_id: &str,
    token: &str,
    ctx: &AuditContext,
) -> Result<(), StoreError> {
    let now = state.now();
    let Some(issued) = issued_to(state, token, now) else {
        return Ok(());
    };
    if issued.client != client_id {
        return Ok(());
    }
    let (Ok(session), Ok(user)) = (
        issued.session.parse::<Uuid>(),
        issued.person.parse::<Uuid>(),
    ) else {
        return Ok(());
    };
    let ctx = AuditContext {
        credential: Some(session_credential(session)),
        ..known(state, user, ctx).await
    };
    if state
        .store
        .end_session(&session, "revoked", now, &ctx)
        .await?
    {
        info!(%session, "a session was revoked by one of its tokens");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(verifier: &str) -> CodeGrant {
        CodeGrant {
            client_id: clients::CLI.to_owned(),
            redirect_uri: "http://127.0.0.1:9/cb".to_owned(),
            code_challenge: s256(verifier),
            user: Uuid::nil(),
            resource: None,
        }
    }

    #[test]
    fn a_grant_holds_only_for_its_client_redirect_and_verifier() {
        let verifier = "a".repeat(43);
        let g = grant(&verifier);
        assert!(grant_holds(
            &g,
            clients::CLI,
            "http://127.0.0.1:9/cb",
            &verifier
        ));
        assert!(!grant_holds(
            &g,
            "sekisho-ui",
            "http://127.0.0.1:9/cb",
            &verifier
        ));
        assert!(!grant_holds(
            &g,
            clients::CLI,
            "http://127.0.0.1:10/cb",
            &verifier
        ));
        assert!(!grant_holds(
            &g,
            clients::CLI,
            "http://127.0.0.1:9/cb",
            &"b".repeat(43)
        ));
        // The right challenge for a verifier RFC 7636 doesn't allow.
        for bad in [
            "a".repeat(42),
            "a".repeat(129),
            format!("{}+", "a".repeat(42)),
        ] {
            let g = grant(&bad);
            assert!(
                !grant_holds(&g, clients::CLI, "http://127.0.0.1:9/cb", &bad),
                "{bad}"
            );
        }
        let edge = format!("{}-._~", "a".repeat(124));
        assert!(grant_holds(
            &grant(&edge),
            clients::CLI,
            "http://127.0.0.1:9/cb",
            &edge
        ));
    }
}
