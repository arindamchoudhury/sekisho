//! Caller tokens (D266): what Sekisho tells an A2A agent about who is
//! calling, only when the agent's entry has `caller_identity` on. An EdDSA
//! JWT signed with the session keys, so an agent checks it against Sekisho's
//! JWKS. It lives 120 seconds, is for one agent (`aud` is the entry's URL)
//! and holds the user ID and environment, plus the key's ID for a key: no
//! email, name or groups.
//!
//! Its header `typ` is `sekisho-caller+jwt`, not `JWT`, so Sekisho's own
//! [`session_token::verify`] and [`session_token::verify_for_resource`]
//! refuse it, whatever its `aud` says: an agent whose URL equals an MCP
//! resource's can't turn the token into a session.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{Algorithm, DecodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::keys::os_random;
use crate::session_token::{PublicKey, SigningKey, TokenError};

/// How long a caller token works.
pub const CALLER_LIFETIME: Duration = Duration::seconds(120);
/// What sets it apart from every other token Sekisho signs.
pub const TYP: &str = "sekisho-caller+jwt";

/// What a caller token says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallerClaims {
    /// `SEKISHO_PUBLIC_URL`.
    pub iss: String,
    /// The person's user ID.
    pub sub: String,
    /// The agent's URL, as its catalog entry has it.
    pub aud: String,
    /// The environment the call was made in.
    pub env: String,
    /// The environment key's ID, when a key made the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub iat: i64,
    pub exp: i64,
    /// Unique to this token, for an agent that wants to refuse a replay.
    pub jti: String,
}

impl CallerClaims {
    /// The claims for a call made at `now`: 120 seconds, a new `jti`.
    pub fn new(
        issuer: &str,
        user: &str,
        env: &str,
        key: Option<&str>,
        audience: &str,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            iss: issuer.to_owned(),
            sub: user.to_owned(),
            aud: audience.to_owned(),
            env: env.to_owned(),
            key: key.map(str::to_owned),
            iat: now.unix_timestamp(),
            exp: (now + CALLER_LIFETIME).unix_timestamp(),
            jti: os_random::<16>()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        }
    }
}

/// Signs `claims` with `key`: header `alg: EdDSA`, `typ:` [`TYP`] and the
/// key's `kid`.
pub fn issue(key: &SigningKey, claims: &CallerClaims) -> String {
    let mut header = Header::new(Algorithm::EdDSA);
    header.typ = Some(TYP.to_owned());
    header.kid = Some(key.kid().to_owned());
    jsonwebtoken::encode(&header, claims, &key.encoding_key())
        .expect("an Ed25519 seed always signs, and the claims always serialize")
}

/// How an agent checks a caller token at `now`, which Sekisho's tests do the
/// same way: EdDSA and `typ` [`TYP`], signed by the key the `kid` names,
/// `iss` as expected, `aud` exactly `audience` (the agent's own URL) and
/// `exp` after `now` with no leeway.
pub fn verify(
    token: &str,
    key: impl Fn(&str) -> Option<PublicKey>,
    issuer: &str,
    audience: &str,
    now: OffsetDateTime,
) -> Result<CallerClaims, TokenError> {
    let header = jsonwebtoken::decode_header(token).map_err(|_| TokenError::Malformed)?;
    if header.alg != Algorithm::EdDSA || header.typ.as_deref() != Some(TYP) {
        return Err(TokenError::Invalid);
    }
    let kid = header.kid.ok_or(TokenError::Invalid)?;
    let public = key(&kid).ok_or(TokenError::UnknownKey)?;
    let mut validation = Validation::new(Algorithm::EdDSA);
    validation.leeway = 0;
    // Checked below against `now`, not the system clock.
    validation.validate_exp = false;
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[audience]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let claims = jsonwebtoken::decode::<CallerClaims>(
        token,
        &DecodingKey::from_ed_der(&public.x),
        &validation,
    )
    .map_err(|_| TokenError::Invalid)?
    .claims;
    if claims.exp <= now.unix_timestamp() {
        return Err(TokenError::Expired);
    }
    Ok(claims)
}

