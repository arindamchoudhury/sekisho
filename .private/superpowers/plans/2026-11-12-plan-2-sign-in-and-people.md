# Plan 2: Sign-in and people — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** People sign in to Sekisho through Dex (local accounts or any
identity provider), get 1-hour session tokens that work through the gateway
like environment keys, and are governed as people: groups, admins, access to
environments, owners, keys that turn `invalid`, and offboarding in one step.

**Architecture:**
- **Sekisho is the OAuth 2.1 server; Dex is its only upstream.** A new crate,
  `sekisho-auth`, serves RFC 8414 metadata, the authorisation code flow with
  PKCE, the RFC 8628 device flow, refresh and revocation, and the setup pages.
  Every sign-in goes through Dex (`/oauth/authorize` → Dex → `/oauth/callback`).
  Sekisho manages Dex through its gRPC API: local passwords, connectors, its
  own client registration, refresh-token revocation.
- **Tokens:** Ed25519 JWTs (`sub` = user, `sid` = session) signed with keys
  sealed in PostgreSQL; opaque rotating refresh tokens stored hashed. Each
  refresh replays the user's one Dex refresh token, under a row lock, so the
  identity provider is asked again.
- **The hooks take session tokens.** `extAuthz` and the stream guard verify
  JWTs against the keys in the auth cache, which now also holds users, their
  groups, environments' access groups and recently ended sessions. `extAuthz`
  names the person in its answer, and the rate-limit service charges that
  person (and the key, for a key).
- **People in the store:** users (matched by Dex subject, or by the Dex user
  ID Sekisho gave a local account), Sekisho groups, environment owners, key
  owners and budget persons as user IDs, sessions, and short-lived OAuth
  state. Offboarding is one transaction plus a Dex call.

**Tech Stack:** as plans 1–1c (Rust 1.99.1, tokio 1.54.1, axum 0.8.9,
tonic 0.14.6, prost 0.14.4, protox 0.10.0, sqlx 0.9.0, reqwest 0.13.5,
testcontainers 0.28.0), plus `jsonwebtoken = "11.1.0"` (2026-09-16,
`default-features = false, features = ["rust_crypto"]`), `ed25519-dalek =
"2.2.0"` (the major version jsonwebtoken uses; `default-features = false,
features = ["std", "zeroize"]`), `bcrypt = "0.19.3"` (2026-07-27), and, as
direct dependencies of versions already in `Cargo.lock`, `async-trait =
"0.1.92"` and `url = "2.5.8"`. Dex `ghcr.io/dexidp/dex:v2.46.1` (commit
`75eb192`). PostgreSQL 18. agentgateway v1.7.0 (`26f5aeb`).

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`,
sections 4.1, 8 (User, Group, Role, Owner, Session), 9.1 (all of it, with
plan 2's calls of 2026-11-12), 9.2 (owners), 9.4 (routes take session
tokens), 9.5 (keys, the `invalid` state, running streams), 9.13 (the
bootstrap admin), 10, risks 2 and 7, and section 14's "Writing plan 2" list.
Plans 1 and 1c for every interface this plan extends.

**Starting point:** `main` at `2a0c8b9` (2026-11-12): `7f4b4d1` plus the
docs commit with `decisions.tsv` rows D82–D99 and the audit's `[plan2]` key.

**Out of scope (later plans):**
- the CLI: `sekisho login`, `logout`, `token`, the keyring (plan 4), and a
  `/api/v1/me` spend endpoint for `sekisho status` (plan 4);
- the web UI's OAuth client and how its pages hold a session (plan 7);
- MCP clients: `mcpAuthentication`, CIMD, dynamic registration,
  pre-registered coding-tool clients, token exchange (plan 5);
- owners of catalog entries and their hand-over at offboarding (plan 3,
  which extends this plan's offboarding);
- audit events for sign-ins and admin changes (plan 6);
- Dex in production: its MFA settings, mutual TLS to its gRPC port, HTTPS
  to Dex, several Dex replicas (plan 8);
- SCIM and email (release 2); self-service password change (later).

## Global Constraints

- Everything in plans 1, 1b and 1c still applies:
  - agentgateway unmodified at v1.7.0, every rendered config validated
    against the vendored schema;
  - hooks fail closed;
  - PostgreSQL the only stateful dependency (Dex keeps its own database on
    the same server);
  - money in integer micro-USD;
  - one provider per API format per environment;
  - **a Sekisho token never reaches a provider**, now including session
    JWTs and refresh tokens.
- **Dex:** `ghcr.io/dexidp/dex:v2.46.1`, run with
  `DEX_API_CONNECTORS_CRUD=true`. `sessions_enabled` and
  `api_sessions_identities_crud` stay off. Its gRPC port is plaintext on the
  private network and never published. Sekisho reaches Dex's HTTP over the
  private network by plain HTTP, like the gateway agent (TLS waits for plan
  8). Sekisho's client at Dex is `sekisho`, registered by Sekisho at
  start-up through gRPC; Dex sign-ins ask for scopes `openid email profile
  groups offline_access federated:id`.
- **Fail closed:** a token Sekisho can't verify, an ended session, a
  disabled or unknown user, a key whose owner lost access: refused. Dex
  unreachable: sign-in and refresh answer 503 and change nothing; never
  succeed unchecked. A database lookup happens only after a token's
  signature checks out.
- **Secrets:**
  - never stored: passwords (only bcrypt hashes, cost 12, and only in Dex);
  - stored as SHA-256 (`keys::hash_secret`, compared with
    `keys::verify_secret`): refresh tokens, authorisation codes, device
    codes, setup tokens, Dex `state` values;
  - sealed with the `SecretBox`: signing keys' seeds, Dex refresh tokens,
    Dex PKCE verifiers, Sekisho's Dex client secret;
  - never logged: any of the above, access tokens, passwords, setup URLs.
    Logs name users by ID.
- **Values (design 9.1 and 9.5; our calls):**

  | What | Value |
  |---|---|
  | Access token lifetime | 1 h (`ACCESS_TOKEN_LIFETIME`) |
  | Access token | EdDSA JWT, header `kid`; claims `iss` (= `SEKISHO_PUBLIC_URL`), `sub` (user ID), `aud` `sekisho`, `sid` (session ID), `client_id`, `iat`, `exp`; no leeway |
  | Refresh token | 32 random bytes, base64url; rotates on every use |
  | Session idle limit | 30 days without a refresh (`SESSION_IDLE`) |
  | Reuse grace | 10 s (`REUSE_GRACE`): a rotated token presented within it is refused; later, it ends the session |
  | Authorisation code | 60 s, single use, PKCE `S256` only |
  | Pending sign-in (Sekisho ↔ Dex) | 10 min |
  | Device code | 10 min, polling interval 5 s; `slow_down` adds 5 s |
  | User code | 8 letters from `BCDFGHJKLMNPQRSTVWXZ`, shown `XXXX-XXXX`; input case- and dash-insensitive |
  | Setup link | single use, 7 days; a new one replaces the user's earlier ones |
  | Password | 15 characters to 72 bytes (D121, decided 2026-11-14: the plan said 12); refused unless zxcvbn gives it its top score (more than 10^10 guesses) with the account's email and name and `sekisho` as context (D122) |
  | Signing keys | rotate every 30 days (`KEY_ROTATION`); a new key is published 60 s before it signs (`KEY_LEAD`); a retired key stays published 65 min (`KEY_TAIL`) |
  | Ended sessions in the auth cache | ended within the last 65 min |
  | IdP check | each owner of an active environment key, once a day (`IDP_CHECK_EVERY`), claimed so one replica does it |
  | Dex calls | 10 s timeout (`DEX_TIMEOUT`), on a task the client can't cancel |

- **Names:** group names and connector IDs follow environment-name rules
  (`[a-z0-9-]`, 1–63, no leading or trailing hyphen); connector ID `local` is
  Dex's and reserved. Connector types allowed: `github`, `gitlab`, `google`,
  `microsoft`, `ldap`, `oidc` (no `saml`: D123, decided 2026-11-14 in Task 10). The CLI's client ID is `sekisho-cli`;
  its redirect URIs are `http://127.0.0.1:<port>/<path>` or
  `http://[::1]:<port>/<path>`, nothing else (no `localhost`, no userinfo, no
  fragment).
- **RFC 9207:** every authorisation response redirected to a client, success
  or error, carries `iss`; the metadata says
  `authorization_response_iss_parameter_supported: true`.
- **Lock order:** a session row before the user's Dex token row, everywhere,
  so a refresh and an offboarding can't deadlock.
- **HTML pages** (setup, device): server-rendered, every value escaped, no
  scripts, with `Content-Security-Policy: default-src 'none'; style-src
  'unsafe-inline'; frame-ancestors 'none'`, `Referrer-Policy: no-referrer`
  (setup URLs carry tokens) and `Cache-Control: no-store`.
