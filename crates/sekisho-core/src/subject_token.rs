//! Subject tokens (D255): what `extAuthz` tells the gateway about a caller,
//! for the gateway to show Sekisho again at the token exchange and the
//! built-in MCP server. An HS256 JWT that lives 60 seconds and holds no
//! upstream token.

use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::keys::EnvKeyId;
use crate::names::EnvName;

pub const SUBJECT_LIFETIME: Duration = Duration::seconds(60);
/// Both set it apart from every other token Sekisho signs.
const TYP: &str = "sekisho-subject+jwt";
const AUDIENCE: &str = "sekisho-services";

/// A person calling in one environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subject {
    pub user: Uuid,
    pub credential: SubjectCredential,
    pub env: EnvName,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubjectCredential {
    Session(Uuid),
    /// A person acting as the agent that is the subject (D342): their
    /// session and who they are. Holds no personal connections, ever.
    Delegated {
        session: Uuid,
        person: Uuid,
    },
    Key {
        id: EnvKeyId,
        personal_connections: bool,
    },
}

/// The HMAC key. It has no `Debug`.
#[derive(Clone)]
pub struct SubjectKey([u8; 32]);

impl SubjectKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// A key for another purpose, such as binding MCP session IDs (D263),
    /// that tells nothing of this one and that no other `label` shares.
    pub fn derive(&self, label: &str) -> [u8; 32] {
        crate::mac::hmac_sha256(&self.0, label.as_bytes())
    }
}

#[derive(Serialize, Deserialize)]
struct Claims {
    aud: String,
    sub: Uuid,
    env: String,
    /// A session's ID, or else a key's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sid: Option<Uuid>,
    /// The person acting as the agent that is `sub` (D342), with `sid` their
    /// session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    act: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    /// Whether the key may use its owner's connections, as the hook saw it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pc: Option<bool>,
    iat: i64,
    exp: i64,
}

pub fn issue(key: &SubjectKey, s: &Subject, now: OffsetDateTime) -> String {
    let (sid, act, id, pc) = match &s.credential {
        SubjectCredential::Session(sid) => (Some(*sid), None, None, None),
        SubjectCredential::Delegated { session, person } => {
            (Some(*session), Some(*person), None, None)
        }
        SubjectCredential::Key {
            id,
            personal_connections,
        } => (
            None,
            None,
            Some(id.as_str().to_owned()),
            Some(*personal_connections),
        ),
    };
    let claims = Claims {
        aud: AUDIENCE.to_owned(),
        sub: s.user,
        env: s.env.as_str().to_owned(),
        sid,
        act,
        key: id,
        pc,
        iat: now.unix_timestamp(),
        exp: (now + SUBJECT_LIFETIME).unix_timestamp(),
    };
    let mut header = Header::new(Algorithm::HS256);
    header.typ = Some(TYP.to_owned());
    let signing = EncodingKey::from_secret(&key.0).expect("the key is 32 bytes, never empty");
    jsonwebtoken::encode(&header, &claims, &signing)
        .expect("an HMAC key always signs, and the claims always serialize")
}

