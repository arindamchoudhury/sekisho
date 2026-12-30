//! Session tokens: ES384 JWTs that Sekisho signs for a signed-in person
//! (D327).
//!
//! An access token lives an hour. Its `sub` is the person's user ID and its
//! `sid` their session, which can end before the token expires. [`verify`]
//! checks the signature, against the published key its `kid` names, before
//! anything else in the token.
//!
//! Every signing key records its algorithm, [`SigningAlgorithm`]: new keys
//! are ES384 ([`SIGNING_ALGORITHM`]), and an Ed25519 key made before the
//! switch still signs until the next rotation and verifies until its last
//! token expires. The algorithm always comes from the stored key, never from
//! a token's header (RFC 8725 sections 2.1 and 3.1): a token whose `alg`
//! isn't its key's is refused.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use p384::elliptic_curve::sec1::ToSec1Point;
pub use p384::elliptic_curve::zeroize::Zeroizing;
use p384::pkcs8::EncodePrivateKey;
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::keys::os_random;

/// How long an access token works.
pub const ACCESS_TOKEN_LIFETIME: Duration = Duration::HOUR;
/// The `aud` of a token for Sekisho itself. A token bound to a resource has
/// that resource's URL instead.
pub const AUDIENCE: &str = "sekisho";
/// The algorithm every new signing key uses (D327).
pub const SIGNING_ALGORITHM: SigningAlgorithm = SigningAlgorithm::Es384;

/// PKCS#8 v1 DER of an Ed25519 private key up to its 32-byte seed (RFC 8410).
const PKCS8_ED25519_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];
/// An Ed25519 seed, and the public key it makes.
const ED25519_LEN: usize = 32;
/// A P-384 private scalar, big-endian.
const P384_SCALAR_LEN: usize = 48;
/// A P-384 public key as an uncompressed SEC1 point: `0x04 || x || y`.
const P384_POINT_LEN: usize = 97;
/// One P-384 coordinate.
const P384_COORDINATE_LEN: usize = 48;

/// What a signing key signs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigningAlgorithm {
    /// Ed25519, the keys made before D327.
    EdDsa,
    /// ECDSA over P-384 with SHA-384 (RFC 7518 section 3.4).
    Es384,
}

impl SigningAlgorithm {
    /// The JOSE name, as in a header's `alg` and the `signing_keys` table.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EdDsa => "EdDSA",
            Self::Es384 => "ES384",
        }
    }

    /// The algorithm a JOSE name stands for. Only the two Sekisho signs with.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "EdDSA" => Some(Self::EdDsa),
            "ES384" => Some(Self::Es384),
            _ => None,
        }
    }

    pub fn jwt(self) -> Algorithm {
        match self {
            Self::EdDsa => Algorithm::EdDSA,
            Self::Es384 => Algorithm::ES384,
        }
    }
}

/// Why a stored key can't be used. The messages never show key bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("signing key of the wrong length for its algorithm")]
    Length,
    #[error("signing key not valid for its algorithm")]
    Invalid,
}

/// What a session token says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionClaims {
    /// `SEKISHO_PUBLIC_URL`.
    pub iss: String,
    /// The person's user ID.
    pub sub: String,
    /// [`AUDIENCE`], or the one resource the token is for.
    pub aud: String,
    /// The session ID.
    pub sid: String,
    /// The OAuth client the person signed in with.
    pub client_id: String,
    pub iat: i64,
    pub exp: i64,
}

/// A key Sekisho signs session tokens with. Store its private part only
/// sealed.
pub struct SigningKey {
    kid: String,
    alg: SigningAlgorithm,
    /// The Ed25519 seed (32 bytes) or the P-384 scalar (48 bytes). Checked
    /// when the key is made, so every method below can rely on it.
    private: Zeroizing<Vec<u8>>,
}

/// Shows the kid and algorithm only, so a stray log line never carries the
/// private part.
impl fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SigningKey")
            .field("kid", &self.kid)
            .field("alg", &self.alg)
            .finish_non_exhaustive()
    }
}

fn p384_secret(bytes: &[u8]) -> Result<p384::SecretKey, KeyError> {
    // `from_slice` also takes shorter slices and pads them; a stored key is
    // exactly one scalar.
    if bytes.len() != P384_SCALAR_LEN {
        return Err(KeyError::Length);
    }
    p384::SecretKey::from_slice(bytes).map_err(|_| KeyError::Invalid)
}

impl SigningKey {
    /// A new key of [`SIGNING_ALGORITHM`]: a random private part and a random
    /// kid, both from the OS.
    pub fn generate() -> Self {
        Self::generate_with(SIGNING_ALGORITHM)
    }

    /// A new key of any algorithm. Only for tests and the Ed25519-to-ES384
    /// transition: production code makes keys with [`SigningKey::generate`],
    /// which always uses [`SIGNING_ALGORITHM`].
    #[doc(hidden)]
    pub fn generate_with(alg: SigningAlgorithm) -> Self {
        let kid = os_random::<8>()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let private = match alg {
            SigningAlgorithm::EdDsa => Zeroizing::new(os_random::<ED25519_LEN>().to_vec()),
            // A random 48 bytes is a valid scalar except with probability
            // about 2^-190: draw again in that case.
            SigningAlgorithm::Es384 => loop {
                let candidate = Zeroizing::new(os_random::<P384_SCALAR_LEN>());
                if p384_secret(&candidate[..]).is_ok() {
                    break Zeroizing::new(candidate.to_vec());
                }
            },
        };
        Self { kid, alg, private }
    }

    /// A key read back from the database: its private part, unsealed.
    pub fn from_private(
        kid: String,
        alg: SigningAlgorithm,
        bytes: &[u8],
    ) -> Result<Self, KeyError> {
        match alg {
            SigningAlgorithm::EdDsa if bytes.len() != ED25519_LEN => return Err(KeyError::Length),
            SigningAlgorithm::EdDsa => {}
            SigningAlgorithm::Es384 => {
                p384_secret(bytes)?;
            }
        }
        Ok(Self {
            kid,
            alg,
            private: Zeroizing::new(bytes.to_vec()),
        })
    }