- **Dependencies:** new versions at least 14 days old, indirect ones in
  `Cargo.lock` too. Any task that changes `Cargo.lock` runs
  `bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
  before its commit and applies the pins it prints. jsonwebtoken's
  `rust_crypto` pulls `rsa` 0.9 (RUSTSEC-2023-0071, a timing leak when
  *signing or decrypting* with RSA); Sekisho only verifies Dex's RSA
  signatures, so it doesn't apply.
- **Hygiene:** LF line endings. Never `git add` anything under `.private/`,
  `.superpowers/` or `CLAUDE.local.md`; check
  `git status --short --ignored` before committing. Commit only the paths
  each task lists.
- **Git:** work and commit directly on `main`, each commit after the user's
  yes; never push.
- **Bookkeeping after every task:**
  - tick its steps here;
  - append to `.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md`;
  - keep the plans index row current;
  - add the commit to `CLAUDE.local.md`;
  - add an *As built* note wherever the code differs from this plan.

  When the plan is done, an independent reviewer (fresh context, the most
  capable model) reviews its whole range (the user's standing request).
- **Building the e2e image** behind Norton's TLS scanning: vendor on the host
  and build from a scratch Dockerfile, as `CLAUDE.local.md` describes.

## Review Focus

1. **Racing refreshes** (two tools refresh at once; a client hangs up while
   Dex answers): Dex's token is never presented twice, a benign race ends no
   session, and a rotated Dex token is never lost. Tests:
   `concurrent_refreshes_share_one_dex_token` and
   `a_client_hanging_up_mid_refresh_keeps_the_rotated_dex_token` (Task 6),
   `a_reused_refresh_token_within_the_grace_keeps_the_session` (Task 4).
2. **Forged or foreign tokens** (`alg: none`, HS256 keyed with the public
   key, another key with the same `kid`, wrong `iss` or `aud`, unknown or
   missing `kid`, expired, a retired key past its tail): 401, never 200, never
   a database read. Tests: `forged_and_foreign_tokens_are_refused` (Task 1,
   and through the hook in Task 5).
3. **A session ending under a running stream** (logout, disabling,
   offboarding, a Dex refusal): the stream ends within 2 s; a token that
   merely expires mid-stream does not end it. Tests:
   `ending_a_session_cuts_its_stream`, `an_expiring_token_keeps_its_stream`
   (Task 5), e2e `logging_out_cuts_the_running_stream_under_2s` (Task 10).
4. **Offboarding half done:** the new owner is the person, disabled or
   unknown; Dex is down. Sekisho's part is all or nothing, and the answer says
   whether Dex's part happened. Tests: `offboarding_refuses_a_bad_new_owner`
   (Task 3), `offboarding_completes_when_dex_is_down` (Task 9).
5. **Redirect abuse at `/oauth/authorize`** (an unregistered client, a
   redirect to `localhost`, `127.0.0.1.evil.com`, userinfo, a fragment, a
   non-loopback host): an error page, never a redirect. Tests:
   `authorize_never_redirects_to_an_unregistered_uri`, `a_code_works_once`
   (Task 6).

---

## File structure

```
crates/
  sekisho-core/src/        session_token.rs access.rs (new); names.rs keys.rs lib.rs
  sekisho-proto/           proto/dex/api.proto (Dex v2.46.1) build.rs src/lib.rs
  sekisho-store/
    migrations/0005_people.sql 0006_sign_in_state.sql
    src/users.rs groups.rs sessions.rs offboarding.rs oauth_state.rs
        signing_keys.rs setup_links.rs install.rs dex_tokens.rs (new);
        environments.rs keys.rs budgets.rs notify.rs lib.rs
    tests/people.rs sign_in_state.rs (new); existing tests' fixtures
  sekisho-auth/            (new crate)
    src/lib.rs dex.rs clients.rs oauth.rs device.rs local.rs pages.rs
        tokens.rs revalidate.rs sweep.rs
    tests/common/mod.rs dex.yaml dex.rs oauth.rs device.rs local.rs
  sekisho-hooks/src/       cache.rs credential.rs authz.rs extproc.rs ratelimit.rs tally.rs
  sekisho-gateway/         src/render.rs tests/golden/basic.yaml tests/render.rs
  sekisho-server/src/      config.rs app.rs auth.rs (replaces admin_auth.rs) main.rs
                           api/{mod,me,users,groups,local_accounts,connectors,signing_keys,
                                environments,keys,budgets}.rs
                           tests/api.rs people.rs
  sekisho-testkit/src/     lib.rs people.rs fake_dex.rs
  sekisho-e2e/             src/lib.rs (sign-in helpers) tests/e2e.rs tests/people.rs