/// The claims of a caller token as JSON, unverified: for tests and docs.
pub fn unverified_claims(token: &str) -> Option<serde_json::Value> {
    let payload = URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
    serde_json::from_slice(&payload).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use time::macros::datetime;

    use super::*;
    use crate::session_token::{self, SessionClaims};

    const ISSUER: &str = "https://sekisho.test";
    const USER: &str = "0194c4f0-7b7e-7000-8000-000000000001";
    const AGENT: &str = "https://agent.example.com/a2a";

    fn now() -> OffsetDateTime {
        datetime!(2026-12-10 12:00 UTC)
    }

    fn only(key: &SigningKey) -> impl Fn(&str) -> Option<PublicKey> + '_ {
        move |kid| (kid == key.kid()).then(|| key.public())
    }

    fn claims(key: Option<&str>) -> CallerClaims {
        CallerClaims::new(ISSUER, USER, "dev", key, AGENT, now())
    }

    #[test]
    fn the_claims_are_exactly_these_and_the_header_says_what_it_is() {
        let key = SigningKey::generate();
        let token = issue(&key, &claims(None));
        let header: serde_json::Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(token.split('.').next().unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            header,
            json!({"alg": "EdDSA", "typ": "sekisho-caller+jwt", "kid": key.kid()})
        );
        let body = unverified_claims(&token).unwrap();
        let mut names: Vec<&str> = body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        names.sort();
        assert_eq!(names, ["aud", "env", "exp", "iat", "iss", "jti", "sub"]);
        assert_eq!(body["iss"], ISSUER);
        assert_eq!(body["sub"], USER);
        assert_eq!(body["aud"], AGENT);
        assert_eq!(body["env"], "dev");
        assert_eq!(
            body["exp"].as_i64().unwrap() - body["iat"].as_i64().unwrap(),
            120
        );
    }

    #[test]
    fn a_key_adds_its_id_and_nothing_else() {
        let key = SigningKey::generate();
        let token = issue(&key, &claims(Some("ek_abc")));
        let body = unverified_claims(&token).unwrap();
        let mut names: Vec<&str> = body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["aud", "env", "exp", "iat", "iss", "jti", "key", "sub"]
        );
        assert_eq!(body["key"], "ek_abc");
        let c = verify(&token, only(&key), ISSUER, AGENT, now()).unwrap();
        assert_eq!(c.key.as_deref(), Some("ek_abc"));
    }

    #[test]
    fn every_token_has_its_own_jti() {
        assert_ne!(claims(None).jti, claims(None).jti);
        assert_eq!(claims(None).jti.len(), 32);
    }

    #[test]
    fn it_verifies_until_120_seconds_have_passed() {
        let key = SigningKey::generate();
        let issued = claims(None);
        let token = issue(&key, &issued);
        assert_eq!(
            verify(&token, only(&key), ISSUER, AGENT, now()).unwrap(),
            issued
        );
        let last = now() + Duration::seconds(119);
        assert!(verify(&token, only(&key), ISSUER, AGENT, last).is_ok());
        assert_eq!(
            verify(&token, only(&key), ISSUER, AGENT, now() + CALLER_LIFETIME),
            Err(TokenError::Expired)
        );
    }

    #[test]
    fn another_agents_issuer_key_or_a_session_token_is_refused() {
        let key = SigningKey::generate();
        let token = issue(&key, &claims(None));
        assert_eq!(
            verify(
                &token,
                only(&key),
                ISSUER,
                "https://other.example.com/a2a",
                now()
            ),
            Err(TokenError::Invalid)
        );
        assert_eq!(
            verify(&token, only(&key), "https://other.test", AGENT, now()),
            Err(TokenError::Invalid)
        );
        let stranger = SigningKey::generate();
        assert_eq!(
            verify(&token, only(&stranger), ISSUER, AGENT, now()),
            Err(TokenError::UnknownKey)
        );
        let session = session_token::issue(
            &key,
            &SessionClaims {
                iss: ISSUER.into(),
                sub: USER.into(),
                aud: AGENT.into(),
                sid: USER.into(),
                client_id: "sekisho-cli".into(),
                iat: now().unix_timestamp(),
                exp: now().unix_timestamp() + 3600,
            },
        );
        assert_eq!(
            verify(&session, only(&key), ISSUER, AGENT, now()),
            Err(TokenError::Invalid)
        );
    }

    #[test]
    fn sekisho_refuses_it_even_when_the_agents_url_is_an_mcp_resource() {
        let key = SigningKey::generate();
        // The agent lives at the URL an MCP endpoint token is bound to.
        let resource = "https://sekisho.test/env/dev/mcp/builtin";
        let token = issue(
            &key,
            &CallerClaims::new(ISSUER, USER, "dev", None, resource, now()),
        );
        assert_eq!(
            session_token::verify_for_resource(&token, only(&key), ISSUER, resource, now()),
            Err(TokenError::Invalid)
        );
        assert_eq!(
            session_token::verify(&token, only(&key), ISSUER, now()),
            Err(TokenError::Invalid)
        );
        // Even with the audience Sekisho's own tokens have.
        let own = issue(
            &key,
            &CallerClaims::new(ISSUER, USER, "dev", None, session_token::AUDIENCE, now()),
        );
        assert_eq!(
            session_token::verify(&own, only(&key), ISSUER, now()),
            Err(TokenError::Invalid)
        );
    }
}
