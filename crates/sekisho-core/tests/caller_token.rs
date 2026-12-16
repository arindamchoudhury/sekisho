//! What a caller token says about its caller (D266, D341).

use sekisho_core::caller_token::{self, CallerClaims, CallerKind};
use sekisho_core::session_token::SigningKey;
use time::macros::datetime;

const ISSUER: &str = "https://sekisho.test";
const AGENT: &str = "https://agent.example.com/a2a";

#[test]
fn caller_claims_carry_kind_and_no_email_name_or_groups() {
    let key = SigningKey::generate();
    let now = datetime!(2026-12-10 12:00 UTC);
    for (kind, word) in [(CallerKind::Person, "person"), (CallerKind::Agent, "agent")] {
        let claims = CallerClaims::new(
            ISSUER,
            "0194c4f0-7b7e-7000-8000-000000000001",
            kind,
            "dev",
            Some("sek_abc"),
            AGENT,
            now,
        );
        let token = caller_token::issue(&key, &claims);
        let body = caller_token::unverified_claims(&token).unwrap();
        let mut names: Vec<&str> = body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        names.sort();
        // `act` is there only for a person acting as an agent: nothing
        // makes one yet. No email, name or group, ever.
        assert_eq!(
            names,
            [
                "aud", "env", "exp", "iat", "iss", "jti", "key", "kind", "sub"
            ]
        );
        assert_eq!(body["kind"], word);
        let verified = caller_token::verify(
            &token,
            |kid| (kid == key.kid()).then(|| key.public()),
            ISSUER,
            AGENT,
            now,
        )
        .unwrap();
        assert_eq!(verified.kind, kind);
    }
}