e2e/docker-compose.yml  e2e/dex.yaml
```

---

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

- [x] **Step 1: Write the failing tests** (unit tests in each module):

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

- [x] **Step 2: Run** `cargo test -p sekisho-core` — Expected: FAIL (not defined).
- [x] **Step 3: Implement** with jsonwebtoken (`EncodingKey::from_ed_der` over the PKCS#8 v1 DER of the seed, prefix `302e020100300506032b657004220420`; `DecodingKey::from_ed_der(x)`; `Validation` with `algorithms = [EdDSA]`, `leeway = 0`, `iss` and `aud` set) and ed25519-dalek (`SigningKey::from_bytes(seed).verifying_key()` for `x`). Add the dependencies to `[workspace.dependencies]`; run `pin-versions.sh --lock --since HEAD` and apply its pins.
- [x] **Step 4: Run** `cargo test --workspace` (the server's key states now include `invalid`), `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` — Expected: PASS.
- [x] **Step 5: Commit** `Cargo.toml Cargo.lock crates/sekisho-core crates/sekisho-server/src/api/keys.rs` — `feat(core): session tokens, access rules and the invalid key state`.

*As built (2026-11-12):*
- The hooks' `credential.rs` matches `KeyState` exhaustively, so it gains
  `KeyState::Invalid => Some("invalid")` (unreachable until Task 5 combines
  access) and the commit also takes `crates/sekisho-hooks/src/credential.rs`.
- jsonwebtoken checks `exp` against the system clock, so `verify` turns that
  off and compares `exp > now` itself, after the signature;
  `required_spec_claims` is `exp`, `iss`, `aud`, `sub`. A token signed by
  another key is `Invalid` even when it has also expired.
- Error variants: anything unparseable (not JWT-shaped, a header that isn't
  JSON, `alg: none`, which jsonwebtoken can't parse) is `Malformed`; any
  other failed check (algorithm, missing `kid`, signature, `iss`, `aud`,
  claim shape) is `Invalid`.
- `ACCESS_TOKEN_LIFETIME` is a `time::Duration`. A generated `kid` is 8 OS
  random bytes in hex. `ed25519-dalek` stays at 2.2.0 although 3.0.0 is old
  enough: jsonwebtoken 11.1.0 depends on 2.x, so the tree has one copy.
- Extra tests: `a_token_works_until_the_second_it_expires`,
  `a_key_rebuilt_from_its_seed_verifies_its_tokens`,
  `signing_keys_have_hex_kids_and_hide_their_seed`, `jwt_shape`,
  `random_secrets_are_32_url_safe_bytes`, and the server's
  `every_key_state_has_its_api_name`; `jwk_matches_rfc_8037` also decodes a
  token with jsonwebtoken's own JWK reader.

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

- [x] **Step 1: Write the failing tests:**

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

- [x] **Step 2: Run** `cargo test -p sekisho-auth` — Expected: FAIL.
- [x] **Step 3: Implement.** Token calls are form posts with HTTP Basic client authentication; Sekisho sends PKCE `S256` to Dex too. Groups come from Dex's `groups` claim (each connector's `claimMapping` sets the upstream claim). `Refused` vs `Unavailable` is the line the refresh and the sweep depend on: test both.
- [x] **Step 4: Run** the same command — Expected: PASS. Note in the ledger what the run proved for risk 7 (flags, one refresh token per user and client, `RevokeRefresh` without a flag).
- [x] **Step 5: Commit** `Cargo.toml Cargo.lock crates/sekisho-proto crates/sekisho-auth` — `feat(auth): Dex client, proved against Dex v2.46.1`.

*As built (2026-11-12):*
- **Dex v2.46.1 can't say that a connector refused a refresh.** A deleted
  local password (and, by the same code path, an upstream provider's
  refusal) makes Dex's token endpoint answer HTTP 500 `invalid_request` with
  no description, as for its own failures; only a revoked, replaced, expired
  or unknown Dex token is a 400 `invalid_grant`. Dex's `master` has the fix
  (dexidp/dex#5132 returns `invalid_grant` "The upstream identity provider
  rejected the refresh token."; #5142 and #5144 make the connectors keep the
  upstream error), but no release has it (v2.46.1 is still the newest tag).
  So `refresh_is_refused_once_the_password_is_deleted` became
  `a_deleted_password_fails_refresh_as_dex_s_own_error` (asserts
  `Unavailable`, HTTP 500). The user decided (D104, 2026-11-12) that a Dex
  500 stays `Unavailable`, as in ACH: with v2.46.1 the daily IdP check
  catches only dead Dex tokens, and leavers are offboarded in Sekisho
  (Task 9), until a Dex release has #5132. For Task 6: a person their
  identity provider dropped gets a 500 at every check, so `Unavailable`
  giving the claim back would retry them every 10 minutes; Task 6 should
  keep the claim for a 500 and give it back only when Dex can't be reached.
- **The test Dex runs on PostgreSQL 18**, not `storage: memory`: v2.46.1's
  memory storage deadlocks when a local account's refresh token rotates
  (`UpdateRefreshToken` holds the storage lock while the password connector
  reads the password through the same lock), so the refresh never answers.
  `common::dex()` starts `postgres:18` and Dex on a Docker network of their
  own; `dex.yaml` names the database host `DEX_DB_HOST`, which the test
  replaces. Production uses PostgreSQL too.
- `Refused` is HTTP 400 only. 401 (a wrong client secret), 403, 404 and 429
  are `Unavailable`, as in ACH: a problem with Sekisho's client must never end
  people's sessions. Proved: the old secret after a rotation gets 401.
- `connectors()` lists only IDs `ConnectorId` accepts, so Dex's `local` (which
  Dex lists) and connectors from Dex's own config file are left out.
- gRPC: Dex answers its own refusals (a missing field, the connectors flag
  off) as `Unknown`, which is `Invalid`; `Unavailable`, `DeadlineExceeded`,
  `Cancelled`, `ResourceExhausted`, `Aborted` and `Internal` are
  `Unavailable`. Each call also has a 10 s `tokio` timeout.
- `IdTokenCheck { issuer, client_id, nonce: Option<String> }`; a refresh's ID
  token isn't checked for a nonce (Dex repeats the sign-in's).
  `IdTokenClaims` has `sub`, `exp`, `nonce`, `email`, `email_verified`,
  `name`, `groups`, `federated_claims`. The issuer is compared without a
  trailing slash.
- `DexClient::new` stays infallible: an unparseable gRPC address makes each
  gRPC call `Invalid`.
- `common::browse_sign_in` takes the `TestDex` first (it needs the mapped
  port).
- Extra tests: `sign_in_checks_the_verifier_and_the_nonce`,
  `refresh_rotates_the_token_and_keeps_the_identity`,
  `connectors_need_dex_s_flag`, `a_silent_dex_times_out_as_unavailable`, and
  unit tests for the 400 rule, the authorize URL, the endpoints and `Debug`.

### Task 3: People in the store

**Files:**
- Create: `crates/sekisho-store/migrations/0005_people.sql`, `crates/sekisho-store/src/{users,groups,sessions,offboarding}.rs`, `crates/sekisho-store/tests/people.rs`
- Modify: `crates/sekisho-store/src/{environments,keys,budgets,notify,error,lib}.rs`, the existing store tests' fixtures, `crates/sekisho-hooks` and `crates/sekisho-server` call sites (owners and persons become user IDs; behaviour unchanged until Task 5 and Task 9)

**Interfaces:**
- Consumes: Task 1's `Access`, `can_use`, `GroupName`, `with_access`.
- Produces:
  - Migration `0005_people.sql`:
    - `users (id uuid pk, email text, name text default '', dex_subject text unique, dex_connector text, local boolean default false, local_dex_user_id text unique, admin boolean default false, idp_groups text[] default '{}', disabled_at, idp_refused_at, idp_checked_at, last_sign_in_at, created_at)`, with `CHECK (local = (local_dex_user_id IS NOT NULL))` and a unique index on `lower(email)` where `local`;
    - `groups (id uuid pk, name text unique, created_at)` with the name rule; `group_members (group_id → groups on delete cascade, user_id → users, pk both)`;
    - `sessions (id uuid pk, user_id → users, client_id text, refresh_sha256 bytea unique, previous_refresh_sha256 bytea, rotated_at, idle_expires_at, created_at, last_refreshed_at, ended_at, end_reason text)`, indexed on `user_id` and `previous_refresh_sha256`;
    - existing owners and persons become users: one `users` row (`email` = the text, no subject) per distinct `env_keys.owner` and `budgets.person`; then `env_keys.owner_id` and `budgets.person_id` reference them and the text columns go. `budgets`' scope `CHECK` (PostgreSQL named it `budgets_check`) is recreated over `person_id`;
    - `environments.owner_id uuid → users`, NULL only for environments saved before this plan.
  - `ChangeKind::{Users, Sessions}` (in `ALL`).
  - `User { id: Uuid, email, name, local, admin, idp_groups: Vec<String>, groups: Vec<GroupName>, dex_subject: Option<String>, dex_connector: Option<String>, disabled_at, idp_refused_at, last_sign_in_at, created_at }`, `User::access(&self) -> Access`.
  - `SignIn { subject, email, name, groups: Vec<String>, connector_id, connector_user_id: String }`; `SignInOutcome { User(User), Disabled, UnknownLocalAccount }`.
  - `Store::sign_in(&self, &SignIn, now) -> Result<SignInOutcome>`:
    - connector `local`: the user whose `local_dex_user_id` equals `connector_user_id`, else `UnknownLocalAccount`;
    - otherwise the user with that `dex_subject`, else a new user;
    - **never by email**;
    - updates email (not for local accounts), name, `idp_groups`, `dex_subject`, `dex_connector`, `last_sign_in_at`, clears `idp_refused_at`; notifies `Users` when the user is new or their groups changed.
  - `Store::{user(&Uuid), list_users(), set_admin(&Uuid, bool), set_disabled(&Uuid, bool, now)}`; disabling ends the user's sessions (`disabled`) and notifies `Users` and `Sessions`.
  - `Store::create_local_user(email, name) -> Result<User>` (email lowercased and trimmed; `local_dex_user_id` a new UUID string; a second local account with the email is `Conflict`); `Store::local_user_by_email(&str) -> Result<Option<User>>`.
  - Groups: `create_group(&GroupName)`, `delete_group(&GroupName)`, `list_groups() -> Vec<(GroupName, Vec<Uuid>)>`, `add_member(&GroupName, &Uuid)`, `remove_member(&GroupName, &Uuid)`; all notify `Users`.
  - Sessions (this task: only what ending needs): `end_user_sessions(&mut PgConnection, &Uuid, reason: &str, now) -> Result<u64>`, `end_session(&Uuid, reason, now)`, `end_connector_sessions(connector_id: &str, reason, now) -> Result<u64>` (every session of users whose latest sign-in came through that connector). Each notifies `Sessions`.
  - `EnvironmentSpec.owner: Option<Uuid>`; `upsert_environment(spec, actor: Uuid)`: a new environment's owner defaults to `actor`; an update without an owner keeps the stored one, or takes `actor` when there is none; the owner must be an enabled user (`Validation` on `owner`). `Environment` gains `owner: Option<Uuid>`.
  - Keys: `EnvKey.owner: Uuid`; `create_key(&EnvName, owner: Uuid, name, expires_at)` refuses an owner who can't use the environment (`Validation` on `environment`); `list_keys` and `list_user_keys(&Uuid)` answer each key's `state(now)` already combined `with_access`.
  - Budgets: `BudgetScope::Person { person: Uuid, environment: Option<EnvName> }` (an unknown user is `Validation` on `person`); `applicable_budgets(env: &EnvName, key: Option<&EnvKeyId>, person: Uuid)`.
  - `AuthSnapshot { keys, environments: Vec<EnvAccess>, users: Vec<UserAccess>, ended_sessions: Vec<Uuid>, public_keys }` with `EnvAccess { name, access_groups, owner }` and `UserAccess { id, access: Access, admin_mark: bool }` (`admin_mark` is the admin's mark only; admin groups are applied by the server); `auth_snapshot(now)` lists sessions ended within the last 65 min. (`public_keys` arrives in Task 4; empty here.)
  - `Store::offboard(&self, user: &Uuid, new_owner: Option<Uuid>, now) -> Result<Offboarded>`, one transaction: refuse (`Validation` on `new_owner`) when the person owns environments and no new owner is named (the message lists them), or the new owner is the person, unknown or disabled; disable the person; end their sessions (`offboarded`); revoke their active keys; hand their environments to the new owner. Notifies `Users`, `Sessions`, `Keys`, `Environments`. `Offboarded { dex_subject: Option<String>, ended_sessions: u64, revoked_keys: Vec<EnvKeyId>, handed_over: Vec<EnvName> }`. (Task 4 adds deleting the person's Dex token row to the same transaction.)

- [x] **Step 1: Write the failing tests** (`tests/people.rs`):

```rust
#[tokio::test] async fn sign_in_creates_then_finds_by_subject() {}
#[tokio::test] async fn sign_in_never_links_by_email() {
    // a local admin ada@example.com; a GitHub sign-in with the same verified email → a new, non-admin user
}
#[tokio::test] async fn local_accounts_sign_in_by_their_dex_user_id() { /* unknown local id → UnknownLocalAccount */ }
#[tokio::test] async fn a_disabled_user_cannot_sign_in() {}
#[tokio::test] async fn sign_in_replaces_idp_groups_and_keeps_sekisho_groups() {}
#[tokio::test] async fn migrated_owners_become_users() {
    // run migrations 1–4 with a filtered sqlx::migrate::Migrator, insert plan-1 rows
    // (a key owned by "ci@example.com", a person budget), run all → owner_id and person_id set
}
#[tokio::test] async fn keys_need_an_owner_who_can_use_the_environment() {}
#[tokio::test] async fn a_key_is_invalid_while_its_owner_lacks_access() {
    // owner leaves the group → list_keys state Invalid; joins again → Active; disabled → Invalid
}
#[tokio::test] async fn environment_owner_defaults_to_the_creator() { /* and must be enabled */ }
#[tokio::test] async fn offboarding_hands_over_revokes_and_ends() {}
#[tokio::test] async fn offboarding_refuses_a_bad_new_owner() {
    // owns environments + no new owner; new owner = self; unknown; disabled → Validation on new_owner, nothing changed
}
#[tokio::test] async fn disabling_ends_sessions() {}
#[tokio::test] async fn groups_and_members() { /* duplicate → Conflict; deleting a group drops memberships; notifies Users */ }
#[tokio::test] async fn auth_snapshot_lists_people() { /* effective groups; env access groups; only recently ended sessions */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-store --test people` — Expected: FAIL.
- [x] **Step 3: Implement.** Effective groups are computed in Rust from `idp_groups` and memberships, so `access::can_use` is the only access rule. Update the existing store, hooks and server tests' fixtures (a person in a group, environments with that access group).
- [x] **Step 4: Run** `cargo test --workspace` — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-store crates/sekisho-hooks crates/sekisho-server` — `feat(store): users, groups, owners and offboarding`.

*As built (2026-11-12, resumed 2026-11-13):*
- `User` also has `local_dex_user_id: Option<String>`: Task 8 sets a local
  account's Dex password with it.
- `SignInOutcome::User(Box<User>)`: clippy's `large_enum_variant` (the user
  is over 256 bytes, the other outcomes carry nothing); the repo has no
  lint exceptions to follow instead.
- `EnvKey` has `owner_can_use: bool`, filled from the owner's access when
  read, so `EnvKey::state(now)` already combines `with_access`; `find_key`
  and `auth_snapshot` fill it too.
- `sign_in` also announces `Users` when it clears a refusal at the identity
  provider (access changes, so keys work again).
- Offboarding revokes every key of the person not yet revoked, suspended
  and expired ones too.
- Locks take users before environments and keys everywhere
  (`upsert_environment`, `create_key`, `offboard`), so a save and an
  offboarding can't deadlock: offboarding waits for the save, then hands the
  environment over or revokes the key.
- `sekisho_testkit::people::person` is brought forward from Task 5: every
  fixture needs a person. The store tests' `common::admin` signs in
  `admin@example.com` in group `eng`, the access group fixtures'
  environments have. A person signing in for the first time announces
  `Users`, so notification tests sign people in before listening.
- `ChangeKind::Users` and `Sessions` are only announced for now; the hooks'
  cache still reloads on `Keys` and `Environments` (Task 5 adds them).
- The server's admin API (bootstrap token until Task 9) has no signed-in
  user: environments carry `owner` (a user ID) in and out, and an
  environment with no owner yet must name one (422 on `owner`); keys take
  `owner` and person budgets `person` as user IDs. New test:
  `owners_and_persons_are_user_ids`.
- `sekisho-hooks` takes `uuid` as a dependency; `x-sekisho-person` is the
  owner's user ID.
- The store tests' budget validation now expects `[name, limit]`: an
  unknown person is checked inside the transaction (`people.rs` covers it).
- The commit also takes `crates/sekisho-gateway/tests/snapshot.rs`,
  `crates/sekisho-testkit` and `Cargo.lock` (two new dependency edges, no
  new package).
- The e2e suite (`#[ignore]`) can't pass between this task and Task 10: it
  creates keys through the API with an email as owner, and the API can't
  make people until Task 9.

### Task 4: Sign-in state in the store

**Files:**
- Create: `crates/sekisho-store/migrations/0006_sign_in_state.sql`, `crates/sekisho-store/src/{oauth_state,signing_keys,setup_links,install,dex_tokens}.rs`, `crates/sekisho-store/tests/sign_in_state.rs`
- Modify: `crates/sekisho-store/src/{sessions,offboarding,keys,notify,lib}.rs`

