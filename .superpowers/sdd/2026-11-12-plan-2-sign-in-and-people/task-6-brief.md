### Task 6: The OAuth server: code flow, refresh with Dex, revocation, and the daily IdP check

**Files:**
- Create: `crates/sekisho-auth/src/{clients,oauth,tokens,revalidate,sweep,pages}.rs`, `crates/sekisho-auth/tests/oauth.rs`, `crates/sekisho-testkit/src/fake_dex.rs`
- Modify: `crates/sekisho-auth/src/lib.rs`, `crates/sekisho-auth/Cargo.toml` (dev-dependency on `sekisho-testkit`, as tokio does with tokio-test)

**Interfaces:**
- Consumes: Task 2's `Dex`, Tasks 3–5 (store, `AuthCache`).
- Produces:
  - `AuthState { store: Store, secret_box: SecretBox, dex: Arc<dyn Dex>, cache: Arc<AuthCache>, public_url: Url, bootstrap_sha256: [u8; 32], clock }`; `sekisho_auth::router(AuthState) -> Router`, with the routes below (Tasks 7 and 8 add theirs).
  - `GET /.well-known/oauth-authorization-server` (RFC 8414): `issuer` (= `SEKISHO_PUBLIC_URL` exactly), `authorization_endpoint`, `token_endpoint`, `device_authorization_endpoint`, `revocation_endpoint`, `jwks_uri`, `response_types_supported: ["code"]`, `grant_types_supported` (`authorization_code`, `refresh_token`, `urn:ietf:params:oauth:grant-type:device_code`), `code_challenge_methods_supported: ["S256"]`, `token_endpoint_auth_methods_supported: ["none"]`, `authorization_response_iss_parameter_supported: true`.
  - `GET /oauth/jwks`: `{"keys": [...]}` from `published_keys`, `Content-Type: application/jwk-set+json`.
  - `GET /oauth/authorize`: an unknown client or a redirect URI `clients::redirect_allowed` refuses → 400 error page, no redirect. Otherwise errors redirect with `error`, `state`, `iss`: `unsupported_response_type`, `invalid_request` (no `code_challenge`, or a method other than `S256`). Valid: save the request, redirect to Dex's `authorize_url` with our state, nonce and challenge.
  - `GET /oauth/callback?code&state` (or `error`): take the request; `dex.sign_in`; `store.sign_in`; save the Dex refresh token; then a code redirect `?code&state&iss`, or `error=access_denied` (Dex's error, a disabled user, an unknown local account, no Dex refresh token).
  - `POST /oauth/token` (form, `client_id` required): `authorization_code` (code, `redirect_uri`, `code_verifier`) → a new session; `refresh_token` → `begin_refresh`, then `revalidate`, then rotate; answers `{access_token, token_type: "Bearer", expires_in: 3600, refresh_token}` with `Cache-Control: no-store`. Errors are RFC 6749 JSON: `invalid_grant` (with `error_description` `"refresh token rotation in progress"` for `ReusedInGrace`), `invalid_client`, `unsupported_grant_type`, `temporarily_unavailable` (503, Dex unreachable or no signing key).
  - `POST /oauth/revoke` (RFC 7009): a refresh token ends its session; an access token is verified and ends its session; always 200.
  - `clients::{CLI: &str = "sekisho-cli", find(&str) -> Option<&'static Client>, redirect_allowed(&Client, &str) -> bool}`.
  - `revalidate::revalidate(&AuthState, user: Uuid) -> Result<(), Revalidation>` with `Revalidation { Refused, Unavailable, Internal }`: on a spawned task (a client hanging up can't cancel it), lock the user's Dex token, `dex.refresh` within `DEX_TIMEOUT`, store the rotated token and the refreshed identity (`store.sign_in`), commit. `Refused` (or no stored token) ends every session of the user and marks them refused at the IdP (`mark_idp_refused`); `Unavailable` changes nothing.
  - `sweep::check_key_owners(&AuthState, now) -> Result<SweepReport>`: `claim_idp_checks`, then `revalidate` each; `Unavailable` gives the claim back (`idp_checked_at` reset) so the next sweep retries.
  - `sekisho_testkit::FakeDex`: identities by code, refresh outcomes and delays you set, a log of every refresh token it was shown.

- [ ] **Step 1: Write the failing tests** (`tests/oauth.rs`, in-process router, `FakeDex`):

```rust
#[tokio::test] async fn metadata_names_every_endpoint_and_iss_support() {}
#[tokio::test] async fn jwks_publishes_the_signing_keys() { /* an issued token verifies with the published JWK */ }
#[tokio::test] async fn authorize_never_redirects_to_an_unregistered_uri() {
    for uri in ["http://localhost:8000/cb", "https://127.0.0.1/cb", "http://127.0.0.1.evil.com/cb",
                "http://user@127.0.0.1:9/cb", "http://127.0.0.1:9/cb#x", "http://10.0.0.1:9/cb"] { /* 400, no Location */ }
    // unknown client_id → 400, no Location
}
#[tokio::test] async fn authorize_errors_redirect_with_state_and_iss() { /* no PKCE; plain; response_type=token */ }
#[tokio::test] async fn the_code_flow_issues_a_session() {
    // authorize → Dex URL; callback → 302 to redirect_uri with code, state, iss == public URL;
    // token → access token verifies, sub = the user, groups recorded; refresh token present
}
#[tokio::test] async fn a_code_works_once() { /* second use, wrong verifier, other client, after 60 s → invalid_grant */ }
#[tokio::test] async fn a_disabled_user_is_refused_at_the_callback() { /* error=access_denied&iss=… */ }
#[tokio::test] async fn refresh_rechecks_dex_and_rotates() { /* FakeDex saw the stored token; the new Dex token is stored */ }
#[tokio::test] async fn a_dex_refusal_ends_every_session_of_the_user() { /* both sessions' tokens → invalid_grant; their keys invalid */ }
#[tokio::test] async fn an_unreachable_dex_keeps_the_session() { /* 503 temporarily_unavailable; the same refresh token works later */ }
#[tokio::test] async fn concurrent_refreshes_share_one_dex_token() { /* two sessions, 10 rounds: FakeDex never sees a token twice */ }
#[tokio::test] async fn a_client_hanging_up_mid_refresh_keeps_the_rotated_dex_token() {
    // FakeDex delays 500 ms; the request future is dropped after 100 ms; then the stored Dex token is the rotated one
}
#[tokio::test] async fn revoking_a_refresh_token_ends_its_session() { /* unknown token → 200 too */ }
#[tokio::test] async fn the_sweep_makes_a_dropped_owners_keys_invalid() { /* Refused → key Invalid, sessions ended; Unavailable → retried next sweep */ }
```

- [ ] **Step 2: Run** `cargo test -p sekisho-auth --test oauth` — Expected: FAIL.
- [ ] **Step 3: Implement.** Pages share one escaped layout (`pages.rs`) with the Global Constraints' headers.
- [ ] **Step 4: Run** `cargo test -p sekisho-auth` — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-auth crates/sekisho-testkit` — `feat(auth): OAuth 2.1 server with Dex re-checks`.