    /// 16 lowercase hex characters for a generated key.
    pub fn kid(&self) -> &str {
        &self.kid
    }

    pub fn alg(&self) -> SigningAlgorithm {
        self.alg
    }

    /// The Ed25519 seed or the P-384 scalar: for sealing it in the database.
    pub fn private_bytes(&self) -> Zeroizing<Vec<u8>> {
        self.private.clone()
    }

    pub fn public(&self) -> PublicKey {
        let key = match self.alg {
            SigningAlgorithm::EdDsa => {
                let seed: [u8; ED25519_LEN] = self.private[..]
                    .try_into()
                    .expect("an Ed25519 key's seed is 32 bytes");
                ed25519_dalek::SigningKey::from_bytes(&seed)
                    .verifying_key()
                    .to_bytes()
                    .to_vec()
            }
            SigningAlgorithm::Es384 => p384_secret(&self.private)
                .expect("a P-384 key's scalar was checked")
                .public_key()
                .to_sec1_point(false)
                .as_bytes()
                .to_vec(),
        };
        PublicKey {
            kid: self.kid.clone(),
            alg: self.alg,
            key,
        }
    }

    pub(crate) fn encoding_key(&self) -> EncodingKey {
        match self.alg {
            SigningAlgorithm::EdDsa => {
                let mut der = Zeroizing::new(Vec::with_capacity(
                    PKCS8_ED25519_PREFIX.len() + self.private.len(),
                ));
                der.extend_from_slice(&PKCS8_ED25519_PREFIX);
                der.extend_from_slice(&self.private);
                EncodingKey::from_ed_der(&der)
            }
            SigningAlgorithm::Es384 => {
                let der = p384_secret(&self.private)
                    .expect("a P-384 key's scalar was checked")
                    .to_pkcs8_der()
                    .expect("a P-384 key always encodes");
                EncodingKey::from_ec_der(der.as_bytes())
            }
        }
    }
}

/// A signing key's public half, as published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicKey {
    pub kid: String,
    pub alg: SigningAlgorithm,
    /// 32 bytes for EdDSA; for ES384 the 97-byte uncompressed SEC1 point
    /// `0x04 || x || y`.
    pub key: Vec<u8>,
}

impl PublicKey {
    /// A key read back from the database or the cache: the length, and for
    /// ES384 that the point is on the curve, are checked.
    pub fn from_bytes(kid: String, alg: SigningAlgorithm, key: Vec<u8>) -> Result<Self, KeyError> {
        match alg {
            SigningAlgorithm::EdDsa if key.len() != ED25519_LEN => return Err(KeyError::Length),
            SigningAlgorithm::EdDsa => {}
            SigningAlgorithm::Es384 => {
                if key.len() != P384_POINT_LEN {
                    return Err(KeyError::Length);
                }
                if key[0] != 0x04 || p384::PublicKey::from_sec1_bytes(&key).is_err() {
                    return Err(KeyError::Invalid);
                }
            }
        }
        Ok(Self { kid, alg, key })
    }

    /// The key as a JWK for Sekisho's JWKS: RFC 8037 for EdDSA, RFC 7518
    /// section 6.2.1 for ES384 (`x` and `y` at their full 48 bytes).
    pub fn to_jwk(&self) -> serde_json::Value {
        match self.alg {
            SigningAlgorithm::EdDsa => serde_json::json!({
                "kty": "OKP",
                "crv": "Ed25519",
                "use": "sig",
                "alg": "EdDSA",
                "kid": self.kid,
                "x": URL_SAFE_NO_PAD.encode(&self.key),
            }),
            SigningAlgorithm::Es384 => serde_json::json!({
                "kty": "EC",
                "crv": "P-384",
                "use": "sig",
                "alg": "ES384",
                "kid": self.kid,
                "x": URL_SAFE_NO_PAD.encode(&self.key[1..1 + P384_COORDINATE_LEN]),
                "y": URL_SAFE_NO_PAD.encode(&self.key[1 + P384_COORDINATE_LEN..]),
            }),
        }
    }

    /// The key a JWK of Sekisho's JWKS describes, or `None` for anything
    /// else: another curve, a missing or oddly sized coordinate, a point off
    /// the curve, an `alg` or `use` that says otherwise.
    pub fn from_jwk(jwk: &serde_json::Value) -> Option<Self> {
        let member = |name: &str| jwk.get(name).and_then(serde_json::Value::as_str);
        let decoded = |name: &str| URL_SAFE_NO_PAD.decode(member(name)?).ok();
        if jwk.get("use").is_some_and(|u| u.as_str() != Some("sig")) {
            return None;
        }
        let alg_is = |expected: &str| jwk.get("alg").is_none_or(|a| a.as_str() == Some(expected));
        let kid = member("kid")?.to_owned();
        match (member("kty")?, member("crv")?) {
            ("OKP", "Ed25519") if alg_is("EdDSA") => {
                Self::from_bytes(kid, SigningAlgorithm::EdDsa, decoded("x")?).ok()
            }
            ("EC", "P-384") if alg_is("ES384") => {
                let (x, y) = (decoded("x")?, decoded("y")?);
                if x.len() != P384_COORDINATE_LEN || y.len() != P384_COORDINATE_LEN {
                    return None;
                }
                Self::from_bytes(
                    kid,
                    SigningAlgorithm::Es384,
                    [&[0x04], &x[..], &y[..]].concat(),
                )
                .ok()
            }
            _ => None,
        }
    }

    pub(crate) fn decoding_key(&self) -> DecodingKey {
        match self.alg {
            SigningAlgorithm::EdDsa => DecodingKey::from_ed_der(&self.key),
            // jsonwebtoken takes the SEC1 point here, not SPKI DER.
            SigningAlgorithm::Es384 => DecodingKey::from_ec_der(&self.key),
        }
    }
}

/// Why a token was refused. The messages never quote the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    #[error("not a session token")]
    Malformed,
    #[error("session token signed by an unknown key")]
    UnknownKey,
    #[error("session token refused")]
    Invalid,
    #[error("session token expired")]
    Expired,
}