**Interfaces:**
- Consumes: Task 1's `SigningKey`, `PublicKey`, `random_secret`; Task 3's users and sessions.
- Produces:
  - Migration `0006_sign_in_state.sql`: `install_settings (name pk, value bytea, updated_at)`; `signing_keys (kid pk, seed_ciphertext, public_x bytea (32 bytes), not_before, retired_at, created_at)`; `dex_tokens (user_id pk → users on delete cascade, refresh_ciphertext, updated_at)`; `auth_requests (state_sha256 pk, kind code|device, client_id, redirect_uri, client_state, code_challenge, device_sha256, verifier_ciphertext, nonce, expires_at)`; `auth_codes (code_sha256 pk, client_id, redirect_uri, code_challenge, user_id, expires_at, used_at)`; `device_codes (device_sha256 pk, user_code unique, client_id, status pending|approved|denied|issued, user_id, interval_s, last_polled_at, expires_at)`; `setup_links (token_sha256 pk, user_id, make_admin boolean, expires_at, used_at, created_at)`.
  - `ChangeKind::SigningKeys`.
  - Sessions:
    - `create_session(user, client_id, now) -> Result<(Session, String /* refresh token */)>`;
    - `begin_refresh(presented: &str, client_id: &str, now) -> Result<RefreshCheck>`, where `RefreshCheck { Live(RefreshLock), Unknown, OtherClient, Ended, Idle, ReusedInGrace, Reused }`. `Reused` has already ended the session (`reused`); `Idle` ends it (`idle`). `RefreshLock` holds the transaction and the session row (`FOR UPDATE`): `session()`, `rotate(now) -> Result<String>` (new token; old hash kept as previous with `rotated_at`; `idle_expires_at = now + 30 d`), `end(reason)`, `commit()`;
    - `end_session_by_refresh(presented, client_id, now) -> Result<bool>` (RFC 7009).
  - Dex tokens: `save_dex_token(&SecretBox, user, token)` (replaces); `delete_dex_token(&Uuid)`; `lock_dex_token(&SecretBox, user) -> Result<DexTokenLock>` (`FOR UPDATE`, a transaction of its own): `token() -> Option<String>`, `replace(&str)`, `delete()`, `commit()`. `offboard` now deletes the row in its transaction.
  - OAuth state: `save_auth_request(&SecretBox, NewAuthRequest, now) -> Result<String /* state for Dex */>`; `take_auth_request(&SecretBox, state, now) -> Result<Option<AuthRequest>>` (single use, 10 min); `save_code(NewCode, now) -> Result<String>`; `take_code(code, now) -> Result<Option<CodeGrant>>` (single use, 60 s).
  - Devices: `create_device(client_id, now) -> Result<DeviceStart { device_code, user_code, expires_in, interval }>`; `device_by_user_code(input, now) -> Result<Option<Device>>` (normalises case and dashes); `approve_device(&Device, user)`; `deny_device(&Device)`; `poll_device(device_code, client_id, now) -> Result<DevicePoll>` with `DevicePoll { Pending, SlowDown, Approved(Uuid), Denied, Expired, Unknown }` (`Approved` once, then `Unknown`; polling sooner than the interval is `SlowDown` and adds 5 s).
  - Setup links: `create_setup_link(user, make_admin: bool, now) -> Result<(String, OffsetDateTime)>` (replaces the user's unused links); `setup_link(token, now) -> Result<Option<(User, bool)>>`; `use_setup_link(token, now) -> Result<bool>` (once).
  - Install: `setup_completed() -> Result<bool>`, `complete_setup(now)` (refused when already done); `dex_client_secret(&SecretBox) -> Result<String>` (created once, sealed).
  - Signing keys: `rotate_signing_key(&SecretBox, now, force: bool) -> Result<bool>` under `pg_advisory_xact_lock`: with no key, a key that signs at once; otherwise, when forced or the newest is 30 days old, a key with `not_before = now + 60 s`, older keys retired at that instant; keys retired 65 min ago are deleted; notifies `SigningKeys`. `active_signing_key(&SecretBox, now) -> Result<Option<SigningKey>>` (newest with `not_before <= now`); `published_keys(now) -> Result<Vec<PublicKey>>`. `auth_snapshot` fills `public_keys`.
  - IdP checks: `claim_idp_checks(now, limit) -> Result<Vec<Uuid>>`: enabled users with an active, unexpired key, a Dex token, and `idp_checked_at` older than 24 h or unset, claimed with `FOR UPDATE SKIP LOCKED` by setting `idp_checked_at = now`; `release_idp_check(&Uuid)` (back to unset, so the next sweep tries again); `mark_idp_refused(user, now)` (ends sessions `idp_refused`, deletes the Dex token, notifies `Users`).

- [x] **Step 1: Write the failing tests** (`tests/sign_in_state.rs`):

```rust
#[tokio::test] async fn refresh_tokens_rotate_and_are_stored_hashed() {}
#[tokio::test] async fn a_reused_refresh_token_within_the_grace_keeps_the_session() { /* ReusedInGrace; the new token still works */ }
#[tokio::test] async fn a_reused_refresh_token_after_the_grace_ends_the_session() { /* Reused; the new token → Ended */ }
#[tokio::test] async fn sessions_end_after_30_idle_days() {}
#[tokio::test] async fn requests_and_codes_work_once_and_expire() {}
#[tokio::test] async fn device_codes_poll_slow_down_and_issue_once() {}
#[tokio::test] async fn user_codes_use_twenty_consonants() { /* 1000 codes: ^[BCDFGHJKLMNPQRSTVWXZ]{4}-[...]{4}$; "abcd efgh" input normalised */ }
#[tokio::test] async fn setup_links_work_once_expire_and_replace_older_ones() {}
#[tokio::test] async fn signing_keys_rotate_and_publish_ahead() {
    // first key signs at once; a forced rotation is published but not active for 60 s;
    // the retired key is published for 65 min, then gone; two concurrent rotations make one key
}
#[tokio::test] async fn dex_tokens_are_sealed_and_locked() {
    // ciphertext ≠ token; a second lock waits for the first and sees its replacement
}
#[tokio::test] async fn idp_checks_are_claimed_once_a_day() { /* two concurrent claims share no user */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-store --test sign_in_state` — Expected: FAIL.
- [x] **Step 3: Implement.** Keep the lock order: a session row before a Dex token row.
- [x] **Step 4: Run** `cargo test -p sekisho-store` — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-store` — `feat(store): sessions, OAuth state, signing keys and Dex tokens`.

*As built (2026-11-13):*
- Shapes the brief left open: `Session { id, user_id, client_id,
  created_at, idle_expires_at, last_refreshed_at }`; `AuthRequest
  { client_id, flow, dex_verifier, nonce }` with `AuthFlow::Code
  { redirect_uri, client_state: Option, code_challenge }` or
  `AuthFlow::Device(Device)`, and `NewAuthRequest` an alias of it (Task 6
  makes the Dex nonce and PKCE verifier; the store seals the verifier);
  `CodeGrant { client_id, redirect_uri, code_challenge, user }`, `NewCode` an
  alias; `Device { client_id, user_code (shown XXXX-XXXX), expires_at }` plus
  a private key; `DeviceStart { device_code, user_code, expires_in: u64,
  interval: u64 }`. `Debug` hides the verifier and the device code.
- `RefreshLock::end(reason, now)`: every store write takes its time.
- `approve_device` and `deny_device` answer `bool` (`false` if not pending);
  `device_by_user_code` finds only pending, unexpired devices. A poll is
  `Unknown` for another client or once issued, then `Expired`, then
  `SlowDown` when sooner than the interval (each poll records its time),
  then the status.
- `end_session_by_refresh` ends a session only for the client it was issued
  to, by its current token, as `revoked`.
- Saving a request or a code deletes expired ones; making a device code
  deletes devices expired over an hour ago, so a late poll still gets
  `Expired`.
- `claim_idp_checks(now, limit: i64)` answers IDs sorted; the IdP checks live
  in `dex_tokens.rs` with `IDP_CHECK_EVERY`.
- `complete_setup` refuses with `Conflict`; `create_setup_link` for an
  unknown user is `NotFound`.
- `sekisho_core::keys::random_bytes` is public now (user codes need OS-random
  letters), so the commit also takes `crates/sekisho-core/src/keys.rs`.
- Extra tests: `install_settings_are_made_once`,
  `concurrent_rotations_make_one_key`, and the core's
  `random_bytes_come_from_the_os`.
- **For Task 6:** a `RefreshLock` holds its session row, and
  `mark_idp_refused` ends every session of the user in a transaction of its
  own. A refresh that learns of a refusal must end its session through the
  lock and commit (or drop) it before calling `mark_idp_refused`, or it waits
  on its own row.

### Task 5: Session tokens through the hooks, invalid keys, and the person charged

**Files:**
- Modify: `crates/sekisho-hooks/src/{cache,credential,authz,extproc,ratelimit,tally}.rs`, `crates/sekisho-hooks/tests/{cache,authz,extproc,ratelimit}.rs`, `crates/sekisho-gateway/src/render.rs`, `crates/sekisho-gateway/tests/{render.rs,golden/basic.yaml}`
- Create: `crates/sekisho-testkit/src/people.rs` (test helpers), `crates/sekisho-testkit/Cargo.toml` deps

**Interfaces:**
- Consumes: Tasks 1, 3 and 4.
- Produces:
  - `AuthCache::load(&Store, issuer: String)`; it reloads on `Keys | Environments | Users | Sessions | SigningKeys` and every 30 s.
  - `CachedKey.owner: Uuid`; `CachedUser { id: Uuid, access: Access, admin_mark: bool }`; `CachedEnvironment { name: EnvName, access_groups: Vec<String>, owner: Option<Uuid> }`.
  - `AuthCache::{user(&Uuid), environment(&EnvName), session_ended(&Uuid) -> bool, public_key(&str) -> Option<PublicKey>, issuer() -> &str}`; `AuthCache::user_or_load(&self, &Store, &Uuid) -> Result<Option<CachedUser>>`: a user missing from the cache (signed in since the last reload) is read once from the database and kept until the next reload.
  - `credential::authenticate(cache, store, authorization: Option<&str>, now) -> Authenticated`, with `Authenticated { Key { key: CachedKey, owner: CachedUser }, Session { user: CachedUser, session: Uuid }, Refused(Refusal) }`. `sek_` tokens follow plan 1's path; JWTs are verified with the cache's keys, then the session must not be ended and the user must be enabled.
  - `extAuthz` answers:

    | Status | When | Body |
    |---|---|---|
    | 200 | allowed | headers `x-sekisho-key: <id>` (`none` for a session), `x-sekisho-person: <user ID>`, `x-sekisho-env` |
    | 401 | malformed credential | `{"error":"unauthorized"}`, as plan 1 |
    | 401 | a JWT that fails verification / has expired / whose session ended or user is disabled | `{"error":"unauthorized","reason":"invalid_token" \| "token_expired" \| "session_ended"}` |
    | 403 | plan 1's key reasons, plus a key whose owner can't use the environment, or a session whose user can't | `reason` `invalid` / `no_access` |
    | 429 | a budget used up (person budgets now by user ID) | as plan 1 |

  - The stream guard authenticates on the request headers (`user_or_load` included) and then, before each answer: a key as plan 1 plus `invalid`; a session ended or a disabled user ends the stream (`ImmediateResponse` 403, `{"error":"forbidden","reason":"session_ended"}`). A JWT's expiry is not checked after the first message.
  - `ratelimit::Payer { person: Uuid, key: Option<EnvKeyId> }` (`Display`: `key <id>` or `person <id>`) replaces `CachedKey` in `Report` and `EnvKeyId` in `tally::Start`; `charge_budgets(&Payer, &EnvName, MicroUsd)` uses `applicable_budgets(env, payer.key.as_ref(), payer.person)`. A call whose `person` entry isn't a UUID charges nothing and logs a warning; `key` `none` means no key.
  - Rendering: `extAuthz`'s `protocol.http.metadata` adds `person: 'response.headers["x-sekisho-person"]'`; every spend descriptor adds the entry `{key: person, value: extauthz.person}`.
  - `sekisho_testkit::people::{person(&Store, email, groups: &[&str]) -> Uuid, admin(&Store, email) -> Uuid, session_token(&Store, &SecretBox, issuer, user) -> (String /* access */, Uuid /* session */)}`.

- [x] **Step 1: Write the failing tests:**

```rust
// tests/authz.rs
#[tokio::test] async fn a_session_token_is_allowed_and_names_its_person() { /* 200, x-sekisho-key none, x-sekisho-person = user */ }
#[tokio::test] async fn forged_and_foreign_tokens_are_refused() {
    // Task 1's set through the hook → 401 invalid_token; expired → token_expired; no database read
    // (a store whose pool is closed still answers 401)
}
#[tokio::test] async fn an_ended_session_or_disabled_user_is_401_session_ended() {}
#[tokio::test] async fn a_session_without_access_is_403_no_access() {}
#[tokio::test] async fn a_key_whose_owner_lost_access_is_403_invalid_until_access_returns() {}
#[tokio::test] async fn a_new_users_first_request_is_found() { /* user created after the cache loaded → 200 */ }
#[tokio::test] async fn person_budgets_refuse_a_session() { /* 429 budget_exhausted */ }
// tests/extproc.rs
#[tokio::test] async fn ending_a_session_cuts_its_stream() {}
#[tokio::test] async fn disabling_the_user_cuts_their_stream() {}
#[tokio::test] async fn an_expiring_token_keeps_its_stream() { /* clock moved past exp between chunks → still echoed */ }
#[tokio::test] async fn an_invalid_key_cuts_its_stream() {}
// tests/ratelimit.rs
#[tokio::test] async fn a_session_is_charged_to_its_person() {}
#[tokio::test] async fn a_key_is_charged_to_its_key_and_owner() {}
#[tokio::test] async fn a_call_without_a_person_charges_nothing() {}
// tests/cache.rs
#[tokio::test] async fn an_ended_session_reaches_other_replicas_within_one_second() {}
#[tokio::test] async fn ended_sessions_leave_the_cache_after_65_minutes() {}
// sekisho-gateway tests/render.rs
#[test] fn descriptors_name_the_person() { /* every descriptor has person = extauthz.person; validate() passes */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-hooks -p sekisho-gateway` — Expected: FAIL.
- [x] **Step 3: Implement.** Update the existing hooks tests for `person` entries and owners as user IDs; regenerate `golden/basic.yaml` and review the diff by hand (only the `person` metadata and entries change). Validate one rendered config with `bash .claude/skills/working-with-agentgateway/validate.sh`.
- [x] **Step 4: Run** `cargo test --workspace` — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-hooks crates/sekisho-gateway crates/sekisho-testkit` — `feat(hooks): session tokens, invalid keys and charges to the person`.

*As built (2026-11-13):*
- `AuthCache::load` and `StreamGuard` changed, so the commit also takes
  `crates/sekisho-server/src/main.rs`: it passes an empty issuer (no signing
  key exists until Task 9, so every session token is refused as signed by an
  unknown key) and the store to the stream guard. Task 9 passes
  `SEKISHO_PUBLIC_URL`.
- `credential` is public: `authenticate`, `Authenticated`, and `Refusal`
  with `reason()`; plan 1's `resolve` is gone. A malformed credential at the
  stream guard's headers keeps plan 1's `unknown_key`; other refusals give
  their reason. After the headers the guard checks a session for an ended
  session or a disabled user (`session_ended`), not its access: it doesn't
  know the route's environment.
- A session on an unknown route environment is 403 `wrong_environment`, as a
  key. The 401s with a reason carry a message; the 503's message is generic.
- The rate-limit service: `key` `none` is no key; a missing `key` entry or
  one that isn't a key ID charges nothing; a well-formed key the cache
  doesn't know is charged (the entry comes from extAuthz), so
  `always_ok_but_charges_only_known_keys` no longer lists one. Without an
  `env` entry the key's environment is used, as before.
- `user_or_load` keeps loaded users in a map of their own, cleared at each
  reload; the snapshot's users win.
- The testkit's `people.rs` came in Task 3; this task adds `admin`,
  `session_token` and `session_token_at` (with `now`: the authz tests' clock
  runs a day ahead).
- `person` is rendered right after `key`; the hooks tests' descriptors
  append it last, so the existing tests' entry indexes stay. The render
  tests find entries by name. Golden diff: 13 added lines, the `person`
  metadata and one entry per descriptor; `validate.sh` says VALID, and a
  copy with the entry's value broken is refused.
- A mutant that ignored a disabled user survived at first, because
  disabling also ends sessions; `disabling_the_user_cuts_their_stream` and
  `an_ended_session_or_disabled_user_is_401_session_ended` now also disable
  a user directly (sessions left open).
- Extra test: `the_cache_holds_people_environments_and_published_keys`.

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

- [x] **Step 1: Write the failing tests** (`tests/oauth.rs`, in-process router, `FakeDex`):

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

- [x] **Step 2: Run** `cargo test -p sekisho-auth --test oauth` — Expected: FAIL.
- [x] **Step 3: Implement.** Pages share one escaped layout (`pages.rs`) with the Global Constraints' headers.
- [x] **Step 4: Run** `cargo test -p sekisho-auth` — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-auth crates/sekisho-testkit` — `feat(auth): OAuth 2.1 server with Dex re-checks`.