/// The subject of a token this key signed that hasn't expired at `now`.
pub fn verify(key: &SubjectKey, token: &str, now: OffsetDateTime) -> Option<Subject> {
    let header = jsonwebtoken::decode_header(token).ok()?;
    if header.alg != Algorithm::HS256 || header.typ.as_deref() != Some(TYP) {
        return None;
    }
    let mut validation = Validation::new(Algorithm::HS256);
    // Checked below against `now`, not the system clock.
    validation.validate_exp = false;
    validation.set_audience(&[AUDIENCE]);
    validation.set_required_spec_claims(&["exp", "aud", "sub"]);
    let checking = DecodingKey::from_secret(&key.0).ok()?;
    let claims = jsonwebtoken::decode::<Claims>(token, &checking, &validation)
        .ok()?
        .claims;
    if claims.exp <= now.unix_timestamp() {
        return None;
    }
    let credential = match (claims.sid, claims.act, claims.key, claims.pc) {
        (Some(sid), None, None, None) => SubjectCredential::Session(sid),
        (Some(session), Some(person), None, None) => {
            SubjectCredential::Delegated { session, person }
        }
        (None, None, Some(id), Some(personal_connections)) => SubjectCredential::Key {
            id: EnvKeyId::parse(&id)?,
            personal_connections,
        },
        _ => return None,
    };
    Some(Subject {
        user: claims.sub,
        credential,
        env: EnvName::parse(&claims.env).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use time::macros::datetime;

    use super::*;
    use crate::session_token::{self, SessionClaims, SigningKey};

    const NOW: OffsetDateTime = datetime!(2026-12-08 12:00 UTC);

    fn key() -> SubjectKey {
        SubjectKey::new([7; 32])
    }

    fn subject(credential: SubjectCredential) -> Subject {
        Subject {
            user: Uuid::from_u128(1),
            credential,
            env: EnvName::parse("dev").unwrap(),
        }
    }

    fn claims(token: &str) -> serde_json::Value {
        let part = token.split('.').nth(1).unwrap();
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
    }

    #[test]
    fn a_session_and_a_key_come_back_as_they_went_in() {
        let id = EnvKeyId::parse(crate::keys::generate_key().id.as_str()).unwrap();
        for credential in [
            SubjectCredential::Session(Uuid::from_u128(2)),
            SubjectCredential::Delegated {
                session: Uuid::from_u128(2),
                person: Uuid::from_u128(3),
            },
            SubjectCredential::Key {
                id,
                personal_connections: true,
            },
        ] {
            let s = subject(credential);
            let token = issue(&key(), &s, NOW);
            assert_eq!(verify(&key(), &token, NOW), Some(s));
            let header = jsonwebtoken::decode_header(&token).unwrap();
            assert_eq!(header.typ.as_deref(), Some("sekisho-subject+jwt"));
            let body = claims(&token);
            assert_eq!(body["aud"], "sekisho-services");
            // Nothing but who is calling: no room for an upstream token.
            let mut names: Vec<&String> = body.as_object().unwrap().keys().collect();
            names.sort();
            for name in names {
                assert!(
                    ["act", "aud", "env", "exp", "iat", "key", "pc", "sid", "sub"]
                        .contains(&name.as_str()),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn expired_tampered_and_foreign_tokens_are_refused() {
        let s = subject(SubjectCredential::Session(Uuid::from_u128(2)));
        let token = issue(&key(), &s, NOW);
        assert!(verify(&key(), &token, NOW + Duration::seconds(59)).is_some());
        assert_eq!(verify(&key(), &token, NOW + SUBJECT_LIFETIME), None);
        assert_eq!(verify(&SubjectKey::new([8; 32]), &token, NOW), None);
        let mut parts: Vec<String> = token.split('.').map(str::to_owned).collect();
        let mut body = claims(&token);
        body["env"] = "prod".into();
        parts[1] = URL_SAFE_NO_PAD.encode(body.to_string());
        assert_eq!(verify(&key(), &parts.join("."), NOW), None);
        assert_eq!(verify(&key(), "not-a-token", NOW), None);
    }

    #[test]
    fn a_derived_key_is_the_labels_own() {
        let a = key().derive("one");
        assert_eq!(a, key().derive("one"));
        assert_ne!(a, key().derive("two"));
        assert_ne!(a, SubjectKey::new([8; 32]).derive("one"));
        assert_ne!(a, [7; 32]);
    }

    #[test]
    fn a_session_token_is_not_a_subject_token() {
        let signing = SigningKey::generate();
        let token = session_token::issue(
            &signing,
            &SessionClaims {
                iss: "https://sekisho.example.com".into(),
                sub: Uuid::from_u128(1).to_string(),
                aud: "sekisho-services".into(),
                sid: Uuid::from_u128(2).to_string(),
                client_id: "sekisho-cli".into(),
                iat: NOW.unix_timestamp(),
                exp: NOW.unix_timestamp() + 60,
            },
        );
        assert_eq!(verify(&key(), &token, NOW), None);
    }
}
