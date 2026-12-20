//! Delegated tokens (D342): what a person who may Run an agent holds to work
//! as it. Every check a verifier makes, and that no other verifier takes it.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::EncodingKey;
use p384::pkcs8::EncodePrivateKey;
use sekisho_core::caller_token::{self, CallerClaims, CallerKind};
use sekisho_core::delegated_token::{
    DelegatedClaims, MAX_LIFETIME, TYP, is_delegated, issue, verify,
};
use sekisho_core::session_token;
use sekisho_core::session_token::{
    PublicKey, SessionClaims, SigningAlgorithm, SigningKey, TokenError,
};
use serde_json::{Value, json};
use time::macros::datetime;
use time::{Duration, OffsetDateTime};

const ISSUER: &str = "https://sekisho.test";
const GATEWAY: &str = "https://gw.test";
const AGENT: &str = "0194c4f0-7b7e-7000-8000-0000000000a1";
const PERSON: &str = "0194c4f0-7b7e-7000-8000-000000000001";
const SESSION: &str = "0194c4f0-7b7e-7000-8000-000000000002";

fn now() -> OffsetDateTime {
    datetime!(2026-12-20 12:00 UTC)
}

fn only(key: &SigningKey) -> impl Fn(&str) -> Option<PublicKey> + '_ {
    move |kid| (kid == key.kid()).then(|| key.public())
}

/// The claims of a person acting as the agent in `dev`, for a session that
/// lasts well past the hour.
fn claims() -> DelegatedClaims {
    DelegatedClaims::new(
        ISSUER,
        GATEWAY,
        AGENT,
        PERSON,
        SESSION,
        "dev",
        now(),
        now() + Duration::days(7),
    )
}

fn check(key: &SigningKey, token: &str) -> Result<DelegatedClaims, TokenError> {
    verify(token, only(key), ISSUER, GATEWAY, now(), None)
}

fn part(v: &Value) -> String {
    URL_SAFE_NO_PAD.encode(v.to_string())
}

/// A token with any header and payload, properly signed by an ES384 `key`.
fn forge(key: &SigningKey, header: &Value, payload: &Value) -> String {
    let message = format!("{}.{}", part(header), part(payload));
    let secret = p384::SecretKey::from_slice(&key.private_bytes()).unwrap();
    let der = secret.to_pkcs8_der().unwrap();
    let signature = jsonwebtoken::crypto::sign(
        message.as_bytes(),
        &EncodingKey::from_ec_der(der.as_bytes()),
        jsonwebtoken::Algorithm::ES384,
    )
    .unwrap();
    format!("{message}.{signature}")
}

fn header(key: &SigningKey) -> Value {
    json!({"alg": "ES384", "typ": TYP, "kid": key.kid()})
}

fn body(c: &DelegatedClaims) -> Value {
    serde_json::to_value(c).unwrap()
}

fn payload(token: &str) -> Value {
    serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(token.split('.').nth(1).unwrap())
            .unwrap(),
    )
    .unwrap()
}

#[test]
fn a_token_round_trips_and_says_what_it_is() {
    let key = SigningKey::generate();
    let issued = claims();
    let token = issue(&key, &issued);
    assert_eq!(check(&key, &token).unwrap(), issued);

    let head: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(token.split('.').next().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        head,
        json!({"alg": "ES384", "typ": "sekisho-delegated+jwt", "kid": key.kid()})
    );
    let mut names: Vec<String> = payload(&token)
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "act", "aud", "env", "exp", "iat", "iss", "jti", "nbf", "sid", "sub"
        ]
    );
    let p = payload(&token);
    assert_eq!(p["sub"], AGENT);
    assert_eq!(p["act"], json!({"sub": PERSON}));
    assert_eq!(p["sid"], SESSION);
    assert_eq!(p["env"], "dev");
    assert_eq!(p["aud"], GATEWAY);
    assert_eq!(p["nbf"], p["iat"]);
    // No email, name or group of anyone.
    assert_eq!(p.as_object().unwrap().len(), 10);
}

#[test]
fn the_token_lasts_an_hour_at_most_and_never_past_the_session() {
    assert_eq!(MAX_LIFETIME, Duration::seconds(3600));
    let long = claims();
    assert_eq!(long.exp - long.iat, 3600);
    assert_eq!(long.jti.len(), 32);
    assert_ne!(claims().jti, claims().jti);

    let ends = now() + Duration::minutes(10);
    let short = DelegatedClaims::new(ISSUER, GATEWAY, AGENT, PERSON, SESSION, "dev", now(), ends);
    assert_eq!(short.exp, ends.unix_timestamp());
    // A session that has already ended gives a token that is already over.
    let over = DelegatedClaims::new(
        ISSUER,
        GATEWAY,
        AGENT,
        PERSON,
        SESSION,
        "dev",
        now(),
        now() - Duration::seconds(5),
    );
    let key = SigningKey::generate();
    assert_eq!(check(&key, &issue(&key, &over)), Err(TokenError::Expired));
}