*As built (2026-11-14):*
- **`DexError::Unreachable`** (new): no answer from Dex (a connection that
  fails, a timeout, tonic's `Unavailable`, `DeadlineExceeded` or
  `Cancelled`). `Unavailable` now means Dex answered with a failure of its
  own (5xx, 401/403/404/429). Task 2's note asked Task 6 to keep the
  sweep's claim after Dex's 500 (a dropped person gets one at every check)
  and give it back only when Dex can't be reached; that needs the two told
  apart. Task 2's `an_unreachable_dex_is_unavailable` and
  `a_silent_dex_times_out_as_unavailable` became
  `a_closed_port_is_unreachable` and `a_silent_dex_times_out_as_unreachable`.
- `Revalidation { Refused, Disabled, Unreachable, Unavailable, Internal }`.
  `Disabled` (a disabled or missing user) asks Dex nothing and marks nobody
  refused. Before the refreshed identity is stored, Dex's subject must be
  the user's; the rotated Dex token is committed first either way.
- **The refresh hands its session lock to the re-check's task**
  (`revalidate_session`): `mark_idp_refused` ends every session of the user,
  so with the session's row still held by the handler it would wait on it
  for good. On a refusal the task ends the session through the lock
  (`idp_refused`) and commits, then marks the user (since D398 it drops the
  lock, and marking the user ends them all); on success it gives the
  lock back for the rotation. A client that hangs up drops the lock with the
  task's output, so the session isn't rotated and its old refresh token
  still works.
- **A refusal is looked at twice.** A sign-in elsewhere replaces Dex's
  token while a refresh is replaying the old one, and waits on the Dex
  token's row to store the new one. On Dex's first refusal the re-check lets
  the row go, locks it again, and replays the token found there if it
  changed. Test: `a_sign_in_during_a_refresh_ends_no_session`. Left open: a
  sign-in that stores its token between a real refusal and
  `mark_idp_refused` has it deleted, and signs in again at its next refresh.
  (2027-01-01, D398: that, and a sign-in that hasn't reached the row yet, are
  fixed.)