/// Signs `claims` with `key`: header `alg` of the key's algorithm, `typ: JWT`
/// and the key's `kid`.
pub fn issue(key: &SigningKey, claims: &SessionClaims) -> String {
    let mut header = Header::new(key.alg.jwt());
    header.typ = Some("JWT".to_owned());
    header.kid = Some(key.kid.clone());
    jsonwebtoken::encode(&header, claims, &key.encoding_key())
        .expect("a signing key always signs, and the claims always serialize")
}

/// The published key a token's header names, after the checks that come before
/// any signature: `typ` exactly `typ`, a `kid`, a key published under it, and
/// **a header `alg` that is that key's algorithm**. The algorithm to verify
/// with is the key's, never the token's (RFC 8725). A header whose `alg` is
/// unknown to jsonwebtoken, as `none` is, is `Malformed`.
pub(crate) fn pinned_key(
    token: &str,
    typ: &str,
    key: impl Fn(&str) -> Option<PublicKey>,
) -> Result<PublicKey, TokenError> {
    let header = jsonwebtoken::decode_header(token).map_err(|_| TokenError::Malformed)?;
    if header.typ.as_deref() != Some(typ) {
        return Err(TokenError::Invalid);
    }
    let kid = header.kid.ok_or(TokenError::Invalid)?;
    let public = key(&kid).ok_or(TokenError::UnknownKey)?;
    if header.alg != public.alg.jwt() {
        return Err(TokenError::Invalid);
    }
    Ok(public)
}

/// Checks a session token at `now`. `key` finds a published key by kid.
///
/// Only `typ: JWT`, signed with the algorithm of the key the `kid` names;
/// then `iss` exactly as expected, `aud` exactly [`AUDIENCE`], and `exp` after
/// `now` with no leeway. A token signed by someone else is `Invalid` even
/// when it has also expired.
pub fn verify(
    token: &str,
    key: impl Fn(&str) -> Option<PublicKey>,
    issuer: &str,
    now: OffsetDateTime,
) -> Result<SessionClaims, TokenError> {
    verify_for_resource(token, key, issuer, AUDIENCE, now)
}

/// [`verify`] for a token bound to one resource: its `aud` is exactly
/// `resource`.
pub fn verify_for_resource(
    token: &str,
    key: impl Fn(&str) -> Option<PublicKey>,
    issuer: &str,
    resource: &str,
    now: OffsetDateTime,
) -> Result<SessionClaims, TokenError> {
    if !looks_like_jwt(token) {
        return Err(TokenError::Malformed);
    }
    let public = pinned_key(token, "JWT", key)?;
    let mut validation = Validation::new(public.alg.jwt());
    validation.leeway = 0;
    // Checked below against `now`, not the system clock.
    validation.validate_exp = false;
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[resource]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let claims = jsonwebtoken::decode::<SessionClaims>(token, &public.decoding_key(), &validation)
        .map_err(|_| TokenError::Invalid)?
        .claims;
    if claims.exp <= now.unix_timestamp() {
        return Err(TokenError::Expired);
    }
    Ok(claims)
}

/// The `aud` a token claims, **unchecked**: only for choosing what to verify
/// it against.
pub fn unverified_audience(token: &str) -> Option<String> {
    let payload = URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&payload).ok()?;
    claims.get("aud")?.as_str().map(str::to_owned)
}

/// The `kid` a token's header names, **unchecked**: all that the record of a
/// token that failed verification keeps of it (plan 6). The sender chose it,
/// so only printable ASCII is kept (PostgreSQL refuses a NUL in JSON), cut
/// to [`ID_MAX`](crate::audit::ID_MAX) characters.
pub fn unverified_kid(token: &str) -> Option<String> {
    let kid = jsonwebtoken::decode_header(token).ok()?.kid?;
    let kid: String = kid
        .chars()
        .filter(char::is_ascii_graphic)
        .take(crate::audit::ID_MAX)
        .collect();
    (!kid.is_empty()).then_some(kid)
}