#[test]
fn it_verifies_until_exp_with_no_leeway() {
    let key = SigningKey::generate();
    let token = issue(&key, &claims());
    let last = now() + Duration::seconds(3599);
    assert!(verify(&token, only(&key), ISSUER, GATEWAY, last, None).is_ok());
    assert_eq!(
        verify(
            &token,
            only(&key),
            ISSUER,
            GATEWAY,
            now() + MAX_LIFETIME,
            None
        ),
        Err(TokenError::Expired)
    );
}

#[test]
fn a_delegated_token_is_refused_as_a_session_token_and_as_a_caller_token() {
    let key = SigningKey::generate();
    let token = issue(&key, &claims());
    // Whatever audience a session verifier is told to expect.
    for audience in [session_token::AUDIENCE, GATEWAY] {
        assert_eq!(
            session_token::verify_for_resource(&token, only(&key), ISSUER, audience, now()),
            Err(TokenError::Invalid),
            "{audience}"
        );
    }
    assert_eq!(
        session_token::verify(&token, only(&key), ISSUER, now()),
        Err(TokenError::Invalid)
    );
    assert_eq!(
        caller_token::verify(&token, only(&key), ISSUER, GATEWAY, now()),
        Err(TokenError::Invalid)
    );
    assert!(is_delegated(&token));
}

#[test]
fn a_session_token_and_a_caller_token_are_refused_as_delegated() {
    let key = SigningKey::generate();
    let session = session_token::issue(
        &key,
        &SessionClaims {
            iss: ISSUER.into(),
            sub: PERSON.into(),
            aud: GATEWAY.into(),
            sid: SESSION.into(),
            client_id: "sekisho-cli".into(),
            iat: now().unix_timestamp(),
            exp: now().unix_timestamp() + 3600,
        },
    );
    let mut acting = CallerClaims::new(
        ISSUER,
        AGENT,
        CallerKind::Agent,
        "dev",
        None,
        GATEWAY,
        now(),
    );
    acting.act = Some(caller_token::Actor { sub: PERSON.into() });
    let caller = caller_token::issue(&key, &acting);
    for token in [&session, &caller] {
        assert_eq!(check(&key, token), Err(TokenError::Invalid));
        assert!(!is_delegated(token));
    }
    for garbage in ["", "abc", "a.b.c", "eyJ.eyJ.x"] {
        assert!(!is_delegated(garbage), "{garbage}");
    }
}

#[test]
fn the_header_type_issuer_and_audience_are_pinned() {
    let key = SigningKey::generate();
    let good = body(&claims());
    for typ in [
        "JWT",
        "sekisho-caller+jwt",
        "at+jwt",
        "SEKISHO-DELEGATED+JWT",
    ] {
        let head = json!({"alg": "ES384", "typ": typ, "kid": key.kid()});
        assert_eq!(
            check(&key, &forge(&key, &head, &good)),
            Err(TokenError::Invalid),
            "{typ}"
        );
    }
    let no_typ = json!({"alg": "ES384", "kid": key.kid()});
    assert_eq!(
        check(&key, &forge(&key, &no_typ, &good)),
        Err(TokenError::Invalid)
    );
    for (name, value) in [
        ("aud", "https://other.test"),
        ("aud", "sekisho"),
        ("iss", "https://evil.test"),
    ] {
        let mut bad = good.clone();
        bad[name] = value.into();
        assert_eq!(
            check(&key, &forge(&key, &header(&key), &bad)),
            Err(TokenError::Invalid),
            "{name} {value}"
        );
    }
    // The same token for the right audience is fine.
    assert!(check(&key, &forge(&key, &header(&key), &good)).is_ok());
}

#[test]
fn a_lifetime_past_an_hour_is_refused_whatever_the_signature_says() {
    let key = SigningKey::generate();
    let mut c = claims();
    c.exp = c.iat + 3601;
    assert_eq!(
        check(&key, &forge(&key, &header(&key), &body(&c))),
        Err(TokenError::Invalid)
    );
    c.exp = c.iat + 3600;
    assert!(check(&key, &forge(&key, &header(&key), &body(&c))).is_ok());
    // Not before must not be after expiry either: a token whose window is
    // longer than an hour by starting early is as long.
    let mut early = claims();
    early.iat = now().unix_timestamp() - 7200;
    early.nbf = early.iat;
    early.exp = now().unix_timestamp() + 60;
    assert_eq!(
        check(&key, &forge(&key, &header(&key), &body(&early))),
        Err(TokenError::Invalid)
    );
}

#[test]
fn a_token_that_outlives_the_session_fails_a_verifier_that_knows_its_end() {
    let key = SigningKey::generate();
    let c = claims();
    // Forged to outlast a session that ends in ten minutes.
    let token = forge(&key, &header(&key), &body(&c));
    let ends = now() + Duration::minutes(10);
    assert_eq!(
        verify(&token, only(&key), ISSUER, GATEWAY, now(), Some(ends)),
        Err(TokenError::Invalid)
    );
    // One that ends with it, or before, passes.
    let exact = DelegatedClaims::new(ISSUER, GATEWAY, AGENT, PERSON, SESSION, "dev", now(), ends);
    let token = issue(&key, &exact);
    assert!(verify(&token, only(&key), ISSUER, GATEWAY, now(), Some(ends)).is_ok());
    assert!(
        verify(
            &token,
            only(&key),
            ISSUER,
            GATEWAY,
            now(),
            Some(ends - Duration::seconds(1))
        )
        .is_err()
    );
}