- The refreshed identity (`store.sign_in`) is stored while the refresh holds
  its session row: a session row before the user's row. Disabling,
  offboarding and `mark_idp_refused` take the user's row first, so one of
  them racing a refresh of the same person may be aborted by PostgreSQL's
  deadlock check (the refresh answers 500 and keeps only the rotated Dex
  token; an admin's action can be retried).
- The sweep: `SweepReport { claimed, passed, refused, kept, released }`, at
  most `SWEEP_LIMIT` (100) owners a sweep. `Unavailable` and `Disabled` keep
  the claim (checked a day later); `Unreachable` gives back that claim and
  every one left in the sweep, which stops; `Internal` gives back its claim.
- `AuthState::issuer()` is `SEKISHO_PUBLIC_URL` without a trailing slash;
  the endpoints are under it.
- `clients::Client { id, name, grants }` with `allows(grant)`. A redirect
  URI must already be in the form `url` writes it (`127.1`, a default port
  or odd escapes are refused), and has no query either.
- `/oauth/authorize`: a parameter given twice, an unknown client or a
  redirect URI it may not use is an error page. A missing
  `code_challenge_method` is `invalid_request`, as is a challenge that isn't
  43 base64url characters or a client `state` over 1024 bytes. Error
  redirects also carry `error_description`.
- `/oauth/callback`: Dex's code exchange, the sign-in, the Dex token and the
  client's code all happen on a task the browser can't cancel (Dex has
  already replaced the person's token). Test:
  `a_browser_leaving_the_callback_keeps_dex_s_new_token`. Dex's `Refused` or
  `Invalid` is `access_denied`; `Unavailable`, `Unreachable` or a timeout is
  `temporarily_unavailable`; a database failure is `server_error`. A device
  request shows an error page until Task 7.
- `/oauth/token`: a missing or unknown client is 401 `invalid_client`,
  checked before the code is taken, so it doesn't use the code up; a grant
  the client may not use is `unauthorized_client`; the device grant is
  `unsupported_grant_type` until Task 7. A disabled user's code is
  `invalid_grant`. Answers also send `Pragma: no-cache`.
- `/oauth/revoke`: no `token` is 400 `invalid_request`; an unknown client or
  token is 200 and revokes nothing; an access token must verify against the
  cache's keys and name the client (an expired one ends nothing); a
  database failure is 500.
- `sekisho_testkit::FakeDex`: `add_code`, `set_identity`,
  `fail_refresh(subject, Option<DexError>)`, `delay_refresh`,
  `delay_sign_in`, `fail_sign_in`, `fail_grpc`, `withhold_refresh_tokens`,
  `revoke`, `refreshes_shown`, `live_token`, `password`, `revoked`. Like Dex
  it keeps one refresh token per person, finishes a refresh after its caller
  has gone, and checks Sekisho's PKCE verifier against the challenge in the
  authorize URL.
- Extra tests: `a_sign_in_without_a_dex_refresh_token_is_refused`,
  `a_browser_leaving_the_callback_keeps_dex_s_new_token`,
  `a_sign_in_during_a_refresh_ends_no_session`, and unit tests in
  `clients`, `pages`, `oauth` and `tokens`.
- The commit also takes `Cargo.toml` (workspace `tower` 0.5.3, already in
  `Cargo.lock`, a dev-dependency for in-process requests) and `Cargo.lock`
  (new edges only).

### Task 7: The device flow

**Files:**
- Create: `crates/sekisho-auth/src/device.rs`, `crates/sekisho-auth/tests/device.rs`
- Modify: `crates/sekisho-auth/src/{oauth,pages,lib}.rs`

**Interfaces:**
- Consumes: Task 4's device store calls, Task 6's callback and token endpoint.
- Produces:
  - `POST /oauth/device_authorization` (`client_id`; only clients with the device grant): `{device_code, user_code, verification_uri: <public>/oauth/device, verification_uri_complete: …?user_code=…, expires_in: 600, interval: 5}`.
  - `GET /oauth/device[?user_code=]`: a form for the code. `POST /oauth/device` (`user_code`): an unknown or expired code shows an error page; otherwise a confirmation page naming the client, saying "Continue only if you started this sign-in yourself", with *Continue* and *Deny* buttons. `POST /oauth/device/confirm` (`user_code`, `decision`): *Deny* marks it denied; *Continue* starts the Dex leg (a `device` request). The callback approves the device and shows "Signed in. Return to your terminal."
  - `POST /oauth/token` with `grant_type=urn:ietf:params:oauth:grant-type:device_code`: `authorization_pending`, `slow_down`, `access_denied`, `expired_token`, or a new session once.

- [x] **Step 1: Write the failing tests:**

```rust
#[tokio::test] async fn the_device_flow_issues_a_session() {}
#[tokio::test] async fn polling_too_fast_is_slow_down() {}
#[tokio::test] async fn an_unknown_or_expired_user_code_shows_an_error_page() {}
#[tokio::test] async fn a_denied_device_gets_access_denied() {}
#[tokio::test] async fn device_codes_expire_after_10_minutes() {}
#[tokio::test] async fn user_codes_are_case_and_dash_insensitive() {}
#[tokio::test] async fn a_device_code_issues_tokens_once() {}
#[tokio::test] async fn pages_set_their_security_headers() { /* CSP, Referrer-Policy, Cache-Control on every page */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-auth --test device` — Expected: FAIL.
- [x] **Step 3: Implement.**
- [x] **Step 4: Run** `cargo test -p sekisho-auth` — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-auth` — `feat(auth): device flow`.

*As built (2026-11-14):*
- **Every sign-in at Dex is bound to the browser that started it**, the
  code flow's (a fix to Task 6) and the device flow's. Without it, someone
  who starts a sign-in and forwards Dex's link has another person's sign-in
  finish as their own; for a device, the callback would approve the
  attacker's device without the victim ever seeing the confirmation page
  (RFC 8628 section 5.4). The Dex `nonce` is the SHA-256 of a random cookie
  value (OpenID Connect Core section 15.5.2), so the store needs no new
  column. The cookie is `__Host-sekisho_signin_<first 8 bytes of
  SHA-256(state), hex>` (no prefix over plain HTTP), `HttpOnly`,
  `SameSite=Lax` (Dex sends the browser back with a top-level GET), 10
  minutes. The callback takes the request first (a forwarded link is used
  up whoever follows it), then refuses a browser without the cookie: a 400
  page, no redirect, no Dex exchange. Every callback answer deletes the
  cookie. ACH binds its pending sign-ins the same way (a per-request
  `__Host-` `SameSite=Lax` cookie, `oauth_authorize.go`); Obot binds its
  auth-provider round trip with a `SameSite=Lax` cookie. Tests:
  `a_forwarded_dex_link_signs_nobody_in`,
  `a_forwarded_device_link_approves_nothing`.
- **The confirmation form refuses a post from another site** with a token in
  a `SameSite=Strict` cookie (`__Host-sekisho_device`, 10 minutes) that must
  match the form's hidden `csrf` field (compared in constant time); the
  cookie is deleted once the form is used. Not ACH's `Origin` check: pages
  here send `Referrer-Policy: no-referrer`, under which browsers send
  `Origin: null` even on our own form posts. Test:
  `a_cross_site_confirm_is_refused`.
- The device callback (corrected after Task 8, 2026-11-14: Task 7 had taken
  ACH's "any Dex error denies the device" unquestioned): only Dex's
  `access_denied` denies the device; `temporarily_unavailable` is a 503 page
  and any other Dex error, or neither a code nor an error, a 502 page, and
  the code stays usable. The code flow passes the same distinction to the
  client (RFC 6749 section 4.1.2.1): `access_denied`,
  `temporarily_unavailable`, or `server_error` for anything else (ACH
  answers `access_denied` to all, without `iss`). Tests:
  `dex_errors_reach_the_client_for_what_they_are`,
  `other_dex_errors_keep_the_device_pending`. A refused sign-in (a disabled user, an unknown local account, no
  Dex refresh token: a 403 page); Dex unreachable leaves it pending (a 503
  page); an expired device shows the unknown-code page. The exchange, the
  sign-in and the approval run on a task the browser can't cancel. Pages:
  "Signed in. Return to your terminal.", "Sign-in cancelled", "Sign-in
  refused", "That code didn't work" (with a link back to the form).
- The confirmation page names the client from `clients::find` and also
  says that someone who sent the person the code is trying to sign in as
  them. The form page fills the code in from `?user_code=`; nothing happens
  until it is submitted and confirmed.
- The device grant is `device::redeem`, which the token endpoint calls; so
  `tokens.rs` changed too (the grant added, its helpers `pub(crate)`). The
  signing key is checked before the poll, so an approved device's single
  issue isn't spent on a 503. A user disabled after approving gets
  `invalid_grant`.
- The in-process test harness moved to `tests/common/app.rs`, shared by
  `oauth.rs` and `device.rs`, and carries cookies. Its clock starts on a
  whole second: PostgreSQL keeps microseconds, so a limit then falls
  exactly where a test puts it (a mutant of the expiry check survived
  until then).
- ACH (`e81983b`, 2026-11-14) and Obot (`8443600ab`, 2026-11-13) were
  checked. Obot's device login is different: a person already signed in
  to Obot enters the code through a JSON API, with 8 characters from 32,
  for 5 minutes. Neither limits guesses at user codes specifically (Obot
  has a general 100 requests a second per IP for unauthenticated calls);
  Sekisho has no rate limiter yet. Deferred, to raise for plan 8.
- Extra tests: `only_clients_with_the_device_grant_start_it`,
  `a_disabled_user_cannot_approve_a_device`, `a_dex_error_denies_the_device`,
  `a_browser_leaving_the_callback_still_approves_the_device`,
  `a_forwarded_device_link_approves_nothing`,
  `a_cross_site_confirm_is_refused`, `a_forwarded_dex_link_signs_nobody_in`
  and `pages::cookies_are_read_and_written`.

### Task 8: Local accounts, the first admin and recovery

**Files:**
- Create: `crates/sekisho-auth/src/local.rs`, `crates/sekisho-auth/tests/local.rs`
- Modify: `crates/sekisho-auth/src/{pages,lib}.rs`, `crates/sekisho-auth/Cargo.toml` (`bcrypt`), `Cargo.toml`, `Cargo.lock`, `crates/sekisho-server/src/main.rs` (`admin-link`)

**Interfaces:**
- Consumes: Tasks 2–4, 6.
- Produces:
  - `local::check_password(&str) -> Result<(), PasswordError>` (12 characters, 72 bytes); `local::hash_password(&str) -> String` (bcrypt, cost 12).
  - `local::invite(&AuthState, email, name) -> Result<(User, SetupLink)>`, `SetupLink { url: Url, expires_at }` (`<public>/setup/<token>`).
  - `local::reset(&AuthState, &Uuid) -> Result<SetupLink>`: Dex `delete_password`, end sessions (`password_reset`), delete the Dex token, a new link.
  - `local::delete(&AuthState, &Uuid) -> Result<()>`: Dex `delete_password`, disable the user.
  - `GET|POST /setup/{token}`: password and confirmation; `put_password` to Dex with the user's `local_dex_user_id` (create, else update), then `use_setup_link`; a link made with `make_admin` marks the user admin. Errors re-show the form with a message; a used, expired or unknown link shows an error page.
  - `GET|POST /setup`: while `setup_completed()` is false, a form for the bootstrap token, email, name, password and confirmation; it creates the local user, its Dex password and the admin mark, and completes the setup. Afterwards 404 with "Sekisho is set up; sign in." A wrong token re-shows the form, after a 1 s delay.
  - `sekisho admin-link --email <address>` (needs `SEKISHO_DATABASE_URL` and `SEKISHO_PUBLIC_URL`): finds or creates the local user, enables it, and prints a `make_admin` setup link. It makes no Dex call.

- [x] **Step 1: Write the failing tests:**

```rust
#[tokio::test] async fn setup_creates_the_first_admin_once() {}
#[tokio::test] async fn setup_needs_the_bootstrap_token() {}
#[tokio::test] async fn a_setup_link_sets_the_password_in_dex_once() { /* FakeDex got a $2 bcrypt hash of cost 12 and the local user id */ }
#[tokio::test] async fn passwords_follow_the_rules() { /* 11 characters, 73 bytes, a mismatched confirmation → form again */ }
#[tokio::test] async fn the_password_never_reaches_the_database_or_the_log() {
    // pg_dump-like scan of every text and bytea column, and a captured tracing subscriber: no plaintext
}
#[tokio::test] async fn a_reset_removes_the_old_password_and_ends_sessions() {}
#[tokio::test] async fn admin_link_recovers_a_local_admin() {}
```

- [x] **Step 2: Run** `cargo test -p sekisho-auth --test local` — Expected: FAIL.
- [x] **Step 3: Implement.** bcrypt moves from `[dev-dependencies]` to `[dependencies]`; if `Cargo.lock` changes, run `pin-versions.sh --lock --since HEAD`.
- [x] **Step 4: Run** `cargo test -p sekisho-auth` and `cargo test -p sekisho-server` — Expected: PASS.
- [x] **Step 5: Commit** `Cargo.toml Cargo.lock crates/sekisho-auth crates/sekisho-server` — `feat(auth): local accounts, first admin and admin-link`.

*As built (2026-11-14):*
- **Passwords follow NIST SP 800-63B-4, not the plan's 12 characters**
  (D121, decided by the user on 2026-11-14 after asking for the best way
  rather than ACH's or Obot's): at least 15 characters, at most 72 bytes,
  and zxcvbn's top score (more than 10^10 guesses) with the account's email
  and its parts, its name and `sekisho` as known words (D122, our call). No
  composition rules. `check_password(password, &context_words(email,
  name))`; `PasswordError { TooShort, TooLong, Guessable(Option<String>) }`,
  the hint being zxcvbn's warning. Measured before choosing: a score of 3
  accepted `Password1234567!` and a name with a year (`adalovelace2026!`);
  the top score refuses them and accepts phrases such as `my cat eats
  tulips on fridays`. New dependency `zxcvbn` 3.1.1 (MIT, 2026-04-24,
  default features off), with `fancy-regex` 0.18.0.
- What ACH and Obot do (ACH `f3e9348`, Obot `8443600ab`): ACH runs no local
  accounts (Dex is installed separately; admins come from identity-provider
  groups). Obot's local accounts hash with argon2id in its own database,
  check a 12 minimum with Go's `len` (bytes), compare its bootstrap token
  with plain `!=` and no delay, make the first owner from environment
  variables, sign a person out everywhere on an admin's reset, and have no
  recovery for a lost admin. Sekisho counts characters, adds the
  guessability check, compares in constant time with a queued delay, makes
  the first admin on `/setup`, and has `admin-link`.
- **Bootstrap tokens are checked one at a time**: a process-wide queue, and
  a wrong token holds it for a second, so parallel guesses gain nothing (a
  per-request delay alone doesn't slow them). Per replica. Test:
  `wrong_bootstrap_tokens_wait_their_turn`.
- `/setup`: a wrong token is 401 and the form again (email and name kept,
  never a secret); a password problem is 400; Dex unreachable or failing is
  503 (500 for an answer Sekisho refuses). A local account left by an
  earlier try whose Dex password failed is used again, and enabled if
  disabled; then the admin mark, then `complete_setup`.
- `/setup/{token}`: a used, expired or unknown link is a 404 page. Errors
  re-show the form (400; 503 or 500 when Dex fails, and the link stays
  usable). The password goes to Dex (bcrypt on a blocking thread; Dex's
  username is the name, or the email), then the link is used up, then a
  `make_admin` link marks the admin.
- `reset` and `delete` run on a task of their own, so a caller that hangs
  up can't leave Dex and Sekisho half changed. `reset` deletes the Dex
  password first (if Dex fails, nothing changes in Sekisho), then ends the
  sessions (`password_reset`) and deletes the Dex token, then makes a link
  (earlier unused ones stop working). `LocalError { NotLocal, Store, Dex,
  Interrupted }`.
- `local::admin_link(&Store, &Url, email, now)` holds the logic; `sekisho
  admin-link --email` prints the link (never logs it) and refuses a
  `SEKISHO_PUBLIC_URL` that isn't http or https. `sekisho-server` takes
  `sekisho-auth` as a dependency, so the commit also takes its
  `Cargo.toml`. Run once by hand against PostgreSQL 18: the account is made
  lowercased and local, not yet an admin, and the link is stored hashed.
- `pages::{field, alert}` for forms. The test harness gained `BOOTSTRAP` and
  `assert_page` (moved from `device.rs`); `sqlx` and `tracing-subscriber`
  are dev-dependencies.
- The never-stored test reads every row of every table (bytea as hex) and a
  TRACE log of the whole test binary, and finds no password (plain or hex),
  bcrypt hash, bootstrap token or setup token.
- Extra tests: `password_rules`, `a_dex_failure_keeps_the_link`,
  `deleting_a_local_account_removes_its_password_and_disables_it`,
  `only_local_accounts_are_reset_or_deleted`,
  `wrong_bootstrap_tokens_wait_their_turn`,
  `setup_pages_carry_their_security_headers`.

### Task 9: The API for people, admins by session, and offboarding

**Files:**
- Create: `crates/sekisho-server/src/auth.rs` (replaces `admin_auth.rs`), `crates/sekisho-server/src/api/{me,users,groups,local_accounts,connectors,signing_keys}.rs`, `crates/sekisho-server/tests/people.rs`
- Modify: `crates/sekisho-server/src/{config,app,main,lib}.rs`, `crates/sekisho-server/src/api/{mod,environments,keys,budgets}.rs`, `crates/sekisho-server/tests/api.rs`, `crates/sekisho-server/Cargo.toml`

**Interfaces:**
- Consumes: everything above.
- Produces:
  - Settings (`ServerConfig::from_env`): `SEKISHO_PUBLIC_URL` (required; absolute `http`/`https`, no query or fragment, trailing `/` removed), `SEKISHO_DEX_ISSUER` (required), `SEKISHO_DEX_URL` (default: the issuer's origin), `SEKISHO_DEX_GRPC` (required, `host:port`), `SEKISHO_ADMIN_GROUPS` (optional comma list). Plan 1's variables stay; `SEKISHO_BOOTSTRAP_TOKEN` now serves only `/setup`.
  - `auth::Caller { user: CachedUser, session: Uuid, admin: bool }` (`admin = access::is_admin(user.admin_mark, &user.access, &admin_groups)`, from `SEKISHO_ADMIN_GROUPS`); `require_user` and `require_admin` middleware. No token → 401; the bootstrap token → 401 with "sign in; the bootstrap token only works on /setup"; a user on an admin route → 403 `{"error":"forbidden"}`.
  - `AppState::new(store, secret_box, settings, cache: Arc<AuthCache>, dex: Arc<dyn Dex>)`; `router` merges `sekisho_auth::router`.
  - User routes (any signed-in user):
    - `GET /api/v1/me` → `{id, email, name, local, admin, groups}`;
    - `GET /api/v1/me/environments` → `[{name, description, notice, models}]`, only those the user can use;
    - `GET|POST /api/v1/me/keys` (POST `{environment, name, expires_at?}` → 201 with `token` once; an environment the user can't use → 422 on `environment`; an `owner` field → 400);
    - `POST /api/v1/me/keys/{id}/{suspend|resume|revoke}` → 204; someone else's key → 404.
  - Admin routes (plan 1's, now behind `require_admin`, plus):
    - `GET /api/v1/users`, `GET /api/v1/users/{id}` → `{id, email, name, local, admin, admin_by_group, groups, connector, disabled, disabled_at, idp_refused_at, last_sign_in_at, created_at}`;
    - `PATCH /api/v1/users/{id}` `{admin?, disabled?}`; an admin can't un-mark or disable themselves (409);
    - `POST /api/v1/users/{id}/offboard` `{new_owner?}` → `{ended_sessions, revoked_keys, handed_over, dex_refresh_revoked}`; Dex's `revoke_refresh` runs after the commit, and a failure is `dex_refresh_revoked: false`, logged; an admin can't offboard themselves (409);
    - `GET|POST /api/v1/groups`, `DELETE /api/v1/groups/{name}`, `PUT|DELETE /api/v1/groups/{name}/members/{user_id}` (204);
    - `POST /api/v1/local-accounts` `{email, name?}` → 201 `{user, setup_url, expires_at}`; `POST /api/v1/local-accounts/{id}/reset` → `{setup_url, expires_at}`; `DELETE /api/v1/local-accounts/{id}` → 204;
    - `GET /api/v1/connectors` → `[{id, type, name}]` (never the config); `PUT /api/v1/connectors/{id}` `{type, name, config}`; `DELETE /api/v1/connectors/{id}` (also ends the sessions of users whose connector it was, `connector_deleted`);
    - `POST /api/v1/signing-keys/rotate` → 204.
  - Changed admin routes: environments carry `owner` (user ID; in and out) and `owner_email` (out, ignored in); keys answer `owner` (user ID) and `owner_email`; `POST /api/v1/environments/{name}/keys` is gone (keys are created by their owner); budgets take `person` as a user ID.
  - `serve` start-up: `DexClient::new` with `client_id` `sekisho`, `store.dex_client_secret()` and `redirect_uri` `<SEKISHO_PUBLIC_URL>/oauth/callback`; `rotate_signing_key(force: false)` before listening; `dex.ensure_client()`, retried every 5 s in the background until it succeeds (sign-in answers 503 until then); hourly `rotate_signing_key(force: false)`; `sweep::check_key_owners` every 10 minutes (each owner is checked at most daily).

- [x] **Step 1: Write the failing tests** (`tests/people.rs`; `tests/api.rs` moves to admin session tokens from `sekisho_testkit::people`):

```rust
#[tokio::test] async fn admin_routes_need_an_admin_session() {
    // none → 401; bootstrap token → 401 naming /setup; a user → 403; a marked admin → 200;
    // a member of a SEKISHO_ADMIN_GROUPS group → 200; un-marked → 403 on the next request
}
#[tokio::test] async fn me_lists_only_usable_environments() {}
#[tokio::test] async fn keys_are_created_by_their_owner() {
    // owner field → 400; environment without access → 422; token once; admin revokes it; another user → 404
}
#[tokio::test] async fn environment_owner_defaults_to_the_creator() {}
#[tokio::test] async fn person_budgets_take_a_user_id() { /* unknown → 422 on person */ }
#[tokio::test] async fn offboarding_needs_a_new_owner_when_the_person_owns_environments() { /* 422 listing them */ }
#[tokio::test] async fn offboarding_completes_when_dex_is_down() { /* FakeDex Unavailable → 200, dex_refresh_revoked false */ }
#[tokio::test] async fn admins_cannot_remove_themselves() {}
#[tokio::test] async fn local_accounts_api() { /* invite → setup_url; duplicate → 409; reset; delete */ }
#[tokio::test] async fn groups_api() {}
#[tokio::test] async fn connectors_api_never_returns_config() { /* types allow-list; id local → 422 */ }
#[tokio::test] async fn users_api_disables_and_ends_sessions() {}
#[tokio::test] async fn signing_key_rotation_on_demand() {}
#[test] fn new_settings_are_required_and_checked() { /* each missing variable named; a public URL with a query refused */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-server` — Expected: FAIL.
- [x] **Step 3: Implement.** Delete `admin_auth.rs`; the gateway agents' `require_gateway` moves to `auth.rs` unchanged.
- [x] **Step 4: Run** `cargo test --workspace`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-server crates/sekisho-testkit` — `feat(server): people API, admin sessions and offboarding`.

*As built (2026-11-14):*
- What ACH and Obot do (ACH `f3e9348`, Obot `8443600ab`): Obot refuses to
  remove its last owner or admin (`LastOwnerError`, `LastAdminError`) and
  makes a switch of auth provider verify the new one first; ACH's per-person
  action revokes keys one by one, collecting errors, and doesn't touch Dex.
  Sekisho: an admin can't un-mark, disable, offboard or delete themselves,
  can't leave or delete the Sekisho group that alone makes them an admin,
  and can't delete the connector they signed in through (all 409), so
  whoever acts stays an admin and signed in; offboarding is one transaction,
  then Dex.
- `auth::Caller { user: User, session, admin }`: the user is read from the
  database on every request (not the cache's `CachedUser`), so an admin
  mark or a disabling applies at the very next request; the cache gives the
  published keys and the ended sessions. 401s carry a message and
  `WWW-Authenticate: Bearer realm="sekisho"` (RFC 6750): sign in; the
  bootstrap token only works on /setup; session token expired; not a
  session token (environment keys work only on the gateway); session ended.
  `ApiError` gains `Unauthorized(String)`, `Forbidden` and `Unavailable`
  (503).
- `UserBody`: `admin` is the mark (what `PATCH` sets) and `admin_by_group`
  the groups' part; `idp_groups` is also in the answer, beside `groups`
  (Sekisho's).
- `POST /api/v1/me/keys`: an environment that doesn't exist and one the
  person can't use get the same 422 on `environment`, so the answer reveals
  no environment's name.
- Offboarding: Dex's `revoke_refresh` runs after the commit on a task the
  caller can't cancel, within Dex's timeout; `dex_refresh_revoked` is also
  `true` when Dex holds no sign-in of theirs.
- Connectors: a name of 1 to 100 characters; Dex's refusal is a 422 on
  `config` that neither quotes nor logs Dex's message (it may quote the
  config); Dex unreachable is 503.
- Sign-ins wait for Dex: `AppState::dex_ready()`, set by
  `app::register_with_dex(&state, retry)`; a layer on the sign-in routes
  answers 503 for `/oauth/authorize`, `/oauth/device/confirm` (pages) and
  `/oauth/device_authorization` (JSON) until then. `app::start_sign_in_upkeep(
  &state, KEY_ROTATION_CHECK, IDP_SWEEP_EVERY)` (1 h, 10 min). Both live in
  `app.rs` rather than `main.rs`, so tests can run them. `serve` makes the
  signing key before listening and loads the cache with the public URL
  without its trailing slash as issuer. Run by hand with no Dex: metadata,
  JWKS (one key) and `/setup` answered, a sign-in got 503, and registration
  was retried about every 15 s (after the first failure tonic's channel
  waits out the 10 s timeout).
- Settings: `ServerConfig.dex: DexSettings { issuer, http_url, grpc }`;
  `Settings.public_url` (a `Url`, its trailing slash trimmed except the
  root's) and `admin_groups` (any group name, such as GitHub's `org:team`;
  since the final review, a Sekisho group or `<connector>/<group>`: D124).
  The public and Dex URLs also refuse user information; `SEKISHO_DEX_GRPC`
  refuses a scheme.
- Tests: the server's harness is `tests/common/mod.rs`, shared by `api.rs`
  and `people.rs`; its owner is a marked admin in `eng`, and keys are made
  through `/api/v1/me/keys`. `admin_routes_need_bootstrap_token` and
  `owners_and_persons_are_user_ids` gave way to `people.rs`. Extra tests:
  `sign_in_waits_for_dex_registration`; the connector test also covers an
  admin's own connector.
- `sekisho-server` takes `sekisho-auth` and `url`; the commit takes
  `Cargo.lock` (new edges only) and not `crates/sekisho-testkit`, which
  didn't change.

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

- [x] **Step 1: Write the failing tests** (`tests/people.rs`, `#[ignore]`):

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

