### Task 10: End-to-end acceptance with Dex and agentgateway

**Files:**
- Create: `e2e/dex.yaml`, `crates/sekisho-e2e/tests/people.rs`
- Modify: `e2e/docker-compose.yml`, `crates/sekisho-e2e/{Cargo.toml,src/lib.rs}`, `crates/sekisho-e2e/tests/e2e.rs` (seeding), `README.md` (status; how to get a first token with the device flow before plan 4's CLI; which Dex connectors ask the identity provider again at each refresh, and that SAML's uses Dex's cached identity), `.claude/CLAUDE.md` (status line), `.claude/skills/working-with-agentgateway/SKILL.md` (a row: session tokens checked in `extAuthz`, `jwtAuth` modes)

**Interfaces:**
- Consumes: everything above.
- Produces:
  - Compose: a one-shot `dex-db` service (`postgres:18`, `psql -h postgres -U postgres -c 'CREATE DATABASE dex'`, an existing database is fine); `dex` (`ghcr.io/dexidp/dex:v2.46.1`, `dex serve /etc/dex/sekisho.yaml`, `./dex.yaml` mounted read-only, `DEX_API_CONNECTORS_CRUD: "true"`, `127.0.0.1:5556:5556` published, gRPC 5557 not published); `sekisho` gains `SEKISHO_PUBLIC_URL: http://127.0.0.1:18080`, `SEKISHO_DEX_ISSUER: http://127.0.0.1:5556/dex`, `SEKISHO_DEX_URL: http://dex:5556`, `SEKISHO_DEX_GRPC: dex:5557`.
  - `e2e/dex.yaml`: as Task 2's, with issuer `http://127.0.0.1:5556/dex` and `storage: postgres` (`host: postgres`, `database: dex`, `ssl.mode: disable`).
  - `sekisho_e2e` helpers: `Tokens { access, refresh }`; `bootstrap_admin() -> Tokens` (sets up the first admin through `/setup` once, then signs in; joins Sekisho group `e2e`); `invite(&Tokens, email, groups) -> (Uuid, String /* password */)`; `sign_in(email, password) -> Tokens` (the code flow as `sekisho-cli` with PKCE, driving Dex's login form, capturing the redirect to `http://127.0.0.1:1/callback`); `device_sign_in(email, password) -> Tokens`; `refresh(&Tokens) -> Result<Tokens, (StatusCode, Value)>`.
  - `tests/e2e.rs`: `admin()` sends an admin session token (signed in once per run, refreshed after 50 minutes); every environment it creates has `access_groups: ["e2e"]`; `new_key` uses `POST /api/v1/me/keys`.

- [ ] **Step 1: Write the failing tests** (`tests/people.rs`, `#[ignore]`):

```rust
#[tokio::test] #[ignore] async fn the_first_admin_is_set_up_once() { /* /setup then 404; the admin API refuses the bootstrap token */ }
#[tokio::test] #[ignore] async fn a_local_account_signs_in_and_reaches_the_gateway() {
    // invite → set password → code flow: the redirect carries iss = SEKISHO_PUBLIC_URL;
    // POST /env/<env>/openai/v1/chat/completions with the access token → 200;
    // the mock got only the provider key: no "eyJ", no refresh token, in any header
}
#[tokio::test] #[ignore] async fn the_device_flow_signs_in() {}
#[tokio::test] #[ignore] async fn a_session_without_access_is_refused_with_no_access() {}
#[tokio::test] #[ignore] async fn logging_out_cuts_the_running_stream_under_2s() {
    // 15-chunk stream with a session token; after 3 chunks POST /oauth/revoke;
    // no chunk > 2 s later, no [DONE]; next request → 401 session_ended
}
#[tokio::test] #[ignore] async fn a_session_is_charged_to_its_person() { /* person budget spent == 4500 micro-USD */ }
#[tokio::test] #[ignore] async fn a_key_turns_invalid_when_its_owner_leaves_the_group() { /* 403 invalid; back in the group → 200 */ }
#[tokio::test] #[ignore] async fn offboarding_cuts_streams_revokes_keys_and_hands_over() {
    // a session stream and a key stream; offboard → both end < 2 s; the key → 403 revoked;
    // the environment's owner is the new owner; refresh → invalid_grant; sign-in → access_denied
}
#[tokio::test] #[ignore] async fn a_reset_password_ends_sessions_and_the_old_password_fails() {}
#[tokio::test] #[ignore] async fn refresh_rechecks_dex() { /* refresh works; after the local account is deleted → invalid_grant */ }
#[tokio::test] #[ignore] async fn connectors_round_trip_through_dex() { /* a github connector: listed without config; Dex's login page offers it; deleted */ }
#[tokio::test] #[ignore] async fn session_hooks_add_under_5ms_median() { /* 40 requests each with a session token and to /bare/openai */ }
```

- [ ] **Step 2: Run:**

```bash
docker compose -f e2e/docker-compose.yml up -d --build --wait
```
```bash
cargo test -p sekisho-e2e -- --ignored --test-threads=1
```

Expected: FAIL on the first missing piece.
- [ ] **Step 3: Implement** the Compose changes, the helpers and the reseeding of plans 1–1c's tests.
- [ ] **Step 4: Run** both commands again — Expected: all of plans 1–1c's 27 tests and these 12 PASS, twice in a row. Then `docker compose -f e2e/docker-compose.yml down -v`.
- [ ] **Step 5: Commit** `e2e crates/sekisho-e2e README.md .claude/CLAUDE.md .claude/skills/working-with-agentgateway/SKILL.md` — `test(e2e): sign-in, sessions through the gateway and offboarding`.
