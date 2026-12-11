### Task 2: Dex client, and risk 7 proved against a running Dex

**Files:**
- Create: `crates/sekisho-proto/proto/dex/api.proto` (Dex `v2.46.1`'s `api/v2/api.proto`, byte for byte, LF), `crates/sekisho-auth/{Cargo.toml,src/lib.rs,src/dex.rs}`, `crates/sekisho-auth/tests/{common/mod.rs,dex.yaml,dex.rs}`
- Modify: `crates/sekisho-proto/{build.rs,src/lib.rs,Cargo.toml}`, `Cargo.toml` (`bcrypt`, `async-trait`, `url`), `Cargo.lock`

**Interfaces:**
- Consumes: Task 1's `ConnectorId`; `sekisho_proto::dex` (client stubs only, compiled with `protox` like the others). `bcrypt` is a dev-dependency here (the tests' password hashes) and becomes a dependency in Task 8.
- Produces (`sekisho_auth::dex`):
  - `DexConfig { issuer: Url, http_url: Url, grpc: String, client_id: String, client_secret: String, redirect_uri: Url }` (`Debug` hides the secret). `http_url` is where Sekisho reaches Dex's HTTP; Dex's endpoints are `<http_url><issuer path>/{token,keys}`; browsers get `<issuer>/auth`.
  - `#[async_trait] pub trait Dex: Send + Sync`:
    - `fn authorize_url(&self, state: &str, nonce: &str, code_challenge: &str) -> Url`
    - `async fn sign_in(&self, code: &str, code_verifier: &str, nonce: &str) -> Result<DexIdentity, DexError>`
    - `async fn refresh(&self, refresh_token: &str) -> Result<DexIdentity, DexError>`
    - `async fn put_password(&self, p: &DexPassword) -> Result<(), DexError>` (create, else update)
    - `async fn delete_password(&self, email: &str) -> Result<(), DexError>` (absent is `Ok`)
    - `async fn revoke_refresh(&self, subject: &str) -> Result<(), DexError>` (absent is `Ok`)
    - `async fn connectors(&self) -> Result<Vec<DexConnector>, DexError>`
    - `async fn put_connector(&self, c: &DexConnector, config: &serde_json::Value) -> Result<(), DexError>` (create, else update)
    - `async fn delete_connector(&self, id: &ConnectorId) -> Result<bool, DexError>` (`true` if it existed)
    - `async fn ensure_client(&self) -> Result<(), DexError>`: registers `client_id` with the secret and redirect URI; an existing client with another secret is deleted and created again; one with other redirect URIs is updated.
  - `DexIdentity { subject, email, email_verified: bool, name, groups: Vec<String>, connector_id, connector_user_id: String, refresh_token: Option<String> }` (`Debug` hides the refresh token).
  - `DexPassword { email, bcrypt_hash: String, username, user_id: String }`; `DexConnector { id: ConnectorId, kind: String, name: String }`.
  - `DexError { Refused(String), Unavailable(String), Invalid(String) }`: `Refused` when Dex's token endpoint answers 4xx (`invalid_grant`, `invalid_request`); `Unavailable` on connection errors, timeouts (`DEX_TIMEOUT`) and 5xx; `Invalid` for a reply that fails the ID token checks or a gRPC argument error.
  - `DexClient::new(DexConfig) -> DexClient` (lazy gRPC channel), implementing `Dex`.
  - `verify_id_token(token: &str, keys: &JwkSet, expect: &IdTokenCheck, now: OffsetDateTime) -> Result<IdTokenClaims, DexError>`: signature by the JWK whose `kid` matches (any algorithm the JWK names), `iss` = issuer, `aud` contains the client ID, `nonce` matches, `exp > now`. `DexClient` fetches `keys` once and again on an unknown `kid`.
- `tests/dex.yaml`: issuer `http://dex.test:5556/dex`, `storage: memory`, `web.http: 0.0.0.0:5556`, `grpc.addr: 0.0.0.0:5557`, `enablePasswordDB: true`, `oauth2.skipApprovalScreen: true`, `expiry.refreshTokens.reuseInterval: 3s`. `common::dex()` starts `ghcr.io/dexidp/dex:v2.46.1` with it (`dex serve /etc/dex/sekisho.yaml`, `DEX_API_CONNECTORS_CRUD=true`) and returns a `DexClient` whose `http_url` and `grpc` are the mapped ports. `common::browse_sign_in(authorize_url, email, password) -> String` plays the browser: it rewrites the issuer's origin to the mapped port, follows relative redirects, posts `login` and `password` to the form's `action`, and stops at the redirect to `redirect_uri`, returning its `code`.

- [ ] **Step 1: Write the failing tests:**

```rust
// src/dex.rs unit tests: verify_id_token with tokens signed by a test Ed25519 key and its JWK
#[test] fn id_token_checks() { /* good → Ok; wrong iss, aud, nonce, expired, unknown kid, bad signature → Err(Invalid) */ }

// tests/dex.rs (Docker; real Dex v2.46.1)
#[tokio::test] async fn a_local_password_signs_in_with_federated_ids() {
    let dex = common::dex().await;
    dex.ensure_client().await.unwrap();
    dex.put_password(&pw("ada@example.com", "u-ada")).await.unwrap(); // bcrypt cost 12
    let code = common::browse_sign_in(dex.authorize_url("s", "n", &challenge), "ada@example.com", PASSWORD).await;
    let id = dex.sign_in(&code, &verifier, "n").await.unwrap();
    assert_eq!((id.connector_id.as_str(), id.connector_user_id.as_str()), ("local", "u-ada"));
    assert!(id.refresh_token.is_some() && !id.subject.is_empty());
}
#[tokio::test] async fn refresh_is_refused_once_the_password_is_deleted() { /* Refused */ }
#[tokio::test] async fn a_second_sign_in_replaces_the_first_refresh_token() {
    // Dex keeps one refresh token per user and client (design risk 7, ACH's finding)
    // first token → Refused; second → Ok
}
#[tokio::test] async fn revoking_the_refresh_token_ends_the_dex_sign_in() { /* revoke_refresh(subject) → refresh Refused */ }
#[tokio::test] async fn connectors_round_trip() {
    // put github {clientID, clientSecret, redirectURI}; listed; renamed; deleted → true; again → false
}
#[tokio::test] async fn ensure_client_is_idempotent_and_replaces_a_wrong_secret() {}
#[tokio::test] async fn an_unreachable_dex_is_unavailable() { /* closed port: refresh and put_password → Unavailable within 11 s */ }
```

- [ ] **Step 2: Run** `cargo test -p sekisho-auth` — Expected: FAIL.
- [ ] **Step 3: Implement.** Token calls are form posts with HTTP Basic client authentication; Sekisho sends PKCE `S256` to Dex too. Groups come from Dex's `groups` claim (each connector's `claimMapping` sets the upstream claim). `Refused` vs `Unavailable` is the line the refresh and the sweep depend on: test both.
- [ ] **Step 4: Run** the same command — Expected: PASS. Note in the ledger what the run proved for risk 7 (flags, one refresh token per user and client, `RevokeRefresh` without a flag).
- [ ] **Step 5: Commit** `Cargo.toml Cargo.lock crates/sekisho-proto crates/sekisho-auth` — `feat(auth): Dex client, proved against Dex v2.46.1`.