- [x] **Step 2: Run:**

```bash
docker compose -f e2e/docker-compose.yml up -d --build --wait
```
```bash
cargo test -p sekisho-e2e -- --ignored --test-threads=1
```

Expected: FAIL on the first missing piece.
- [x] **Step 3: Implement** the Compose changes, the helpers and the reseeding of plans 1–1c's tests.
- [x] **Step 4: Run** both commands again — Expected: all of plans 1–1c's 27 tests and these 12 PASS, twice in a row. Then `docker compose -f e2e/docker-compose.yml down -v`.
- [x] **Step 5: Commit** `e2e crates/sekisho-e2e README.md .claude/CLAUDE.md .claude/skills/working-with-agentgateway/SKILL.md` — `test(e2e): sign-in, sessions through the gateway and offboarding`.

*As built (2026-11-14):*
- **No SAML (D123, decided by the user on 2026-11-14).** Writing the
  README's refresh paragraph, Dex v2.46.1's source showed that
  `shouldIssueRefreshToken` (`server/grants/grants.go`) gives no refresh
  token when a connector can't refresh, and the SAML connector can't, so
  Sekisho's callback refused every SAML sign-in (`access_denied`). ACH
  (`f3e9348`) lets SAML users in and ends their sessions at the first
  refresh; Obot (`8443600ab`) has no SAML. The user chose OIDC instead:
  design 9.1 and section 14, the comparison, the README, `decisions.tsv`
  D123, and the connector API refusing type `saml` (its own commit, test
  first).
