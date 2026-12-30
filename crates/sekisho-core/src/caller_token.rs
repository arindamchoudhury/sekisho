//! Caller tokens (D266): what Sekisho tells an A2A agent about who is
//! calling, only when the agent's entry has `caller_identity` on or is a
//! Sekisho agent's address (a linked one). An ES384
//! JWT (D327) signed with the session keys, so an agent checks it against
//! Sekisho's JWKS; for a minute or so after an upgrade the key that signs may
//! still be an Ed25519 one, and the header's `alg` says which. It lives 120
//! seconds, is for one agent (`aud` is the entry's URL) and holds the caller's
//! ID, whether the caller is a `person` or an `agent` (`kind`, D341) and the
//! environment, plus the key's ID for a key: no email, name or groups. For a
//! person acting as an agent it will also hold `act` (RFC 8693, D342), which
//! nothing makes yet.
//!
//! A token with no `kind` is refused by [`verify`]: it can't say whether the
//! caller is a person or an agent, and Sekisho fails closed (D341).
//!
//! Its header `typ` is `sekisho-caller+jwt`, not `JWT`, so Sekisho's own
//! [`session_token::verify`] and [`session_token::verify_for_resource`]
//! refuse it, whatever its `aud` says: an agent whose URL equals an MCP
//! resource's can't turn the token into a session.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{Header, Validation};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::keys::os_random;
use crate::session_token::{PublicKey, SigningKey, TokenError, pinned_key};

/// How long a caller token works.
pub const CALLER_LIFETIME: Duration = Duration::seconds(120);
/// What sets it apart from every other token Sekisho signs.
pub const TYP: &str = "sekisho-caller+jwt";

/// What kind of caller a token names (D341). An agent builder keeps each
/// caller's memory and tasks apart by `sub`, and may treat an agent caller
/// differently from a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CallerKind {
    /// A person, by their session or a key of theirs.
    Person,
    /// An agent of Sekisho's, by a key it owns.
    Agent,
}

impl CallerKind {
    /// As the claim spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            CallerKind::Person => "person",
            CallerKind::Agent => "agent",
        }
    }
}

/// The person behind a caller that acts as an agent (RFC 8693 `act`, D342).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    /// The person's user ID.
    pub sub: String,
}

