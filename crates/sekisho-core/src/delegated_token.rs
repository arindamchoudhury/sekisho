//! Delegated tokens (D342): what a person who may Run an agent holds to work
//! as it, without a key.
//!
//! The person's session is exchanged (RFC 8693) for one of these. Its `sub` is
//! the **agent's** user ID, because the agent's access, limits and spend are
//! what apply; `act.sub` is the person, and `sid` their session, so every
//! request can ask whether both still hold. It names one environment and
//! lives an hour at most, and never past the session. Its audience is the
//! gateway.
//!
//! An ES384 JWT (D327) signed with the session keys. Its header `typ` is
//! [`TYP`], not `JWT` and not the caller token's, so [`session_token::verify`],
//! [`session_token::verify_for_resource`] and
//! [`caller_token::verify`](crate::caller_token::verify) refuse it whatever its
//! `aud` says, and [`verify`] refuses theirs. Only a path that asks for it
//! ([`is_delegated`], then [`verify`]) ever reads one.
//!
//! The claims are exactly [`DelegatedClaims`]: a token with another claim, a
//! missing `act`, or a person acting as themselves is refused.

use jsonwebtoken::{Header, Validation};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::caller_token::Actor;
use crate::keys::os_random;
use crate::names::EnvName;
use crate::session_token::{PublicKey, SigningKey, TokenError, pinned_key};

/// What sets it apart from every other token Sekisho signs: the header's
/// `typ`.
pub const TYP: &str = "sekisho-delegated+jwt";
/// The longest a delegated token lives.
pub const MAX_LIFETIME: Duration = Duration::HOUR;
/// How far ahead of this clock a token's `iat` and `nbf` may be: replicas'
/// clocks differ a little, and the token was made a moment ago by one of them.
const SKEW: Duration = Duration::seconds(5);

/// What a delegated token says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DelegatedClaims {
    /// `SEKISHO_PUBLIC_URL`.
    pub iss: String,
    /// The gateway's URL.
    pub aud: String,
    /// The agent's user ID.
    pub sub: String,
    /// The person acting as the agent.
    pub act: Actor,
    /// The person's session: when it ends, so does the token.
    pub sid: String,
    /// The one environment the token works in.
    pub env: String,
    pub iat: i64,
    pub nbf: i64,
    pub exp: i64,
    /// Unique to this token.
    pub jti: String,
}

impl DelegatedClaims {
    /// The claims for `person` acting as `agent` in `env` at `now`, in their
    /// session: valid from `now` until an hour on, or `session_ends` if that
    /// is sooner.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        issuer: &str,
        audience: &str,
        agent: &str,
        person: &str,
        session: &str,
        env: &str,
        now: OffsetDateTime,
        session_ends: OffsetDateTime,
    ) -> Self {
        let ends = (now + MAX_LIFETIME).min(session_ends);
        Self {
            iss: issuer.to_owned(),
            aud: audience.to_owned(),
            sub: agent.to_owned(),
            act: Actor {
                sub: person.to_owned(),
            },
            sid: session.to_owned(),
            env: env.to_owned(),
            iat: now.unix_timestamp(),
            nbf: now.unix_timestamp(),
            exp: ends.unix_timestamp(),
            jti: os_random::<16>()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        }
    }
}

/// Signs `claims` with `key`: header `alg` of the key's algorithm, `typ:`
/// [`TYP`] and the key's `kid`.
pub fn issue(key: &SigningKey, claims: &DelegatedClaims) -> String {
    let mut header = Header::new(key.alg().jwt());
    header.typ = Some(TYP.to_owned());
    header.kid = Some(key.kid().to_owned());
    jsonwebtoken::encode(&header, claims, &key.encoding_key())
        .expect("a signing key always signs, and the claims always serialize")
}

/// Whether the token's header says it is a delegated token, **unverified**:
/// only for choosing which verifier to give it to.
pub fn is_delegated(token: &str) -> bool {
    jsonwebtoken::decode_header(token)
        .ok()
        .is_some_and(|header| header.typ.as_deref() == Some(TYP))
}

/// When a delegated token says it ends (its `exp`, Unix seconds),
/// **unverified**: for the CLI to know when to ask for another, never for a
/// decision about what the token may do.
pub fn unverified_expiry(token: &str) -> Option<i64> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()?
        .get("exp")?
        .as_i64()
}

/// Checks a delegated token at `now`. `key` finds a published key by kid.
///
/// Only `typ` [`TYP`], signed with the algorithm of the key the `kid` names
/// (never the token's say-so, RFC 8725); `iss` exactly as expected and `aud`
/// exactly `audience` (the gateway); `exp` after `now` with no leeway; a life
/// of an hour at most; `nbf` and `iat` not ahead of this clock by more than a
/// few seconds; an agent, a person and a session that are IDs, the person
/// not the agent; an environment name; and, when the verifier knows when the
/// person's session ends (`session_end`), no `exp` after it.
pub fn verify(
    token: &str,
    key: impl Fn(&str) -> Option<PublicKey>,
    issuer: &str,
    audience: &str,
    now: OffsetDateTime,
    session_end: Option<OffsetDateTime>,
) -> Result<DelegatedClaims, TokenError> {
    let public = pinned_key(token, TYP, key)?;
    let mut validation = Validation::new(public.alg.jwt());
    validation.leeway = 0;
    // Checked below against `now`, not the system clock.
    validation.validate_exp = false;
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[audience]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let claims =
        jsonwebtoken::decode::<DelegatedClaims>(token, &public.decoding_key(), &validation)
            .map_err(|_| TokenError::Invalid)?
            .claims;
    let now_s = now.unix_timestamp();
    if claims.exp <= now_s {
        return Err(TokenError::Expired);
    }
    let skew = SKEW.whole_seconds();
    let well_formed = claims.exp - claims.iat <= MAX_LIFETIME.whole_seconds()
        && claims.nbf <= claims.exp
        && claims.nbf <= now_s + skew
        && claims.iat <= now_s + skew
        && session_end.is_none_or(|end| claims.exp <= end.unix_timestamp())
        && Uuid::parse_str(&claims.sub).is_ok()
        && Uuid::parse_str(&claims.act.sub).is_ok()
        && Uuid::parse_str(&claims.sid).is_ok()
        && claims.sub != claims.act.sub
        && EnvName::parse(&claims.env).is_ok()
        && !claims.jti.is_empty();
    if !well_formed {
        return Err(TokenError::Invalid);
    }
    Ok(claims)
}