- `refresh_rechecks_dex` shows the re-check by taking Dex away: with D104 a
  deleted local password is Dex's own HTTP 500, and deleting the account
  also disables the user, so the plan's "after the local account is deleted
  → invalid_grant" proves nothing about Dex. The test refreshes, stops Dex
  (`docker compose stop dex`): `503 temporarily_unavailable`; starts it: the
  same refresh token works; then deletes the account: `invalid_grant`.
- `tests/e2e.rs`'s helpers moved to the library (`src/lib.rs`, with
  `src/sign_in.rs`), shared with `tests/people.rs`. `admin()` uses an admin
  session: signed in once per test binary, refreshed after 50 minutes, and
  signed in again on a 401; `by(token, ...)` calls the API as anyone.
  `invite` takes the admin's access token; extra helpers: `try_sign_in`,
  `set_password`, `join`, `leave`, `revoke`, and a `Browser` with one
  cookie jar for 127.0.0.1 (cookies are scoped by host, so Sekisho's and
  Dex's share it), which the sign-in binding needs.
- Compose: `dex-db` creates `dex` only if missing; `dex` has a health check
  (its discovery document) and `sekisho` waits for it.
- The 12 tests passed on the first run (Tasks 6–9 built what they check),
  so the RED step was shown with negative controls rather than a rebuilt
  image per mutant: no logout, no offboarding, the outsider in the group,
  another issuer expected, Dex left running each make their test fail.
- Measured: logout and offboarding cut running streams 0.97–0.99 s later;
  medians 8.2 ms without hooks and 11.1 ms with hooks and a session token
  (8.0 and 10.6 ms with a key), in the agentgateway skill.
- The e2e image is built offline from crates vendored on the host and a
  scratch copy of the Dockerfile (Norton's TLS scanning); the repo's
  Dockerfile is unchanged.
- The commit also takes `Cargo.lock` (the e2e crate's new dependency edges,
  no new package).

## Final review (2026-11-14)

An independent review of the whole plan (`dedc2cd..fcc8077`, fresh context,
Opus) found one Critical and two Important; one Minor was re-graded
Important. Fixed test first, each RED shown:

- **Critical: a refresh deadlocked with disabling, offboarding, deleting a
  local account or a refusal.** The refresh held its session's row while it
  stored Dex's answer through `Store::sign_in`, which locks the person's
  row; the others lock the person's row, then the sessions. PostgreSQL saw
  no cycle (the session's holder waited in the application), so both hung
  for good and drained the pool. Now `revalidate_session` hands back the
  lock and Dex's identity; the handler rotates and commits, then
  `revalidate::record` stores the identity through
  `Store::confirm_identity` (by user ID, on its own task), which never
  clears a refusal recorded meanwhile (our call D127). Four race tests
  (`*_mid_refresh_*`) hung before and pass after.
- **Important: a Dex answer lost after the rotation became a refusal.** A
  timeout or a dropped connection after Dex had rotated its token left
  Sekisho with the old one, which Dex later refused, ending every session
  and making keys invalid. Now an unreachable answer is asked for again at
  once with the same token, and Sekisho's Dex runs with
  `reuseInterval: 30s` (D125, our call; `e2e/dex.yaml`). `FakeDex` gained
  `reuse_interval` and `lose_refresh_answers`.
- **Important: identity providers' groups shared one namespace with
  Sekisho's (D124, decided by the user).** They are stored as
  `<connector>/<group>` (`sekisho_core::access::idp_group`); access groups
  and `SEKISHO_ADMIN_GROUPS` must name a Sekisho group or one of those
  (`is_group_reference`). Every fixture that relied on a GitHub group
  matching a bare access group now names `github/eng`.
- **Important (re-graded from Minor): deleting a connector left its
  people's keys working until the daily check.** `Store::connector_deleted`
  now treats them as refused there (D126, our call).

### Minors fixed (2026-11-14)

At the user's request, nine of the review's minors were fixed in a second
test-first pass (each RED shown, each fix with a mutant killed):

- the pool's size is `SEKISHO_DATABASE_MAX_CONNECTIONS` (default 20), and
  every connection carries 60 s idle-transaction and 30 s lock limits
  (`StoreOptions`, `CONNECTION_LIMITS`; migrations run without the lock
  limit) (D128);
- an admin's suspension holds against the key's owner:
  `env_keys.suspended_by_admin`, migration 0007,
  `Store::set_suspended_by_owner` answers 409 (D129);
- a setup link is held from check to use (`Store::claim_setup_link`,
  `SetupClaim::use_up`), so Dex keeps the password of the submission told it
  worked; disabling and offboarding delete unused links (D130);
- a reused code ends the session it issued, even one still being issued
  (`auth_codes.session_id` and `reused_at`, `Store::record_code_session`)
  (D131);
- the metadata is also at the path-inserted URL of RFC 8414 section 3.1
  (D132);
- a bootstrap try while one is checked is answered 429 at once, with
  `Retry-After: 1`; the lock is `AuthState::bootstrap_check`, one per
  replica (D133);
- `AuthCache::reload` keeps users read on demand after it began
  (`begin_reload`, `finish_reload`);
- identity providers' groups are stored sorted and once each, so a
  reordering announces nothing;
- sign-in records past use are purged after a week, hourly, in the sign-in
  upkeep (`Store::purge_sign_in_records`, `SIGN_IN_RECORDS_KEPT`) (D134).

Left for later: two sign-ins finishing out of order (plan 8), and an
upgrade note for migration 0005 (plan 7's release notes).