/// Whether `s` is shaped like a JWT: three non-empty base64url parts, the
/// first starting `eyJ` (a JSON object). Tells session tokens from
/// environment keys before any check.
pub fn looks_like_jwt(s: &str) -> bool {
    let base64url = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    };
    let mut parts = s.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(header), Some(payload), Some(signature), None) => {
            header.starts_with("eyJ") && [header, payload, signature].into_iter().all(base64url)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use p384::ecdsa::signature::Signer;
    use serde_json::{Value, json};
    use time::macros::datetime;

    const ISSUER: &str = "https://sekisho.test";
    const USER: &str = "0194c4f0-7b7e-7000-8000-000000000001";
    const SID: &str = "0194c4f0-7b7e-7000-8000-000000000002";

    // RFC 6979 appendix A.2.6 (ECDSA, P-384): the private key, its public
    // point, and the signature over "sample" with SHA-384.
    const A26_D: &str = "6B9D3DAD2E1B8C1C05B19875B6659F4DE23C3B667BF297BA9AA47740787137D896D5724E4C70A825F872C9EA60D2EDF5";
    const A26_UX: &str = "EC3A4E415B4E19A4568618029F427FA5DA9A8BC4AE92E02E06AAE5286B300C64DEF8F0EA9055866064A254515480BC13";
    const A26_UY: &str = "8015D9B72D7D57244EA8EF9AC0C621896708A59367F9DFB9F54CA84B3F1C9DB1288B231C3AE0D4FE7344FD2533264720";
    const A26_R: &str = "94EDBB92A5ECB8AAD4736E56C691916B3F88140666CE9FA73D64C4EA95AD133C81A648152E44ACF96E36DD1E80FABE46";
    const A26_S: &str = "99EF4AEB15F178CEA1FE40DB2603138F130E740A19624526203B6351D0A3A94FA329C145786E679E7B82C71A38628AC8";
    /// The order of the P-384 group.
    const ORDER: &str = "FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFC7634D81F4372DDF581A0DB248B0A77AECEC196ACCC52973";

    fn hex(s: &str) -> Vec<u8> {
        assert_eq!(s.len() % 2, 0, "{s}");
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn now() -> OffsetDateTime {
        datetime!(2026-11-12 12:00 UTC)
    }

    fn at(seconds_from_now: i64) -> i64 {
        now().unix_timestamp() + seconds_from_now
    }

    fn claims(iss: &str, exp: i64) -> SessionClaims {
        SessionClaims {
            iss: iss.into(),
            sub: USER.into(),
            aud: AUDIENCE.into(),
            sid: SID.into(),
            client_id: "sekisho-cli".into(),
            iat: exp - 3600,
            exp,
        }
    }

    /// An EdDSA key, as the installs before plan 5b made.
    fn eddsa() -> SigningKey {
        SigningKey::generate_with(SigningAlgorithm::EdDsa)
    }

    /// Another key under `key`'s kid, of the same algorithm.
    fn same_kid(key: &SigningKey) -> SigningKey {
        let other = SigningKey::generate_with(key.alg());
        SigningKey::from_private(key.kid().to_owned(), key.alg(), &other.private_bytes()).unwrap()
    }

    /// The key cache of an install that has published only `key`.
    fn only(key: &SigningKey) -> impl Fn(&str) -> Option<PublicKey> + '_ {
        move |kid| (kid == key.kid()).then(|| key.public())
    }

    fn b64(bytes: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(bytes)
    }

    fn part(v: &Value) -> String {
        b64(v.to_string().as_bytes())
    }

    /// A token with any header and payload, and any signature bytes.
    fn hand_made(header: Value, payload: Value, signature: &[u8]) -> String {
        format!("{}.{}.{}", part(&header), part(&payload), b64(signature))
    }

    /// A token with any header and payload, properly signed by `key` with its
    /// own algorithm.
    fn signed_by(key: &SigningKey, header: Value, payload: Value) -> String {
        let message = format!("{}.{}", part(&header), part(&payload));
        let signature =
            jsonwebtoken::crypto::sign(message.as_bytes(), &key.encoding_key(), key.alg().jwt())
                .unwrap();
        format!("{message}.{signature}")
    }

    fn hmac(alg: Algorithm, kid: &str, payload: &SessionClaims, secret: &[u8]) -> String {
        let mut header = jsonwebtoken::Header::new(alg);
        header.kid = Some(kid.to_owned());
        jsonwebtoken::encode(
            &header,
            payload,
            &jsonwebtoken::EncodingKey::from_secret(secret).unwrap(),
        )
        .unwrap()
    }

    fn header_of(token: &str) -> Value {
        let first = token.split('.').next().unwrap();
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(first).unwrap()).unwrap()
    }

    fn names(v: &Value) -> Vec<&str> {
        let mut names: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        names.sort();
        names
    }

    #[test]
    fn the_signing_algorithm_is_es384() {
        assert_eq!(SIGNING_ALGORITHM, SigningAlgorithm::Es384);
        assert_eq!(SigningKey::generate().alg(), SigningAlgorithm::Es384);
        assert_eq!(SigningAlgorithm::Es384.as_str(), "ES384");
        assert_eq!(SigningAlgorithm::EdDsa.as_str(), "EdDSA");
        assert_eq!(SigningAlgorithm::Es384.jwt(), Algorithm::ES384);
        assert_eq!(SigningAlgorithm::EdDsa.jwt(), Algorithm::EdDSA);
        for alg in [SigningAlgorithm::EdDsa, SigningAlgorithm::Es384] {
            assert_eq!(SigningAlgorithm::parse(alg.as_str()), Some(alg));
        }
        for bad in ["", "es384", "ES256", "EdDsa", "none", "RS256"] {
            assert_eq!(SigningAlgorithm::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn issued_tokens_verify() {
        let key = SigningKey::generate();
        let issued = claims(ISSUER, at(3600));
        let t = issue(&key, &issued);
        assert!(looks_like_jwt(&t), "{t}");
        assert_eq!(
            header_of(&t),
            json!({"alg": "ES384", "typ": "JWT", "kid": key.kid()})
        );
        // ES384's fixed-size R||S: 96 bytes.
        let signature = t.rsplit('.').next().unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(signature).unwrap().len(), 96);
        let c = verify(&t, only(&key), ISSUER, now()).unwrap();
        assert_eq!((c.sub.as_str(), c.aud.as_str()), (USER, "sekisho"));
        assert_eq!(c, issued);
    }

    #[test]
    fn an_eddsa_key_still_signs_and_verifies() {
        let key = eddsa();
        assert_eq!(key.alg(), SigningAlgorithm::EdDsa);
        assert_eq!(key.private_bytes().len(), 32);
        let issued = claims(ISSUER, at(3600));
        let t = issue(&key, &issued);
        assert_eq!(
            header_of(&t),
            json!({"alg": "EdDSA", "typ": "JWT", "kid": key.kid()})
        );
        assert_eq!(verify(&t, only(&key), ISSUER, now()).unwrap(), issued);
        // The same kid with another EdDSA key is refused.
        assert_eq!(
            verify(&issue(&same_kid(&key), &issued), only(&key), ISSUER, now()),
            Err(TokenError::Invalid)
        );
    }

    #[test]
    fn a_token_works_until_the_second_it_expires() {
        let key = SigningKey::generate();
        let t = issue(&key, &claims(ISSUER, at(1)));
        assert!(verify(&t, only(&key), ISSUER, now()).is_ok());
        let later = now() + time::Duration::SECOND;
        assert_eq!(
            verify(&t, only(&key), ISSUER, later),
            Err(TokenError::Expired)
        );
    }

    #[test]
    fn a_key_rebuilt_from_its_private_bytes_verifies_its_tokens() {
        for alg in [SigningAlgorithm::Es384, SigningAlgorithm::EdDsa] {
            let key = SigningKey::generate_with(alg);
            let again =
                SigningKey::from_private(key.kid().to_owned(), alg, &key.private_bytes()).unwrap();
            assert_eq!(again.alg(), alg);
            assert_eq!(again.public(), key.public());
            let t = issue(&again, &claims(ISSUER, at(3600)));
            assert!(verify(&t, only(&key), ISSUER, now()).is_ok(), "{alg:?}");
        }
    }

    #[test]
    fn signing_keys_have_hex_kids_and_hide_their_private_part() {
        for alg in [SigningAlgorithm::Es384, SigningAlgorithm::EdDsa] {
            let key = SigningKey::generate_with(alg);
            let kid = key.kid();
            assert_eq!(kid.len(), 16, "{kid}");
            assert!(
                kid.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
                "{kid}"
            );
            let other = SigningKey::generate_with(alg);
            assert_ne!(other.kid(), kid);
            assert_ne!(other.private_bytes(), key.private_bytes());
            let shown = format!("{key:?}");
            assert!(shown.contains(kid), "{shown}");
            let private = key.private_bytes();
            assert!(!shown.contains(&b64(&private)), "{shown}");
            assert!(!shown.contains(&format!("{:?}", &private[..])), "{shown}");
            assert!(
                !shown.contains(
                    &private
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                ),
                "{shown}"
            );
        }
    }

    #[test]
    fn es384_known_answer_matches_rfc6979() {
        let key = SigningKey::from_private(
            "0123456789abcdef".into(),
            SigningAlgorithm::Es384,
            &hex(A26_D),
        )
        .unwrap();
        let public = key.public();
        assert_eq!(public.alg, SigningAlgorithm::Es384);
        assert_eq!(public.key.len(), 97);
        assert_eq!(public.key[0], 0x04);
        assert_eq!(public.key[1..49], hex(A26_UX)[..]);
        assert_eq!(public.key[49..], hex(A26_UY)[..]);
        let jwk = public.to_jwk();
        assert_eq!(jwk["x"], b64(&hex(A26_UX)));
        assert_eq!(jwk["y"], b64(&hex(A26_UY)));
        // Signing "sample" with SHA-384 gives A.2.6's r and s as 96 bytes:
        // the fixed-size R||S of RFC 7518, from the deterministic nonce.
        let signature =
            jsonwebtoken::crypto::sign(b"sample", &key.encoding_key(), Algorithm::ES384).unwrap();
        let expected = [hex(A26_R), hex(A26_S)].concat();
        assert_eq!(expected.len(), 96);
        assert_eq!(signature, b64(&expected));
    }

    #[test]
    fn jwk_has_exactly_the_expected_members() {
        let key = SigningKey::generate();
        let jwk = key.public().to_jwk();
        assert_eq!(names(&jwk), ["alg", "crv", "kid", "kty", "use", "x", "y"]);
        assert_eq!(jwk["kty"], "EC");
        assert_eq!(jwk["crv"], "P-384");
        assert_eq!(jwk["use"], "sig");
        assert_eq!(jwk["alg"], "ES384");
        assert_eq!(jwk["kid"], key.kid());
        // 48 bytes each, base64url without padding.
        assert_eq!(jwk["x"].as_str().unwrap().len(), 64);
        assert_eq!(jwk["y"].as_str().unwrap().len(), 64);
        assert_eq!(PublicKey::from_jwk(&jwk), Some(key.public()));
        // Anyone holding only the published JWK can check Sekisho's tokens.
        let t = issue(&key, &claims(ISSUER, at(3600)));
        let parsed: jsonwebtoken::jwk::Jwk = serde_json::from_value(jwk).unwrap();
        let mut v = jsonwebtoken::Validation::new(Algorithm::ES384);
        v.validate_exp = false;
        v.set_audience(&[AUDIENCE]);
        let decoded = jsonwebtoken::decode::<SessionClaims>(
            &t,
            &jsonwebtoken::DecodingKey::from_jwk(&parsed).unwrap(),
            &v,
        );
        assert_eq!(decoded.unwrap().claims.sub, USER);
    }

    #[test]
    fn jwk_coordinates_keep_their_leading_zeros() {
        let key = (0..20_000)
            .map(|_| SigningKey::generate())
            .find(|k| k.public().key[1] == 0)
            .expect("one key in 256 has a zero first byte in x");
        let jwk = key.public().to_jwk();
        assert_eq!(jwk["x"].as_str().unwrap().len(), 64);
        assert_eq!(PublicKey::from_jwk(&jwk), Some(key.public()));
    }

    #[test]
    fn an_eddsa_jwk_matches_rfc_8037() {
        let seed = URL_SAFE_NO_PAD
            .decode("nWGxne_9WmC6hEr0kuwsxERJxWl7MmkZcDusAxyuf2A")
            .unwrap();
        let key =
            SigningKey::from_private("0123456789abcdef".into(), SigningAlgorithm::EdDsa, &seed)
                .unwrap();
        let jwk = key.public().to_jwk();
        assert_eq!(
            jwk,
            json!({
                "kty": "OKP",
                "crv": "Ed25519",
                "use": "sig",
                "alg": "EdDSA",
                "kid": "0123456789abcdef",
                "x": "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo",
            })
        );
        assert_eq!(PublicKey::from_jwk(&jwk), Some(key.public()));
        // Appendix A.4's signature, which Ed25519 always makes the same.
        let message = "eyJhbGciOiJFZERTQSJ9.RXhhbXBsZSBvZiBFZDI1NTE5IHNpZ25pbmc";
        let signature =
            jsonwebtoken::crypto::sign(message.as_bytes(), &key.encoding_key(), Algorithm::EdDSA)
                .unwrap();
        assert_eq!(
            signature,
            "hgyY0il_MGCjP0JzlnLWG1PPOt7-09PGcvMg3AIbQR6dWbhijcNR4ki4iylGjg5BhVsPt9g7sVvpAr_MuM0KAg"
        );
        // Anyone holding only the published JWK can check the tokens of an
        // EdDSA key that has not retired yet.
        let t = issue(&key, &claims(ISSUER, at(3600)));
        let jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(jwk).unwrap();
        let mut v = jsonwebtoken::Validation::new(Algorithm::EdDSA);
        v.validate_exp = false;
        v.set_audience(&[AUDIENCE]);
        let decoded = jsonwebtoken::decode::<SessionClaims>(
            &t,
            &jsonwebtoken::DecodingKey::from_jwk(&jwk).unwrap(),
            &v,
        );
        assert_eq!(decoded.unwrap().claims.sub, USER);
    }

    #[test]
    fn from_jwk_refuses_what_is_not_a_signing_key() {
        let key = SigningKey::generate();
        let good = key.public().to_jwk();
        let edwards = eddsa().public().to_jwk();
        let with = |name: &str, value: Value| {
            let mut jwk = good.clone();
            jwk[name] = value;
            jwk
        };
        let without = |name: &str| {
            let mut jwk = good.clone();
            jwk.as_object_mut().unwrap().remove(name);
            jwk
        };
        assert!(PublicKey::from_jwk(&good).is_some());
        assert!(PublicKey::from_jwk(&edwards).is_some());
        for (what, jwk) in [
            ("another curve", with("crv", json!("P-256"))),
            ("another kty", with("kty", json!("OKP"))),
            ("another alg", with("alg", json!("ES256"))),
            ("a short x", with("x", json!("AAAA"))),
            ("an x that isn't base64url", with("x", json!("!!!"))),
            ("a number for y", with("y", json!(1))),
            ("no x", without("x")),
            ("no y", without("y")),
            ("no kid", without("kid")),
            ("a point off the curve", with("y", good["x"].clone())),
            ("not an object", json!("ES384")),
        ] {
            assert_eq!(PublicKey::from_jwk(&jwk), None, "{what}");
        }
    }

    #[test]
    fn a_stored_key_of_the_wrong_shape_is_an_error() {
        let order = hex(ORDER);
        let zero = vec![0u8; 48];
        for (what, alg, bytes) in [
            ("empty", SigningAlgorithm::Es384, vec![]),
            ("47 bytes", SigningAlgorithm::Es384, vec![1; 47]),
            ("49 bytes", SigningAlgorithm::Es384, vec![1; 49]),
            ("32 bytes as ES384", SigningAlgorithm::Es384, vec![1; 32]),
            ("a zero scalar", SigningAlgorithm::Es384, zero),
            (
                "a scalar equal to the order",
                SigningAlgorithm::Es384,
                order,
            ),
            ("empty seed", SigningAlgorithm::EdDsa, vec![]),
            ("31 bytes", SigningAlgorithm::EdDsa, vec![1; 31]),
            ("33 bytes", SigningAlgorithm::EdDsa, vec![1; 33]),
            ("48 bytes as EdDSA", SigningAlgorithm::EdDsa, vec![1; 48]),
        ] {
            let err =
                SigningKey::from_private("0123456789abcdef".into(), alg, &bytes).expect_err(what);
            let shown = format!("{err} {err:?}");
            assert!(!shown.contains("0101"), "{what}: {shown}");
        }
        // Public keys too.
        let es = SigningKey::generate().public();
        let ed = eddsa().public();
        let mut not_uncompressed = es.key.clone();
        not_uncompressed[0] = 2;
        for (what, alg, bytes) in [
            (
                "an ES384 point of 96 bytes",
                SigningAlgorithm::Es384,
                es.key[1..].to_vec(),
            ),
            (
                "an ES384 point of 98 bytes",
                SigningAlgorithm::Es384,
                [es.key.clone(), vec![0]].concat(),
            ),
            (
                "a point not marked uncompressed",
                SigningAlgorithm::Es384,
                not_uncompressed,
            ),
            (
                "an ES384 key of 32 bytes",
                SigningAlgorithm::Es384,
                ed.key.clone(),
            ),
            (
                "an EdDSA key of 97 bytes",
                SigningAlgorithm::EdDsa,
                es.key.clone(),
            ),
            (
                "an EdDSA key of 31 bytes",
                SigningAlgorithm::EdDsa,
                ed.key[1..].to_vec(),
            ),
        ] {
            assert!(
                PublicKey::from_bytes("0123456789abcdef".into(), alg, bytes).is_err(),
                "{what}"
            );
        }
        assert_eq!(
            PublicKey::from_bytes(
                "0123456789abcdef".into(),
                SigningAlgorithm::Es384,
                es.key.clone()
            )
            .unwrap()
            .key,
            es.key
        );
    }

    #[test]
    fn the_order_constant_is_the_p384_order() {
        // The largest scalar is n - 1; n itself is refused.
        let mut max = hex(ORDER);
        *max.last_mut().unwrap() -= 1;
        assert!(
            SigningKey::from_private("0123456789abcdef".into(), SigningAlgorithm::Es384, &max)
                .is_ok()
        );
    }

    #[test]
    fn the_algorithm_comes_from_the_key_not_the_token() {
        use TokenError::{Invalid, Malformed};
        let es = SigningKey::generate();
        let ed = eddsa();
        let good = claims(ISSUER, at(3600));
        let payload = serde_json::to_value(&good).unwrap();
        let header = |alg: &str, kid: &str| json!({"alg": alg, "typ": "JWT", "kid": kid});
        let jwk = es.public().to_jwk();
        let secrets: [(&str, Vec<u8>); 3] = [
            ("the SEC1 point", es.public().key),
            (
                "the JWK's x",
                jwk["x"].as_str().unwrap().as_bytes().to_vec(),
            ),
            ("the JWK's JSON", jwk.to_string().into_bytes()),
        ];

        let mut cases: Vec<(String, String)> = vec![
            (
                "an EdDSA token under an ES384 key's kid".into(),
                signed_by(&ed, header("EdDSA", es.kid()), payload.clone()),
            ),
            (
                "an ES256 header".into(),
                hand_made(header("ES256", es.kid()), payload.clone(), &[1; 64]),
            ),
            (
                "an ES256 header with a 96-byte signature".into(),
                hand_made(header("ES256", es.kid()), payload.clone(), &[1; 96]),
            ),
            (
                "an RS256 header".into(),
                hand_made(header("RS256", es.kid()), payload.clone(), &[1; 256]),
            ),
            (
                "a PS384 header".into(),
                hand_made(header("PS384", es.kid()), payload.clone(), &[1; 256]),
            ),
            (
                "a critical header nobody knows (RFC 7515 section 4.1.11)".into(),
                signed_by(
                    &es,
                    json!({"alg": "ES384", "typ": "JWT", "kid": es.kid(), "crit": ["x"], "x": 1}),
                    payload.clone(),
                ),
            ),
        ];
        for (what, secret) in &secrets {
            for alg in [Algorithm::HS256, Algorithm::HS384, Algorithm::HS512] {
                cases.push((
                    format!("{alg:?} keyed with {what}"),
                    hmac(alg, es.kid(), &good, secret),
                ));
            }
        }
        for (what, token) in &cases {
            assert_eq!(
                verify(token, only(&es), ISSUER, now()),
                Err(Invalid),
                "{what}"
            );
        }

        // An ES384 token under an EdDSA key's kid, and EdDSA ones keyed with
        // the EdDSA public key.
        let under_ed = signed_by(&es, header("ES384", ed.kid()), payload.clone());
        assert_eq!(verify(&under_ed, only(&ed), ISSUER, now()), Err(Invalid));
        assert_eq!(
            verify(
                &hmac(Algorithm::HS256, ed.kid(), &good, &ed.public().key),
                only(&ed),
                ISSUER,
                now()
            ),
            Err(Invalid)
        );

        // `alg: none` and algorithms jsonwebtoken doesn't know (ES512 is one)
        // never get as far as a key.
        for alg in ["none", "None", "NONE", "ES512", "ES384 ", "HS1", ""] {
            let t = hand_made(header(alg, es.kid()), payload.clone(), b"AAAA");
            assert_eq!(
                verify(&t, only(&es), ISSUER, now()),
                Err(Malformed),
                "{alg}"
            );
        }
        let none = format!("{}.{}.", part(&header("none", es.kid())), part(&payload));
        assert_eq!(verify(&none, only(&es), ISSUER, now()), Err(Malformed));

        // The one right answer still works.
        assert!(verify(&issue(&es, &good), only(&es), ISSUER, now()).is_ok());
    }

    #[test]
    fn malformed_signatures_are_invalid() {
        let key = SigningKey::generate();
        let header = json!({"alg": "ES384", "typ": "JWT", "kid": key.kid()});
        let payload = serde_json::to_value(claims(ISSUER, at(3600))).unwrap();
        let message = format!("{}.{}", part(&header), part(&payload));
        let secret = p384::ecdsa::SigningKey::from_slice(&key.private_bytes()).unwrap();
        let signature: p384::ecdsa::Signature = secret.sign(message.as_bytes());
        let fixed = signature.to_bytes().to_vec();
        assert_eq!(fixed.len(), 96);
        let token = |s: &[u8]| format!("{message}.{}", b64(s));
        assert!(verify(&token(&fixed), only(&key), ISSUER, now()).is_ok());

        let order = hex(ORDER);
        let zero = vec![0u8; 48];
        let (r, s) = fixed.split_at(48);
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("DER encoded", signature.to_der().as_bytes().to_vec()),
            ("95 bytes", fixed[..95].to_vec()),
            ("97 bytes", [fixed.clone(), vec![0]].concat()),
            ("64 bytes", fixed[..64].to_vec()),
            ("132 bytes", [fixed.clone(), fixed[..36].to_vec()].concat()),
            ("96 zero bytes", vec![0; 96]),
            ("r equal to the order", [order.clone(), s.to_vec()].concat()),
            ("s equal to the order", [r.to_vec(), order.clone()].concat()),
            (
                "r and s equal to the order",
                [order.clone(), order.clone()].concat(),
            ),
            ("r zero", [zero.clone(), s.to_vec()].concat()),
            ("s zero", [r.to_vec(), zero].concat()),
            ("r and s swapped", [s.to_vec(), r.to_vec()].concat()),
            ("all ones", vec![0xff; 96]),
        ];
        for (what, bytes) in cases {
            assert_eq!(
                verify(&token(&bytes), only(&key), ISSUER, now()),
                Err(TokenError::Invalid),
                "{what}"
            );
        }
        // A signature that is missing or not even base64url is not a token.
        for signature in ["", "not+base64/"] {
            assert_eq!(
                verify(&format!("{message}.{signature}"), only(&key), ISSUER, now()),
                Err(TokenError::Malformed),
                "{signature:?}"
            );
        }
    }

    #[test]
    fn same_kid_forgery_is_invalid() {
        for key in [SigningKey::generate(), eddsa()] {
            let forger = same_kid(&key);
            assert_eq!(forger.kid(), key.kid());
            assert_ne!(forger.public(), key.public());
            assert_eq!(
                verify(
                    &issue(&forger, &claims(ISSUER, at(3600))),
                    only(&key),
                    ISSUER,
                    now()
                ),
                Err(TokenError::Invalid)
            );
        }
    }

    #[test]
    fn forged_and_foreign_tokens_are_refused() {
        use TokenError::{Expired, Invalid, Malformed, UnknownKey};
        let key = SigningKey::generate();
        let kid = key.kid();
        let forger = same_kid(&key);
        let good = claims(ISSUER, at(3600));
        let payload = serde_json::to_value(&good).unwrap();
        let header = json!({"alg": "ES384", "typ": "JWT", "kid": kid});
        let mut no_sid = payload.clone();
        no_sid.as_object_mut().unwrap().remove("sid");
        let mut aud_list = payload.clone();
        aud_list["aud"] = json!([AUDIENCE]);
        let swapped = {
            let mine = issue(&key, &good);
            let theirs = issue(
                &key,
                &SessionClaims {
                    sub: "someone-else".into(),
                    ..good.clone()
                },
            );
            let sig = mine.rsplit('.').next().unwrap().to_owned();
            let unsigned = theirs.rsplit_once('.').unwrap().0.to_owned();
            format!("{unsigned}.{sig}")
        };
        let cases: Vec<(&str, String, TokenError)> = vec![
            (
                "alg none, no signature",
                format!(
                    "{}.{}.",
                    part(&json!({"alg": "none", "kid": kid})),
                    part(&payload)
                ),
                Malformed,
            ),
            (
                "alg none, some signature",
                hand_made(json!({"alg": "none", "kid": kid}), payload.clone(), b"sig"),
                Malformed,
            ),
            (
                "HS256 keyed with the point",
                hmac(Algorithm::HS256, kid, &good, &key.public().key),
                Invalid,
            ),
            (
                "RS256 header",
                hand_made(
                    json!({"alg": "RS256", "typ": "JWT", "kid": kid}),
                    payload.clone(),
                    &[1; 256],
                ),
                Invalid,
            ),
            (
                "another key with the same kid",
                issue(&forger, &good),
                Invalid,
            ),
            ("a signature over other claims", swapped, Invalid),
            (
                "wrong iss",
                issue(&key, &claims("https://evil.test", at(3600))),
                Invalid,
            ),
            (
                "iss with a trailing slash",
                issue(&key, &claims("https://sekisho.test/", at(3600))),
                Invalid,
            ),
            (
                "wrong aud",
                issue(
                    &key,
                    &SessionClaims {
                        aud: "other".into(),
                        ..good.clone()
                    },
                ),
                Invalid,
            ),
            (
                "aud as a list",
                signed_by(&key, header.clone(), aud_list),
                Invalid,
            ),
            ("no sid", signed_by(&key, header.clone(), no_sid), Invalid),
            (
                "no kid",
                signed_by(&key, json!({"alg": "ES384", "typ": "JWT"}), payload.clone()),
                Invalid,
            ),
            ("exp == now", issue(&key, &claims(ISSUER, at(0))), Expired),
            (
                "exp long past",
                issue(&key, &claims(ISSUER, at(-86_400))),
                Expired,
            ),
            (
                "expired and signed by another key",
                issue(&forger, &claims(ISSUER, at(-86_400))),
                Invalid,
            ),
            (
                "unknown kid",
                issue(&SigningKey::generate(), &good),
                UnknownKey,
            ),
            (
                "two parts",
                "eyJhbGciOiJFUzM4NCJ9.eyJzdWIiOiJ4In0".into(),
                Malformed,
            ),
            ("a header that isn't JSON", "eyJ.eyJ.c2ln".into(), Malformed),
            ("garbage", "garbage".into(), Malformed),
            ("an environment key", "sek_abcdefghijkl_x".into(), Malformed),
            ("empty", String::new(), Malformed),
        ];
        for (what, token, expected) in cases {
            let err = verify(&token, only(&key), ISSUER, now()).expect_err(what);
            assert_eq!(err, expected, "{what}");
            let shown = format!("{err} {err:?}");
            for piece in token.split('.').filter(|p| p.len() >= 8) {
                assert!(!shown.contains(piece), "{what}: {shown}");
            }
        }
    }

    const RESOURCE: &str = "https://gw.test/env/a/mcp";

    fn bound_to(aud: &str) -> SessionClaims {
        SessionClaims {
            aud: aud.into(),
            ..claims(ISSUER, at(3600))
        }
    }

    #[test]
    fn a_resource_token_is_not_a_sekisho_token() {
        let key = SigningKey::generate();
        let t = issue(&key, &bound_to(RESOURCE));
        let c = verify_for_resource(&t, only(&key), ISSUER, RESOURCE, now()).unwrap();
        assert_eq!(c.aud, RESOURCE);
        assert_eq!(
            verify(&t, only(&key), ISSUER, now()),
            Err(TokenError::Invalid)
        );
    }

    #[test]
    fn a_sekisho_token_is_not_a_resource_token() {
        let key = SigningKey::generate();
        let t = issue(&key, &claims(ISSUER, at(3600)));
        assert_eq!(
            verify_for_resource(&t, only(&key), ISSUER, RESOURCE, now()),
            Err(TokenError::Invalid)
        );
    }

    #[test]
    fn a_resource_token_for_another_environment_is_refused() {
        let key = SigningKey::generate();
        let t = issue(&key, &bound_to("https://gw.test/env/b/mcp"));
        assert_eq!(
            verify_for_resource(&t, only(&key), ISSUER, RESOURCE, now()),
            Err(TokenError::Invalid)
        );
    }

    #[test]
    fn a_token_of_another_type_is_refused() {
        let key = SigningKey::generate();
        for typ in [json!("sekisho-caller+jwt"), json!("at+jwt"), Value::Null] {
            let mut header = json!({"alg": "ES384", "kid": key.kid()});
            if !typ.is_null() {
                header["typ"] = typ.clone();
            }
            let signed = |aud: &str| {
                let payload = serde_json::to_value(bound_to(aud)).unwrap();
                signed_by(&key, header.clone(), payload)
            };
            assert_eq!(
                verify(&signed(AUDIENCE), only(&key), ISSUER, now()),
                Err(TokenError::Invalid),
                "{typ}"
            );
            assert_eq!(
                verify_for_resource(&signed(RESOURCE), only(&key), ISSUER, RESOURCE, now()),
                Err(TokenError::Invalid),
                "{typ}"
            );
        }
    }

    #[test]
    fn jwt_shape() {
        let key = SigningKey::generate();
        assert!(looks_like_jwt(&issue(&key, &claims(ISSUER, at(60)))));
        assert!(looks_like_jwt("eyJa.b.c"));
        for bad in [
            "",
            "sek_abcdefghijkl_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "a.b.c",
            "eyJa.b",
            "eyJa.b.c.d",
            "eyJa..c",
            "eyJa.b.",
            ".eyJa.b",
            "eyJa.b+.c",
            "eyJa.b.c=",
            " eyJa.b.c",
            "Bearer eyJa.b.c",
        ] {
            assert!(!looks_like_jwt(bad), "{bad:?}");
        }
    }

    /// Anybody can send a token, and these read it before its signature is
    /// checked. serde_json 1.0.154 overflowed the stack on this, which ends
    /// the process (RUSTSEC-2026-0650).
    #[test]
    fn a_token_of_deeply_nested_json_is_only_refused() {
        let mut nested = "1".to_owned();
        for _ in 0..100 {
            let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
                .replace('\\', "\\u005c")
                .replace('"', "\\u0022");
            nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
        }
        let part = |json: String| URL_SAFE_NO_PAD.encode(json);
        let header = part(format!(r#"{{"alg":"ES384","kid":"k","x":{nested}}}"#));
        let payload = part(format!(r#"{{"aud":"a","x":{nested}}}"#));
        let token = format!("{header}.{payload}.c2ln");
        assert!(looks_like_jwt(&token));
        assert_eq!(unverified_audience(&token), None);
        assert_eq!(unverified_kid(&token), None);
    }
}