#[test]
fn the_actor_is_needed_and_is_someone_else() {
    let key = SigningKey::generate();
    let good = body(&claims());

    let mut no_act = good.clone();
    no_act.as_object_mut().unwrap().remove("act");
    assert_eq!(
        check(&key, &forge(&key, &header(&key), &no_act)),
        Err(TokenError::Invalid)
    );
    for act in [json!({}), json!(null), json!("p"), json!({"sub": 1})] {
        let mut bad = good.clone();
        bad["act"] = act.clone();
        assert_eq!(
            check(&key, &forge(&key, &header(&key), &bad)),
            Err(TokenError::Invalid),
            "{act}"
        );
    }
    // A person acting as themselves is no delegation.
    let mut same = good.clone();
    same["act"] = json!({"sub": AGENT});
    assert_eq!(
        check(&key, &forge(&key, &header(&key), &same)),
        Err(TokenError::Invalid)
    );
}

#[test]
fn the_parties_the_session_and_the_environment_must_be_well_formed() {
    let key = SigningKey::generate();
    let good = body(&claims());
    for (path, value) in [
        ("sub", json!("report-bot")),
        ("sid", json!("not-a-uuid")),
        ("env", json!("Dev Team")),
        ("env", json!("")),
        ("jti", json!("")),
    ] {
        let mut bad = good.clone();
        bad[path] = value.clone();
        assert_eq!(
            check(&key, &forge(&key, &header(&key), &bad)),
            Err(TokenError::Invalid),
            "{path} {value}"
        );
    }
    let mut bad = good.clone();
    bad["act"] = json!({"sub": "ada@example.com"});
    assert_eq!(
        check(&key, &forge(&key, &header(&key), &bad)),
        Err(TokenError::Invalid)
    );
    // Claims it never has are refused, not ignored.
    let mut extra = good.clone();
    extra["groups"] = json!(["admins"]);
    assert_eq!(
        check(&key, &forge(&key, &header(&key), &extra)),
        Err(TokenError::Invalid)
    );
}

#[test]
fn not_before_is_kept() {
    let key = SigningKey::generate();
    let mut c = claims();
    c.nbf = c.iat + 600;
    assert_eq!(
        check(&key, &forge(&key, &header(&key), &body(&c))),
        Err(TokenError::Invalid)
    );
    // Once it is time, it works.
    let token = forge(&key, &header(&key), &body(&c));
    assert!(
        verify(
            &token,
            only(&key),
            ISSUER,
            GATEWAY,
            now() + Duration::seconds(600),
            None
        )
        .is_ok()
    );
    // A second or two of clock difference between replicas is not a refusal.
    let mut near = claims();
    near.nbf = near.iat + 2;
    assert!(check(&key, &forge(&key, &header(&key), &body(&near))).is_ok());
}

#[test]
fn the_key_decides_the_algorithm_and_an_unknown_key_is_refused() {
    let es = SigningKey::generate();
    let ed = SigningKey::generate_with(SigningAlgorithm::EdDsa);
    // An EdDSA key published before the switch still verifies its tokens.
    let old = issue(&ed, &claims());
    assert!(check(&ed, &old).is_ok());
    let head: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(old.split('.').next().unwrap())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(head["alg"], "EdDSA");
    // Once that key is no longer published, only then is it refused.
    assert_eq!(check(&es, &old), Err(TokenError::UnknownKey));
    // An EdDSA header under an ES384 key's kid, and the reverse.
    let swapped = json!({"alg": "EdDSA", "typ": TYP, "kid": es.kid()});
    assert_eq!(
        check(&es, &forge(&es, &swapped, &body(&claims()))),
        Err(TokenError::Invalid)
    );
    // A forged signature never verifies, and is never quoted.
    let other = SigningKey::from_private(
        es.kid().to_owned(),
        SigningAlgorithm::Es384,
        &SigningKey::generate().private_bytes(),
    )
    .unwrap();
    let forged = issue(&other, &claims());
    let err = check(&es, &forged).unwrap_err();
    assert_eq!(err, TokenError::Invalid);
    let shown = format!("{err} {err:?}");
    for piece in forged.split('.').filter(|p| p.len() >= 8) {
        assert!(!shown.contains(piece), "{shown}");
    }
    // `alg: none` never reaches a key.
    let none = format!(
        "{}.{}.AAAA",
        part(&json!({"alg": "none", "typ": TYP, "kid": es.kid()})),
        part(&body(&claims()))
    );
    assert_eq!(check(&es, &none), Err(TokenError::Malformed));
}
