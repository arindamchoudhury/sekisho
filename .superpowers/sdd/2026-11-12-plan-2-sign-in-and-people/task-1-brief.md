### Task 1: Session tokens, access and key states in the core

**Files:**
- Create: `crates/sekisho-core/src/session_token.rs`, `crates/sekisho-core/src/access.rs`
- Modify: `crates/sekisho-core/src/{lib,names,keys}.rs`, `crates/sekisho-core/Cargo.toml`, `Cargo.toml`, `Cargo.lock`, `crates/sekisho-server/src/api/keys.rs` (state name)

**Interfaces:**
- Consumes: plan 1's `names` rules, `keys::{KeyState, effective_state, hash_secret}`.
- Produces:
  - `names::GroupName` and `names::ConnectorId`, `parse(&str) -> Result<_, NameError>` and `as_str()`, with environment-name rules; `ConnectorId::parse("local")` is an error.
  - `keys::random_secret() -> String`: 32 OS-random bytes, base64url without padding.
  - `keys::KeyState::Invalid`; `keys::with_access(state: KeyState, owner_can_use: bool) -> KeyState`: `Active` becomes `Invalid` without access, every other state stays. The API's state name is `invalid`.
  - `access::Access { disabled: bool, idp_refused: bool, groups: BTreeSet<String> }` (groups: identity provider's plus Sekisho's).
  - `access::can_use(&Access, access_groups: &[String]) -> bool`: not disabled, not refused, and a shared group.
  - `access::is_admin(marked: bool, &Access, admin_groups: &[String]) -> bool`: false when disabled.
  - `session_token`:
    - `ACCESS_TOKEN_LIFETIME: Duration` (1 h), `AUDIENCE: &str` (`"sekisho"`);
    - `SessionClaims { iss, sub, aud, sid, client_id: String, iat: i64, exp: i64 }` (serde);
    - `SigningKey::generate() -> SigningKey`, `SigningKey::from_seed(kid: String, seed: [u8; 32])`, `.kid()`, `.seed() -> &[u8; 32]`, `.public() -> PublicKey`; `Debug` hides the seed; `kid` is 16 lowercase hex characters;
    - `PublicKey { kid: String, x: [u8; 32] }` with `to_jwk() -> serde_json::Value` (`{"kty":"OKP","crv":"Ed25519","use":"sig","alg":"EdDSA","kid","x"}`);
    - `issue(&SigningKey, &SessionClaims) -> String` (header `alg: EdDSA`, `typ: JWT`, `kid`);
    - `verify(token: &str, key: impl Fn(&str) -> Option<PublicKey>, issuer: &str, now: OffsetDateTime) -> Result<SessionClaims, TokenError>`: EdDSA only, `kid` required, `iss` and `aud` exact, `exp > now`;
    - `TokenError { Malformed, UnknownKey, Invalid, Expired }`, whose `Display` never quotes the token;
    - `looks_like_jwt(&str) -> bool` (three base64url parts, the first starting `eyJ`).

- [ ] **Step 1: Write the failing tests** (unit tests in each module):

```rust
#[test] fn issued_tokens_verify() {
    let key = SigningKey::generate();
    let t = issue(&key, &claims("https://sekisho.test", now + 3600));
    assert!(looks_like_jwt(&t));
    let c = verify(&t, |kid| (kid == key.kid()).then(|| key.public()), "https://sekisho.test", now).unwrap();
    assert_eq!((c.sub.as_str(), c.aud.as_str()), (USER, "sekisho"));
}
#[test] fn forged_and_foreign_tokens_are_refused() {
    // each is Err, none panics: alg none; HS256 keyed with the public x; RS256 header;
    // another key with the same kid; wrong iss; wrong aud; exp == now (Expired);
    // unknown kid (UnknownKey); no kid; two parts; "garbage"; "sek_abcdefghijkl_x"
}
#[test] fn jwk_matches_rfc_8037() {
    // RFC 8037 A.1: seed nWGxne_9WmC6hEr0kuwsxERJxWl7MmkZcDusAxyuf2A
    // → x = "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo"
}
#[test] fn access_needs_a_shared_group() {
    // {a,b} vs [b] → true; vs [] → false; vs [c] → false;
    // disabled or idp_refused → false whatever the groups
}
#[test] fn admins_by_mark_or_group() { /* marked → true; group in admin_groups → true; disabled → false */ }
#[test] fn invalid_ranks_below_revoked_expired_suspended() {
    for s in [KeyState::Revoked, KeyState::Expired, KeyState::Suspended] { assert_eq!(with_access(s, false), s); }
    assert_eq!(with_access(KeyState::Active, false), KeyState::Invalid);
    assert_eq!(with_access(KeyState::Active, true), KeyState::Active);
}
#[test] fn group_and_connector_names() { /* "data-team" ok; "acme:team", "Data" refused; ConnectorId "local" refused */ }
```

- [ ] **Step 2: Run** `cargo test -p sekisho-core` — Expected: FAIL (not defined).
- [ ] **Step 3: Implement** with jsonwebtoken (`EncodingKey::from_ed_der` over the PKCS#8 v1 DER of the seed, prefix `302e020100300506032b657004220420`; `DecodingKey::from_ed_der(x)`; `Validation` with `algorithms = [EdDSA]`, `leeway = 0`, `iss` and `aud` set) and ed25519-dalek (`SigningKey::from_bytes(seed).verifying_key()` for `x`). Add the dependencies to `[workspace.dependencies]`; run `pin-versions.sh --lock --since HEAD` and apply its pins.
- [ ] **Step 4: Run** `cargo test --workspace` (the server's key states now include `invalid`), `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` — Expected: PASS.
- [ ] **Step 5: Commit** `Cargo.toml Cargo.lock crates/sekisho-core crates/sekisho-server/src/api/keys.rs` — `feat(core): session tokens, access rules and the invalid key state`.