/// What a caller token says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallerClaims {
    /// `SEKISHO_PUBLIC_URL`.
    pub iss: String,
    /// The caller's user ID: a person's, or an agent's.
    pub sub: String,
    /// Whether `sub` is a person or an agent. A token without it doesn't
    /// verify.
    pub kind: CallerKind,
    /// The person acting as the agent `sub`, when there is one. Left out
    /// otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act: Option<Actor>,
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
    /// The claims for a call by `user`, a `kind`, made at `now`: 120 seconds,
    /// a new `jti`, no `act`.
    pub fn new(
        issuer: &str,
        user: &str,
        kind: CallerKind,
        env: &str,
        key: Option<&str>,
        audience: &str,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            iss: issuer.to_owned(),
            sub: user.to_owned(),
            kind,
            act: None,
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

/// Signs `claims` with `key`: header `alg` of the key's algorithm, `typ:`
/// [`TYP`] and the key's `kid`.
pub fn issue(key: &SigningKey, claims: &CallerClaims) -> String {
    let mut header = Header::new(key.alg().jwt());
    header.typ = Some(TYP.to_owned());
    header.kid = Some(key.kid().to_owned());
    jsonwebtoken::encode(&header, claims, &key.encoding_key())
        .expect("a signing key always signs, and the claims always serialize")
}

/// How an agent checks a caller token at `now`, which Sekisho's tests do the
/// same way: `typ` [`TYP`], signed with the algorithm of the key the `kid`
/// names (never the token's say-so, RFC 8725), `iss` as expected, `aud`
/// exactly `audience` (the agent's own URL) and `exp` after `now` with no
/// leeway.
pub fn verify(
    token: &str,
    key: impl Fn(&str) -> Option<PublicKey>,
    issuer: &str,
    audience: &str,
    now: OffsetDateTime,
) -> Result<CallerClaims, TokenError> {
    let public = pinned_key(token, TYP, key)?;
    let mut validation = Validation::new(public.alg.jwt());
    validation.leeway = 0;
    // Checked below against `now`, not the system clock.
    validation.validate_exp = false;
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[audience]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let claims = jsonwebtoken::decode::<CallerClaims>(token, &public.decoding_key(), &validation)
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
    use jsonwebtoken::Algorithm;
    use serde_json::json;
    use time::macros::datetime;

    use super::*;
    use crate::session_token::{self, SessionClaims, SigningAlgorithm};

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
        CallerClaims::new(ISSUER, USER, CallerKind::Person, "dev", key, AGENT, now())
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
            json!({"alg": "ES384", "typ": "sekisho-caller+jwt", "kid": key.kid()})
        );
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
            ["aud", "env", "exp", "iat", "iss", "jti", "kind", "sub"]
        );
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
            [
                "aud", "env", "exp", "iat", "iss", "jti", "key", "kind", "sub"
            ]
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
    fn the_signature_is_a_fixed_96_byte_es384_one() {
        let key = SigningKey::generate();
        let token = issue(&key, &claims(None));
        let signature = token.rsplit('.').next().unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(signature).unwrap().len(), 96);
    }

    #[test]
    fn an_eddsa_key_still_signs_caller_tokens_during_the_switch() {
        let key = SigningKey::generate_with(SigningAlgorithm::EdDsa);
        let token = issue(&key, &claims(None));
        let header: serde_json::Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(token.split('.').next().unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(header["alg"], "EdDSA");
        assert_eq!(header["typ"], TYP);
        assert!(verify(&token, only(&key), ISSUER, AGENT, now()).is_ok());
    }

    #[test]
    fn the_algorithm_comes_from_the_key_not_the_token() {
        let es = SigningKey::generate();
        let ed = SigningKey::generate_with(SigningAlgorithm::EdDsa);
        let body = serde_json::to_value(claims(None)).unwrap();
        let part = |v: &serde_json::Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let sign = |key: &SigningKey, header: serde_json::Value| {
            let message = format!("{}.{}", part(&header), part(&body));
            let signature = jsonwebtoken::crypto::sign(
                message.as_bytes(),
                &key.encoding_key(),
                key.alg().jwt(),
            )
            .unwrap();
            format!("{message}.{signature}")
        };
        let header = |alg: &str, kid: &str| json!({"alg": alg, "typ": TYP, "kid": kid});
        // An EdDSA token under an ES384 key's kid, and the other way round.
        assert_eq!(
            verify(
                &sign(&ed, header("EdDSA", es.kid())),
                only(&es),
                ISSUER,
                AGENT,
                now()
            ),
            Err(TokenError::Invalid)
        );
        assert_eq!(
            verify(
                &sign(&es, header("ES384", ed.kid())),
                only(&ed),
                ISSUER,
                AGENT,
                now()
            ),
            Err(TokenError::Invalid)
        );
        // Other algorithms, and HMAC keyed with the public point.
        for alg in ["ES256", "RS256"] {
            let t = format!(
                "{}.{}.{}",
                part(&header(alg, es.kid())),
                part(&body),
                "AAAA"
            );
            assert_eq!(
                verify(&t, only(&es), ISSUER, AGENT, now()),
                Err(TokenError::Invalid),
                "{alg}"
            );
        }
        for alg in [Algorithm::HS256, Algorithm::HS384] {
            let mut h = Header::new(alg);
            h.typ = Some(TYP.to_owned());
            h.kid = Some(es.kid().to_owned());
            let t = jsonwebtoken::encode(
                &h,
                &claims(None),
                &jsonwebtoken::EncodingKey::from_secret(&es.public().key).unwrap(),
            )
            .unwrap();
            assert_eq!(
                verify(&t, only(&es), ISSUER, AGENT, now()),
                Err(TokenError::Invalid),
                "{alg:?}"
            );
        }
        // `alg: none`, and algorithms jsonwebtoken doesn't know (ES512 is
        // one), never reach a key.
        for alg in ["none", "ES512"] {
            let t = format!(
                "{}.{}.{}",
                part(&header(alg, es.kid())),
                part(&body),
                "AAAA"
            );
            assert_eq!(
                verify(&t, only(&es), ISSUER, AGENT, now()),
                Err(TokenError::Malformed),
                "{alg}"
            );
        }
    }

    #[test]
    fn a_forged_or_malformed_signature_is_refused_and_never_quoted() {
        let key = SigningKey::generate();
        let other = SigningKey::from_private(
            key.kid().to_owned(),
            SigningAlgorithm::Es384,
            &SigningKey::generate().private_bytes(),
        )
        .unwrap();
        let forged = issue(&other, &claims(None));
        let (message, _) = forged.rsplit_once('.').unwrap();
        let mut tokens = vec![forged.clone()];
        for signature in [vec![0u8; 96], vec![0u8; 95], vec![7u8; 97], vec![1u8; 64]] {
            tokens.push(format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature)));
        }
        for token in tokens {
            let err = verify(&token, only(&key), ISSUER, AGENT, now()).unwrap_err();
            assert_eq!(err, TokenError::Invalid);
            let shown = format!("{err} {err:?}");
            for piece in token.split('.').filter(|p| p.len() >= 8) {
                assert!(!shown.contains(piece), "{shown}");
            }
        }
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
            &CallerClaims::new(
                ISSUER,
                USER,
                CallerKind::Person,
                "dev",
                None,
                resource,
                now(),
            ),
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
            &CallerClaims::new(
                ISSUER,
                USER,
                CallerKind::Person,
                "dev",
                None,
                session_token::AUDIENCE,
                now(),
            ),
        );
        assert_eq!(
            session_token::verify(&own, only(&key), ISSUER, now()),
            Err(TokenError::Invalid)
        );
    }

    fn signed_body(key: &SigningKey, body: &serde_json::Value) -> String {
        let header = json!({"alg": "ES384", "typ": TYP, "kid": key.kid()});
        let part = |v: &serde_json::Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let message = format!("{}.{}", part(&header), part(body));
        let signature =
            jsonwebtoken::crypto::sign(message.as_bytes(), &key.encoding_key(), key.alg().jwt())
                .unwrap();
        format!("{message}.{signature}")
    }

    #[test]
    fn the_kind_is_a_person_or_an_agent_and_survives_the_round_trip() {
        let key = SigningKey::generate();
        for kind in [CallerKind::Person, CallerKind::Agent] {
            let issued = CallerClaims::new(ISSUER, USER, kind, "dev", None, AGENT, now());
            let token = issue(&key, &issued);
            assert_eq!(unverified_claims(&token).unwrap()["kind"], kind.as_str());
            let verified = verify(&token, only(&key), ISSUER, AGENT, now()).unwrap();
            assert_eq!(verified.kind, kind);
            assert_eq!(verified.act, None);
        }
    }

    #[test]
    fn act_is_left_out_unless_given_and_is_read_back() {
        let key = SigningKey::generate();
        let plain = unverified_claims(&issue(&key, &claims(None))).unwrap();
        assert!(plain.get("act").is_none(), "{plain}");
        let mut acting =
            CallerClaims::new(ISSUER, USER, CallerKind::Agent, "dev", None, AGENT, now());
        acting.act = Some(Actor { sub: "p1".into() });
        let token = issue(&key, &acting);
        assert_eq!(
            unverified_claims(&token).unwrap()["act"],
            json!({"sub": "p1"})
        );
        assert_eq!(
            verify(&token, only(&key), ISSUER, AGENT, now()).unwrap(),
            acting
        );
    }

    #[test]
    fn a_token_without_a_kind_or_with_another_one_is_refused() {
        let key = SigningKey::generate();
        let good = serde_json::to_value(claims(None)).unwrap();
        assert!(verify(&signed_body(&key, &good), only(&key), ISSUER, AGENT, now()).is_ok());
        let mut without = good.clone();
        without.as_object_mut().unwrap().remove("kind");
        assert_eq!(
            verify(
                &signed_body(&key, &without),
                only(&key),
                ISSUER,
                AGENT,
                now()
            ),
            Err(TokenError::Invalid)
        );
        for other in [json!("service"), json!("Person"), json!(null), json!(1)] {
            let mut body = good.clone();
            body["kind"] = other.clone();
            assert_eq!(
                verify(&signed_body(&key, &body), only(&key), ISSUER, AGENT, now()),
                Err(TokenError::Invalid),
                "{other}"
            );
        }
    }
}
