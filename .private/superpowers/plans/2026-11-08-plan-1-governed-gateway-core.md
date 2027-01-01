# Plan 1: Governed gateway core — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust `sekisho` server that stores providers, models, environments,
environment keys and budgets in PostgreSQL, drives an unmodified agentgateway,
and enforces keys, mid-stream revocation and USD budgets on every model request.

**Architecture:** `sekisho serve` exposes an admin JSON API (bootstrap-token
auth until plan 2), renders agentgateway's local config from the database, and
serves agentgateway's hooks: HTTP `extAuthz` (keys, environment, budget
pre-check), gRPC remote rate limit (spend charging), and gRPC `ext_proc` (cut
streams on revocation). `sekisho gateway-agent` runs next to each agentgateway,
long-polls the rendered config, and writes it atomically. Replicas share state
through PostgreSQL and `LISTEN/NOTIFY`. This productises the spike.

**Tech Stack:** Rust 1.99.1 (edition 2024), tokio 1.54.1, axum 0.8.9,
tonic/tonic-build 0.14.6, prost/prost-build 0.14.4, sqlx 0.9.1 (postgres,
runtime-tokio, time, uuid, migrate), serde 1.0.229, serde_json 1.0.154,
serde_yaml_ng 0.10.0, clap 4.6.7, tracing 0.1.44, tracing-subscriber 0.3.23,
reqwest 0.13.5, aes-gcm 0.11.1, sha2 0.11.1, rand 0.10.3, base64 0.23.1,
thiserror 2.0.21, anyhow 1.0.104, time 0.3.55, uuid 1.29.0, tokio-stream 0.1.19,
testcontainers 0.28.0, jsonschema 0.60.1, tempfile 3.27.0. PostgreSQL 18.
agentgateway v1.7.0.

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`
(sections 4.4–4.6, 7, 9.3–9.6, 9.13, 10, 11). Spike evidence:
`.private/research/spike-agentgateway.md`.

**Out of scope here (later plans):** sign-in, users and Dex (plan 2; this also
brings people's session tokens and the `invalid` key state for owners who lost
access), catalogs, environment owners and quarantine (plan 3), `sekisho use`
delivery (plan 4), MCP and A2A routes (plan 5), audit, budget alert webhooks
and FOCUS spend export (plan 6, though they sit in design section 9.6), web UI
(plan 7), Helm and release packaging (plan 8).
Also out of scope: Bedrock and Azure providers (plan 1b; this plan builds
Anthropic, OpenAI, Gemini and OpenAI-compatible), and an xDS control plane
(release 1 uses the config file and gateway agent).

## Global Constraints

- Sekisho's server and CLI are Rust; nothing in this plan is non-Rust except the e2e Compose file.
- Licence: Apache-2.0. The `LICENSE` file is already in the repo (official text, added before plan 1); set `license = "Apache-2.0"` in every crate.
- agentgateway is used unmodified, pinned to `cr.agentgateway.dev/agentgateway:v1.7.0`. Bump to the first release containing upstream PRs #4302 and #4304 (DNS cache fix) when one exists, and set its DNS `maxTTL` low.
- PostgreSQL is the only stateful dependency (`postgres:18` in dev and tests).
- The hooks implement Envoy's standard protocols (`ext_authz`, `rls.proto`, `ext_proc`) and hold no agentgateway-only logic. Gateway-specific details (routes, descriptor entries, CEL) live in Task 6's rendered configuration (design section 9.4, risk 13).
- Hooks fail closed by default: `extAuthz.failureMode: deny`, `remoteRateLimit.failureMode: failClosed`, `extProc.failureMode: failClosed`. Admins may switch each hook to fail open (`SEKISHO_HOOKS_FAIL_OPEN=authz,ratelimit,extproc` in this plan; UI in plan 7).
- A Sekisho token never reaches a provider, in any header (spec section 10).
- Configuration changes must never end running streams.
- Targets (spec section 2): config change live at the gateway under 5 s; running stream ended under 2 s after revocation; the next request refused after a budget is used up; hooks add under 5 ms median per request; spend recorded equals agentgateway's catalog price.
- Environment and provider names: lowercase `[a-z0-9-]`, 1–63 chars, no leading or trailing hyphen, unique.
- Each environment uses at most one provider per API format in release 1 (spec: each model maps to one provider; routing comes in release 2).
- Money is integer micro-USD (`i64`); prices are micro-USD per 1,000,000 tokens.
- Provider API keys and other secrets are encrypted at rest with AES-256-GCM (`SEKISHO_ENCRYPTION_KEY`, base64 of 32 bytes); environment key secrets are stored as SHA-256 hashes and shown once.
- Every crate pins the versions in Tech Stack via `[workspace.dependencies]`; `rust-toolchain.toml` pins `1.99.1`.
- Indirect dependencies follow the 14-day rule too. Any task that changes `Cargo.lock` runs `bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD` before its commit and applies the `cargo update --precise` pins it prints (Task 1's lock took `syn` and `itoa` published that day; fixed in Task 2).
- `.gitattributes` (already in the repo) sets `* text=auto eol=lf` (CRLF scripts broke containers in the spike).
- Never `git add` anything under `.private/` (internal, excluded locally). Commit only the paths each task lists. Commit messages end with the attribution trailer the session specifies.

## Review Focus

1. **Sekisho unreachable** while agentgateway is up: model requests are refused (not served unchecked). Test: e2e `sekisho_down_requests_refused` (Task 12).
2. **Odd `Authorization` headers** (missing, not `Bearer`, garbage, a valid key for another environment, a key exactly at its expiry instant): 401 or 403 with a JSON error, never 200 or 500. Test: `authz_rejects_malformed_and_foreign_credentials` (Task 9).
3. **Concurrent charges** crossing a budget: no lost updates; total spend equals the sum of charges; each threshold is crossed by exactly one charge, so plan 6's alerts fire once. Tests: `concurrent_charges_are_not_lost` and `threshold_crossed_exactly_once` (Task 5).
4. **Window rollover** (month end, ISO week start, rolling windows from creation time): spend from a previous window does not count. Test: `calendar_month_rolls_over_at_utc_midnight` and `rolling_window_aligns_to_creation` (Task 1), `spend_resets_in_new_window` (Task 5).
5. **A referenced model or provider disappears**: deleting a provider or model still used by an environment is refused with `in_use`; an environment with no usable models renders no routes but the gateway config stays valid. Tests: `delete_provider_in_use_is_refused` (Task 3), `env_without_models_renders_no_routes` (Task 7).

---

## File structure

```
Cargo.toml                      workspace + [workspace.dependencies]
rust-toolchain.toml             1.99.1
.gitattributes  LICENSE      (both already present)
crates/
  sekisho-core/src/             pure domain types, no IO
    lib.rs names.rs money.rs window.rs formats.rs keys.rs secret_box.rs
  sekisho-store/                PostgreSQL repositories
    migrations/0001_init.sql
    src/lib.rs error.rs notify.rs providers.rs models.rs environments.rs keys.rs budgets.rs gateway_config.rs
    tests/common/mod.rs (testcontainers Postgres) + one test file per repository
  sekisho-proto/                tonic code from vendored agentgateway v1.7.0 protos
    proto/{rls,ext_proc,shared_envoy}.proto proto/google/protobuf/*.proto build.rs src/lib.rs
  sekisho-gateway/              agentgateway config rendering + gateway agent
    schema/agentgateway-v1.7.0.config.schema.json
    src/lib.rs snapshot.rs render.rs agent.rs
    tests/render.rs tests/golden/basic.yaml tests/agent.rs
  sekisho-hooks/                hook services
    src/lib.rs cache.rs authz.rs ratelimit.rs extproc.rs
    tests/authz.rs tests/ratelimit.rs tests/extproc.rs
  sekisho-server/               the `sekisho` binary
    src/main.rs config.rs admin_auth.rs app.rs api/{mod,providers,models,environments,keys,budgets,gateway}.rs
    tests/api.rs
  sekisho-testkit/              mock model server (bin `sekisho-mock-model`)
    src/main.rs
  sekisho-e2e/                  end-to-end acceptance tests (ignored by default)
    tests/e2e.rs
e2e/docker-compose.yml  Dockerfile
```

---

### Task 1: Workspace and core domain types

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `crates/sekisho-core/Cargo.toml`, `crates/sekisho-core/src/{lib,names,money,window,formats}.rs`

**Interfaces:**
- Produces:
  - `names::EnvName::parse(&str) -> Result<EnvName, NameError>`, `.as_str()`; same for `ProviderName`. `ModelName::parse` allows `^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$`.
  - `money::MicroUsd(pub i64)`, deriving `Copy, Debug, PartialEq, Eq, PartialOrd, Ord`; `MicroUsd::from_usd_str(&str) -> Result<MicroUsd, MoneyError>`; `Display` prints `$0.004500`.
  - `window::WindowKind { Day, Week, Month }`; `window::BudgetWindow { kind: WindowKind, calendar: bool }`; `BudgetWindow::current(&self, now: OffsetDateTime, created_at: OffsetDateTime) -> (OffsetDateTime, OffsetDateTime)` returning `[start, end)`.
  - `formats::ApiFormat { Anthropic, OpenAi, Gemini }` with `path_segment() -> &'static str` (`anthropic`, `openai`, `gemini`); `formats::ProviderKind { Anthropic, OpenAi, Gemini, OpenAiCompatible }` with `api_format() -> ApiFormat` (`OpenAiCompatible → OpenAi`) and serde `snake_case`.

- [x] **Step 1: Write the failing tests** in each module's `#[cfg(test)]`:

```rust
#[test] fn env_name_rules() {
    assert!(EnvName::parse("data-team").is_ok());
    for bad in ["", "Data", "-x", "x-", "a_b", &"a".repeat(64)] { assert!(EnvName::parse(bad).is_err(), "{bad}"); }
}
#[test] fn usd_parsing() {
    assert_eq!(MicroUsd::from_usd_str("0.0045").unwrap(), MicroUsd(4500));
    assert_eq!(MicroUsd::from_usd_str("250").unwrap(), MicroUsd(250_000_000));
    assert!(MicroUsd::from_usd_str("0.0000001").is_err()); // below 1 micro-USD
    assert!(MicroUsd::from_usd_str("-1").is_err());
    assert_eq!(MicroUsd(4500).to_string(), "$0.004500");
}
#[test] fn calendar_month_rolls_over_at_utc_midnight() {
    let w = BudgetWindow { kind: WindowKind::Month, calendar: true };
    let (s, e) = w.current(datetime!(2027-01-31 23:59:59 UTC), datetime!(2026-06-15 0:00 UTC));
    assert_eq!((s, e), (datetime!(2027-01-01 0:00 UTC), datetime!(2027-02-01 0:00 UTC)));
}
#[test] fn calendar_week_starts_monday() {
    let w = BudgetWindow { kind: WindowKind::Week, calendar: true };
    assert_eq!(w.current(datetime!(2026-11-08 12:00 UTC), datetime!(2026-01-01 0:00 UTC)).0, datetime!(2026-11-02 0:00 UTC));
}
#[test] fn rolling_window_aligns_to_creation() {
    let w = BudgetWindow { kind: WindowKind::Day, calendar: false };
    let (s, e) = w.current(datetime!(2026-11-08 09:00 UTC), datetime!(2026-11-01 10:30 UTC));
    assert_eq!((s, e), (datetime!(2026-11-07 10:30 UTC), datetime!(2026-11-08 10:30 UTC)));
}
#[test] fn provider_formats() {
    assert_eq!(ProviderKind::OpenAiCompatible.api_format(), ApiFormat::OpenAi);
    assert_eq!(ApiFormat::Gemini.path_segment(), "gemini");
}
```

- [x] **Step 2: Run** `cargo test -p sekisho-core` — Expected: FAIL (modules not defined).
- [x] **Step 3: Implement** the types above. Rolling windows use fixed lengths (1 d, 7 d, 30 d) counted from `created_at`; calendar windows use UTC. Use `time` with the `macros` feature for tests.
- [x] **Step 4: Run** `cargo test -p sekisho-core` — Expected: PASS. Also `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` clean.
- [x] **Step 5: Commit** `Cargo.toml rust-toolchain.toml crates/sekisho-core` — `feat(core): workspace and domain types`.

### Task 2: Keys and secret encryption

**Files:**
- Create: `crates/sekisho-core/src/keys.rs`, `crates/sekisho-core/src/secret_box.rs`

**Interfaces:**
- Produces:
  - `keys::EnvKeyId(String)` (12 chars, lowercase base32).
  - `keys::GeneratedKey { id: EnvKeyId, token: String, secret_sha256: [u8; 32] }`, where the token is `sek_<id>_<secret>` and the secret is 32 random bytes, base64url without padding.
  - `keys::generate_key() -> GeneratedKey`; `keys::parse_token(&str) -> Option<(EnvKeyId, String)>`; `keys::hash_secret(&str) -> [u8; 32]`; `keys::verify_secret(&str, &[u8; 32]) -> bool` (constant-time).
  - `keys::KeyState { Active, Suspended, Expired, Revoked }`; `keys::effective_state(revoked_at: Option<OffsetDateTime>, suspended: bool, expires_at: Option<OffsetDateTime>, now: OffsetDateTime) -> KeyState`, with priority Revoked → Expired → Suspended → Active.
  - `secret_box::SecretBox::from_base64_key(&str) -> Result<SecretBox, SecretError>`; `.seal(&[u8]) -> Vec<u8>` (12-byte nonce ‖ ciphertext); `.open(&[u8]) -> Result<Vec<u8>, SecretError>`.

- [x] **Step 1: Write the failing tests:**

```rust
#[test] fn token_round_trip() {
    let k = generate_key();
    assert!(k.token.starts_with("sek_"));
    let (id, secret) = parse_token(&k.token).unwrap();
    assert_eq!(id, k.id);
    assert!(verify_secret(&secret, &k.secret_sha256));
    assert!(!verify_secret("wrong", &k.secret_sha256));
}
#[test] fn parse_rejects_garbage() { for t in ["", "sek_", "Bearer sek_x", "sek_short_secret!", "ek_abcdefghijkl_x"] { assert!(parse_token(t).is_none(), "{t}"); } }
#[test] fn state_priority() {
    let now = datetime!(2026-11-08 12:00 UTC);
    assert_eq!(effective_state(Some(now), true, Some(now), now), KeyState::Revoked);
    assert_eq!(effective_state(None, true, Some(now), now), KeyState::Expired); // expiry instant counts as expired
    assert_eq!(effective_state(None, true, None, now), KeyState::Suspended);
    assert_eq!(effective_state(None, false, None, now), KeyState::Active);
}
#[test] fn secret_box_round_trip_and_tamper() {
    let b = SecretBox::from_base64_key(&B64.encode([7u8; 32])).unwrap();
    let sealed = b.seal(b"sk-test");
    assert_eq!(b.open(&sealed).unwrap(), b"sk-test");
    let mut bad = sealed.clone(); *bad.last_mut().unwrap() ^= 1;
    assert!(b.open(&bad).is_err());
    assert!(SecretBox::from_base64_key("too-short").is_err());
}
```

- [x] **Step 2: Run** `cargo test -p sekisho-core keys secret_box` — Expected: FAIL.
- [x] **Step 3: Implement** with `rand` (OS RNG), `sha2`, `base64` (URL_SAFE_NO_PAD), `aes-gcm` (random nonce per seal).
- [x] **Step 4: Run** `cargo test -p sekisho-core` — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-core` — `feat(core): environment keys and secret box`.

### Task 3: Store foundation, providers and models

**Files:**
- Create: `crates/sekisho-store/{Cargo.toml,migrations/0001_init.sql}`, `src/{lib,error,notify,providers,models}.rs`, `tests/common/mod.rs`, `tests/providers_models.rs`

**Interfaces:**
- Consumes: Task 1 names and formats, Task 2 `SecretBox`.
- Produces:
  - `Store::connect(url: &str) -> Result<Store, StoreError>`; `Store::migrate(&self)`; `Store::pool(&self) -> &PgPool`.
  - `StoreError { NotFound, Conflict(String), InUse(String), Validation(Vec<FieldError>), Db(sqlx::Error), Secret(SecretError) }`; `FieldError { field: String, message: String }`.
  - `ChangeKind { Providers, Models, Environments, Keys, Budgets }`. `notify::notify(tx, ChangeKind)` sends `pg_notify('sekisho_changes', kind)` inside the same transaction. `Store::listen(&self) -> impl Stream<Item = ChangeKind>`.
  - Providers:
    - `NewProvider { name: ProviderName, kind: ProviderKind, base_url: Option<String>, api_key: String }`
    - `Provider { id: Uuid, name, kind, base_url, created_at }`
    - `create_provider(&self, &SecretBox, NewProvider) -> Result<Provider>`, `list_providers()`, `get_provider(&ProviderName)`, `provider_api_key(&self, &SecretBox, Uuid) -> Result<String>`, `delete_provider(&ProviderName)`.
    - *As built (final review, 2026-11-10):* `update_provider(&self, &SecretBox, &ProviderName, ProviderUpdate { api_key: Option<String>, base_url: Option<Option<String>> }) -> Result<Provider>` rotates the key or changes the base URL in place (`Some(None)` removes the override; refused for `OpenAiCompatible`), with create's validation; the name and kind never change; notifies `Providers`. Without it a key could only be rotated by deleting every model and environment that used the provider.
  - Models:
    - `NewModel { name: ModelName, provider: ProviderName, input_price: Option<MicroUsd>, output_price: Option<MicroUsd> }` (prices are micro-USD per 1M tokens; `None` means agentgateway's catalog). *As built (final review, 2026-11-10):* an `OpenAiCompatible` provider's models must have prices (`Validation` on `input_price` and `output_price`): the catalog has none for them, so their spend would be recorded as zero.
    - `Model { id, name, provider: ProviderName, provider_kind: ProviderKind, input_price, output_price }`
    - `create_model`, `list_models()`, `delete_model(&ModelName)`.
- Migration `0001_init.sql` creates all plan-1 tables:
  - `providers`
  - `models`
  - `environments` (with `access_groups text[]`)
  - `environment_models`
  - `env_keys` (`id text pk`, `environment_id`, `owner`, `name`, `secret_sha256 bytea`, `expires_at`, `suspended`, `revoked_at`, `created_at`, unique `(environment_id, name)`)
  - `budgets` (`scope` check `person|environment|key`, `name`, `environment_id`, `key_id`, `person`, `limit_micro_usd bigint`, `window_kind`, `calendar`, `created_at`)
  - `spend` (`budget_id`, `window_start`, `spent_micro_usd bigint`, pk both)
  - `gateway_config` (`version bigint`, `yaml text`, `sha256 bytea`, `created_at`)
  - *As built (final review, 2026-11-10):* migration `0002_seal_gateway_config.sql` deletes the stored versions and replaces `yaml` and `sha256` with `yaml_ciphertext bytea`: the YAML holds decrypted provider keys, so it is sealed with the `SecretBox` like them.

- [x] **Step 1: Write the failing tests** (`tests/common/mod.rs` starts `postgres:18` with testcontainers `GenericImage`, returns a migrated `Store` and a test `SecretBox`):

```rust
#[tokio::test] async fn provider_key_is_encrypted_and_readable() {
    let (store, sb) = common::store().await;
    let p = store.create_provider(&sb, new_provider("anthropic", ProviderKind::Anthropic, "sk-ant-test")).await.unwrap();
    let raw: Vec<u8> = sqlx::query_scalar("select api_key_ciphertext from providers").fetch_one(store.pool()).await.unwrap();
    assert!(!raw.windows(11).any(|w| w == b"sk-ant-test"));
    assert_eq!(store.provider_api_key(&sb, p.id).await.unwrap(), "sk-ant-test");
}
#[tokio::test] async fn duplicate_provider_is_conflict() { /* second create with same name → StoreError::Conflict */ }
#[tokio::test] async fn model_requires_existing_provider() { /* create_model with unknown provider → Validation([FieldError{field:"provider",..}]) */ }
#[tokio::test] async fn delete_provider_in_use_is_refused() { /* provider with a model → delete_provider → InUse("models: claude-sonnet-5-5") */ }
#[tokio::test] async fn changes_are_notified() {
    let (store, sb) = common::store().await;
    let mut rx = store.listen().await.unwrap();
    store.create_provider(&sb, new_provider("openai", ProviderKind::OpenAi, "k")).await.unwrap();
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), rx.next()).await.unwrap(), Some(ChangeKind::Providers));
}
```

- [x] **Step 2: Run** `cargo test -p sekisho-store --test providers_models` — Expected: FAIL.
- [x] **Step 3: Implement** the store, migration and repositories with sqlx runtime queries (no compile-time `DATABASE_URL` needed). `listen()` uses `PgListener` on `sekisho_changes`.
- [x] **Step 4: Run** the same command — Expected: PASS (Docker required).
- [x] **Step 5: Commit** `crates/sekisho-store` — `feat(store): postgres store, providers and models`.

### Task 4: Environments and environment keys

**Files:**
- Create: `crates/sekisho-store/src/{environments,keys}.rs`, `tests/environments_keys.rs`

**Interfaces:**
- Consumes: Task 3 store, Task 2 key functions.
- Produces:
  - `EnvironmentSpec { name: EnvName, description: String, notice: String, access_groups: Vec<String>, models: Vec<ModelName> }`
  - `Environment { id, spec: EnvironmentSpec, created_at, updated_at }`
  - `upsert_environment(EnvironmentSpec) -> Result<Environment>`, `get_environment(&EnvName)`, `list_environments()`, `delete_environment(&EnvName)` (cascades keys and budgets)
  - `EnvKey { id: EnvKeyId, environment: EnvName, owner: String, name: String, expires_at, suspended, revoked_at, created_at }` with `state(now) -> KeyState`
  - `create_key(&EnvName, owner: &str, name: &str, expires_at: Option<OffsetDateTime>) -> Result<(EnvKey, String /* token, shown once */)>`
  - `list_keys(&EnvName)`, `find_key(&EnvKeyId) -> Result<Option<(EnvKey, [u8; 32])>>`, `set_suspended(&EnvKeyId, bool)`, `revoke_key(&EnvKeyId)`
  - Key mutations notify `Keys`; environment mutations notify `Environments`.
- Validation in `upsert_environment` returns `StoreError::Validation` for:
  - an unknown model (`field: "models[i]"`);
  - two models whose providers share an `ApiFormat` but are different providers (`field: "models"`, message names both providers).

- [x] **Step 1: Write the failing tests:**

```rust
#[tokio::test] async fn upsert_and_read_environment() { /* create anthropic provider + 2 models, upsert data-team, get → same spec */ }
#[tokio::test] async fn two_providers_same_format_rejected() {
    // anthropic-a and anthropic-b (both Anthropic) with one model each, both in one env
    let err = store.upsert_environment(spec("data-team", &["m-a", "m-b"])).await.unwrap_err();
    assert!(matches!(err, StoreError::Validation(ref f) if f[0].field == "models" && f[0].message.contains("anthropic-a") && f[0].message.contains("anthropic-b")));
}
#[tokio::test] async fn key_lifecycle() {
    let (key, token) = store.create_key(&env, "alice@example.com", "ci", None).await.unwrap();
    assert!(token.starts_with("sek_"));
    store.set_suspended(&key.id, true).await.unwrap();
    assert_eq!(found_state(&store, &key.id).await, KeyState::Suspended);
    store.set_suspended(&key.id, false).await.unwrap();
    store.revoke_key(&key.id).await.unwrap();
    assert_eq!(found_state(&store, &key.id).await, KeyState::Revoked);
    assert!(store.set_suspended(&key.id, false).await.is_err()); // revoked is final
}
#[tokio::test] async fn token_secret_not_stored() { /* select secret_sha256 = sha256(secret); no column contains the token */ }
#[tokio::test] async fn delete_model_in_use_is_refused() { /* model listed by data-team → delete_model → InUse("environments: data-team") */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-store --test environments_keys` — Expected: FAIL.
- [x] **Step 3: Implement.** Make resuming or suspending a revoked key return `StoreError::Conflict("revoked")`.
- [x] **Step 4: Run** the same command — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-store` — `feat(store): environments and environment keys`.

### Task 5: Budgets and spend accounting

**Files:**
- Create: `crates/sekisho-store/src/budgets.rs`, `tests/budgets.rs`

**Interfaces:**
- Consumes: Task 1 `BudgetWindow`, `MicroUsd`.
- Produces:
  - `BudgetScope { Person { person: String, environment: Option<EnvName> }, Environment(EnvName), Key(EnvKeyId) }`
  - `NewBudget { name: String, scope: BudgetScope, limit: MicroUsd, window: BudgetWindow }`
  - `Budget { id: Uuid, name, scope, limit, window, created_at }`
  - `create_budget`, `list_budgets()`, `delete_budget(Uuid)`
  - `applicable_budgets(env: &EnvName, key: &EnvKeyId, person: &str) -> Result<Vec<Budget>>`: environment budgets for `env`, key budgets for `key`, person budgets for `person` with `environment` equal to `env` or `None`
  - `Charged { budget: Uuid, before: MicroUsd, after: MicroUsd }`, deriving `Clone, Debug, PartialEq, Eq`
  - `charge(&[Uuid], amount: MicroUsd, now: OffsetDateTime) -> Result<Vec<Charged>>`: one atomic `INSERT … ON CONFLICT DO UPDATE SET spent = spent + $amount … RETURNING spent_micro_usd` per budget and current window. `after` is the returned total and `before` is `after - amount`, so no second read is needed. Because each update is atomic, for any threshold `t` exactly one charge sees `before < t <= after`. Plan 6 uses this to send budget alerts (design 9.6); plan 1's callers ignore the value.
  - `BudgetStatus { budget: Budget, spent: MicroUsd, resets_at: OffsetDateTime }` with `exhausted() -> bool` (`spent >= limit`)
  - `status(&[Budget], now) -> Result<Vec<BudgetStatus>>`

- [x] **Step 1: Write the failing tests:**

```rust
#[tokio::test] async fn applicable_budgets_by_scope() { /* env, key, person-in-env, person-global, person-other-env → first four apply */ }
#[tokio::test] async fn charge_and_exhaust() {
    let b = budget(&store, BudgetScope::Environment(env.clone()), "0.01", WindowKind::Month).await;
    for _ in 0..3 { store.charge(&[b.id], MicroUsd(4500), now).await.unwrap(); }
    let s = &store.status(&[b.clone()], now).await.unwrap()[0];
    assert_eq!(s.spent, MicroUsd(13500)); assert!(s.exhausted());
    assert_eq!(s.resets_at, datetime!(2026-12-01 0:00 UTC)); // now = 2026-11-08, calendar month
    let c = store.charge(&[b.id], MicroUsd(500), now).await.unwrap();
    assert_eq!(c, vec![Charged { budget: b.id, before: MicroUsd(13500), after: MicroUsd(14000) }]);
}
#[tokio::test] async fn concurrent_charges_are_not_lost() {
    let tasks: Vec<_> = (0..50).map(|_| { let s = store.clone(); let id = b.id; tokio::spawn(async move { s.charge(&[id], MicroUsd(100), now).await }) }).collect();
    for t in tasks { t.await.unwrap().unwrap(); }
    assert_eq!(store.status(&[b], now).await.unwrap()[0].spent, MicroUsd(5000));
}
#[tokio::test] async fn threshold_crossed_exactly_once() {
    // 50 concurrent charges of 100: exactly one sees spend pass 3200, standing in for any alert threshold
    let tasks: Vec<_> = (0..50).map(|_| { let s = store.clone(); let id = b.id; tokio::spawn(async move { s.charge(&[id], MicroUsd(100), now).await }) }).collect();
    let mut crossed = 0;
    for t in tasks { for c in t.await.unwrap().unwrap() { if c.before < MicroUsd(3200) && c.after >= MicroUsd(3200) { crossed += 1; } } }
    assert_eq!(crossed, 1);
}
#[tokio::test] async fn spend_resets_in_new_window() { /* charge in Nov, status at 2026-12-01 00:00 UTC → spent 0 */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-store --test budgets` — Expected: FAIL.
- [x] **Step 3: Implement.** The window start is computed in Rust with `BudgetWindow::current`, then stored as `window_start`.
- [x] **Step 4: Run** the same command — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-store` — `feat(store): budgets and spend accounting`.

### Task 6: Render agentgateway configuration

**Files:**
- Create: `crates/sekisho-gateway/{Cargo.toml,schema/agentgateway-v1.7.0.config.schema.json}`, `src/{lib,snapshot,render}.rs`, `tests/render.rs`, `tests/golden/basic.yaml`

**Interfaces:**
- Consumes: Tasks 3–4 store reads, `SecretBox`.
- Produces:
  - `HookTargets { authz_http: String, grpc: String }` (`host:port` as agentgateway reaches Sekisho). *As built (final review, 2026-11-10):* also `charge_secret: String`, hidden from `Debug`.
  - `RenderOptions { fail_open_authz: bool, fail_open_ratelimit: bool, fail_open_extproc: bool, bare_route: bool }` (`Default` = all `false`). `bare_route` adds a hook-free `/bare/openai` route for the first environment, used only by the e2e latency test
  - `validate(yaml: &str) -> Result<(), Vec<String>>`: checks the YAML against the vendored schema; returns the error messages
  - `ModelRoute { format: ApiFormat, provider: ProviderName, kind: ProviderKind, base_url: Option<String>, api_key: String, models: Vec<ModelName> }`
  - `EnvRoutes { env: EnvName, routes: Vec<ModelRoute> }`
  - `PricedModel { provider: ProviderName, kind: ProviderKind, model: ModelName, input: MicroUsd, output: MicroUsd }`
  - `GatewaySnapshot { environments: Vec<EnvRoutes>, priced_models: Vec<PricedModel>, hooks: HookTargets }`
  - `build_snapshot(&Store, &SecretBox, &HookTargets) -> Result<GatewaySnapshot>`
  - `render(&GatewaySnapshot, &RenderOptions) -> String` (YAML)
- Rendering rules:
  - One bind on port 3000 with listener `sekisho`.
  - Per environment and format, one route named `<env>-<format>` with `pathPrefix: /env/<env>/<format>`.
  - Policies on each route:
    - `extAuthz` (HTTP, `host: <authz_http>`, `includeRequestHeaders: [authorization]`, `failureMode: deny`, `protocol.http.metadata: {key: 'response.headers["x-sekisho-key"]'}`);
    - `remoteRateLimit` (`host: <grpc>`, `domain: sekisho`, `failureMode: failClosed`, one descriptor `type: tokens`, entries `env = '"<env>"'` and `key = extauthz.key`, `cost: int(llm.cost.total * 1000000.0)`);
    - *As built (final review, 2026-11-10):* `extAuthz` also gets `protocol.http.addRequestHeaders: {x-sekisho-env: '"<env>"'}`, so each route names its environment to the hook from the configuration (agentgateway sets it, overwriting any client copy); the hook no longer reads the request path, which agentgateway may match after normalising. The descriptor gets a third entry `secret = '"<charge secret>"'`, so the rate-limit service, which listens unauthenticated, charges only for agentgateway's rendered configuration;
    - *As built (Task 12 finding):* the descriptor first read `credential = request.headers["authorization"]`, but agentgateway v1.7.0 evaluates descriptor entries in `check_llm`, after `backendAuth` has replaced `Authorization` with the provider key, so no spend was recorded. The key id Sekisho's `extAuthz` hook verified is exposed through `extAuthz` metadata instead.;
    - `extProc` (`host: <grpc>`, `failureMode: failClosed`, `requestBodyMode: none`, `responseBodyMode: fullDuplexStreamed`);
    - `urlRewrite.path.prefix: /`.
  - One `ai` backend per route:
    - `anthropic`, `openAI` or `gemini` provider for those kinds; `custom` with `providerOverride: <provider name>` and `formats: [{type: completions}]` plus `hostOverride` from `base_url` for `OpenAiCompatible`;
    - backend `backendAuth.key` set to the provider API key;
    - backend `authorization.rules: [{require: 'llm.requestModel in [...]'}]`.
  - `config.modelCatalog` gets one inline entry per priced model, under its provider name (`custom`) or kind key. Rates are USD strings (micro-USD ÷ 1e6).
  - Client credentials are stripped before the backend, so the upstream request
    carries only the provider key. Render whatever agentgateway v1.7.0 needs
    for this (for example `requestHeaderModifier.remove` for `x-api-key` and
    `api-key`). Task 12's `sekisho_token_never_reaches_provider` is the gate.
  - Fail-open options switch `failureMode` to `allow` (extAuthz) or `failOpen`
    (rate limit and ext_proc).
  - *As built (final review, 2026-11-10):* a key reaches only its provider's model endpoints. Each route match has `method: POST` (agentgateway sends the client's method upstream; a GET reached the mock). Each backend gets `policies.ai.routes` for its format: Anthropic `/v1/messages: messages` and `/v1/messages/count_tokens: anthropicTokenCount`; OpenAI `/v1/chat/completions: completions` and `/v1/responses: responses`; Gemini `:generateContent` and `:streamGenerateContent: generateContent`, `:countTokens: geminiCountTokens`. Without them agentgateway v1.7.0 handles every request as an OpenAI chat completion, so an Anthropic request was answered in OpenAI format. A built-in kind whose `base_url` has no path gets `pathPrefix` `/v1` (Anthropic, OpenAI) or `/` (Gemini): with `hostOverride` and no prefix, v1.7.0 forwards the client's own path (`POST /v1/files` reached the mock with the Anthropic provider key). Task 12's `built_in_providers_get_their_key_on_their_model_endpoint` and `only_model_calls_reach_the_provider` are the gates.
  - Output is deterministic: sorted by environment, then format.

- [x] **Step 1: Write the failing tests:**

```rust
#[test] fn basic_matches_golden_and_schema() {
    let yaml = render(&fixtures::basic(), &RenderOptions::default()); // data-team: OpenAiCompatible "mock" provider, model mock-model priced 3/15 USD per 1M
    assert_eq!(yaml, include_str!("golden/basic.yaml"));
    assert_eq!(validate(&yaml), Ok(())); // jsonschema Draft 2020-12 over schema/agentgateway-v1.7.0.config.schema.json
}
#[test] fn hooks_fail_closed_by_default() {
    let y = render(&fixtures::basic(), &RenderOptions::default());
    assert!(y.contains("failureMode: deny") && y.matches("failureMode: failClosed").count() == 2);
}
#[test] fn fail_open_option_switches_modes() {
    let y = render(&fixtures::basic(), &RenderOptions { fail_open_authz: true, ..Default::default() });
    assert!(y.contains("failureMode: allow") && !y.contains("failureMode: deny"));
}
#[test] fn env_without_models_renders_no_routes() {
    let y = render(&fixtures::with_empty_env(), &RenderOptions::default());
    assert!(!y.contains("/env/empty/")); assert_eq!(validate(&y), Ok(()));
}
#[test] fn mutation_is_rejected_by_schema() { // proves the schema check bites
    let y = render(&fixtures::basic(), &RenderOptions::default()).replace("failureMode: deny", "failureMode: maybe");
    assert!(validate(&y).is_err());
}
```

- [x] **Step 2: Run** `cargo test -p sekisho-gateway --test render` — Expected: FAIL.
- [x] **Step 3: Implement** `render` by building `serde_json::Value` and serialising to YAML with `serde_yaml_ng`. Vendor the schema from agentgateway's `schema/config.json` at tag `v1.7.0`. Write the golden file from the first green run, then review it by hand against the spike's config.
- [x] **Step 4: Run** the same command — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-gateway` — `feat(gateway): render agentgateway config`.

### Task 7: Admin API and config versioning

**Files:**
- Create: `crates/sekisho-server/{Cargo.toml}`, `src/{main,config,admin_auth,app}.rs`, `src/api/{mod,providers,models,environments,keys,budgets,gateway}.rs`, `crates/sekisho-store/src/gateway_config.rs`, `crates/sekisho-server/tests/api.rs`

**Interfaces:**
- Consumes: Tasks 3–6 (`build_snapshot`, `render`, `validate`, `RenderOptions`).
- Produces:
  - `ServerConfig::from_env()` reading:
    - `SEKISHO_DATABASE_URL`, `SEKISHO_ENCRYPTION_KEY`, `SEKISHO_BOOTSTRAP_TOKEN`, `SEKISHO_GATEWAY_TOKEN`
    - `SEKISHO_LISTEN` (default `0.0.0.0:8080`), `SEKISHO_HOOKS_HTTP_LISTEN` (`0.0.0.0:9080`), `SEKISHO_HOOKS_GRPC_LISTEN` (`0.0.0.0:9081`)
    - `SEKISHO_HOOKS_HTTP_TARGET`, `SEKISHO_HOOKS_GRPC_TARGET` (`host:port` for agentgateway)
    - `SEKISHO_HOOKS_FAIL_OPEN` (comma list of `authz`, `ratelimit`, `extproc`; default empty) and `SEKISHO_E2E_BARE_ROUTE` (`1` sets `RenderOptions::bare_route`), both mapped into `RenderOptions`
    - *As built (after plan 1, 2026-11-10):* M6: the bare route serves a provider with its key and no checks, so `SEKISHO_E2E_BARE_ROUTE=1` needs a build with `sekisho-server`'s `e2e` feature and otherwise stops start-up with an explanation; with it, a warning is logged. The Dockerfile takes `ARG SEKISHO_FEATURES` (empty for releases) and the e2e Compose file builds with `sekisho-server/e2e`.
    - A missing required value fails start-up with the variable's name.
  - Publishing a config: render, then `sekisho_gateway::validate`. Only a valid YAML is saved as a new version. On failure, keep the previous version and log the errors.
  - `app::router(AppState) -> axum::Router`. Admin routes require `Authorization: Bearer <SEKISHO_BOOTSTRAP_TOKEN>`:
    - `POST|GET /api/v1/providers`, `DELETE /api/v1/providers/{name}` (the API key is write-only). *As built (final review, 2026-11-10):* `PATCH /api/v1/providers/{name}` with `api_key` and/or `base_url` (`null` removes the override) rotates the key in place; unknown fields, such as `kind`, are a 400.
    - `POST|GET /api/v1/models`, `DELETE /api/v1/models/{name}`
    - `PUT|GET|DELETE /api/v1/environments/{name}`, `GET /api/v1/environments`
    - `POST|GET /api/v1/environments/{name}/keys` (POST returns `{id, token}` once), `POST /api/v1/keys/{id}/{suspend|resume|revoke}`
    - `POST|GET /api/v1/budgets`, `DELETE /api/v1/budgets/{id}`, `GET /api/v1/budgets/{id}/status`
  - `GET /internal/gateway/config?after=<version>` requires `Bearer <SEKISHO_GATEWAY_TOKEN>`. It answers `200 {version, yaml}` when newer, otherwise long-polls up to 30 s, then `204`.
  - *As built (after plan 1, 2026-11-10):* M8: it answers with the newest version whenever that is not `after`, so an agent whose version is ahead of a re-created database gets the newest at once instead of waiting forever.
  - `Store::save_gateway_config(yaml) -> Result<i64>` inserts a new version only when the SHA-256 differs. `Store::gateway_config_after(i64) -> Result<Option<(i64, String)>>`.
  - *As built (final review, 2026-11-10):* both take the `SecretBox`: versions are stored sealed, compared by decrypting the latest (no plaintext digest), and only the newest 10 are kept (`KEEP_VERSIONS`). *Since 2027-01-01 only the newest is (D402, issue #65).*
  - *Deferred (M2, 2026-11-10):* with several replicas, one that rendered from older data can save over a newer version until the next change or republish. Plan 1 runs one replica, so the fix (conditional saves: `save_gateway_config(.., based_on)` refused when another version was saved since) waits for plan 8; a tested patch is in the plan 1 log folder as `m2-conditional-config-save.patch`. *Fixed 2027-01-01 (issue #61, D400), not with that patch: it missed a change undone during a build and saved into an emptied table.*
  - The server re-renders on `Providers | Models | Environments` notifications (not on `Keys | Budgets`).
  - *As built (final review, 2026-11-10):* it also re-renders every 30 s (`Settings::republish`) and retries a failed publish after 1 s, so a change whose notification was lost (listener reconnecting) or whose publish failed still goes out. `HookTargets::charge_secret` is the hex SHA-256 of `"sekisho charge secret
"` + `SEKISHO_GATEWAY_TOKEN`, so it needs no new setting.
  - Errors are JSON `{error: <snake_case>, message, fields?}` with these statuses: Validation 422, Conflict 409, InUse 409, NotFound 404, auth 401.

- [x] **Step 1: Write the failing tests** (in-process router against a testcontainers store):

```rust
#[tokio::test] async fn admin_routes_need_bootstrap_token() { /* GET /api/v1/environments without/with wrong token → 401 {"error":"unauthorized"} */ }
#[tokio::test] async fn provider_key_never_returned() { /* POST provider, GET list → no "api_key" field anywhere in body */ }
#[tokio::test] async fn validation_errors_are_422_with_fields() { /* PUT env with unknown model → 422, fields[0].field == "models[0]" */ }
#[tokio::test] async fn key_token_shown_once() { /* POST key → token; GET keys → no token field */ }
#[tokio::test] async fn config_version_bumps_on_env_change_only() {
    let v1 = latest_version(&app).await;
    put_env(&app, "data-team").await; assert!(latest_version(&app).await > v1);
    let v2 = latest_version(&app).await;
    create_key(&app, "data-team").await; assert_eq!(latest_version(&app).await, v2);
}
#[tokio::test] async fn long_poll_returns_204_when_unchanged() { /* after=<latest>, server timeout overridden to 1 s in test → 204 */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-server --test api` — Expected: FAIL.
- [x] **Step 3: Implement.** `main.rs` uses clap subcommands `serve`, `migrate`, `gateway-agent` (the last is stubbed until Task 11). Make the long-poll timeout a field of `AppState` so tests can shorten it.
- [x] **Step 4: Run** the same command — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-server crates/sekisho-store` — `feat(server): admin API and gateway config versions`.

**Admin API JSON, as built (design 9.2: plan 1 defines it; all (our call)).**
Fields are snake_case and named like the store's validation fields, so a 422's
`fields[].field` matches the request. Money is an exact USD decimal string
(`"0.01"`; prices per 1,000,000 tokens). Times are RFC 3339 (UTC, `Z`).
Unknown request fields are refused (400 `bad_request`).
- Provider in: `{name, kind: anthropic|openai|gemini|openai_compatible, base_url?, api_key}`;
  out: `{id, name, kind, base_url, created_at}` (never the key).
- Model in: `{name, provider, input_price?, output_price?}`; out adds `id, provider_kind`.
- Environment PUT `/environments/{name}`: `{api_version?: "sekisho/v1alpha1", name?
  (must match the path), description, notice, access_groups, models}`; a GET answer
  can be sent back as is (`id`, `created_at`, `updated_at` are ignored). Out:
  `{api_version, id, name, description, notice, access_groups, models, created_at, updated_at}`.
- Key in: `{owner, name, expires_at?}`; out: `{id, environment, owner, name, state:
  active|suspended|expired|revoked, suspended, expires_at, revoked_at, created_at}`;
  the create answer adds `token`, shown once. Actions answer 204.
- Budget in: `{name, scope: person|environment|key, person?, environment?, key?, limit,
  window: day|week|month, calendar (default true)}`; out: the same with `id, created_at`.
  Status: `{budget, spent, resets_at, exhausted}`.
- Errors: `{error: unauthorized|not_found|bad_request|validation|conflict|in_use|internal,
  message, fields?}`. A path name that can't be valid is 404; store and database
  failures are 500 with details only in the server log.

### Task 8: Auth cache shared across replicas

**Files:**
- Create: `crates/sekisho-hooks/{Cargo.toml}`, `src/{lib,cache}.rs`, `tests/cache.rs`

**Interfaces:**
- Consumes: Task 4 keys, `Store::listen`.
- Produces:
  - `AuthCache::load(&Store) -> Result<Arc<AuthCache>>`; `AuthCache::spawn_refresh(self: &Arc<Self>, Store)`, which reloads keys and environments on `Keys | Environments` notifications and also every 30 s as a safety net.
  - `AuthCache::key(&self, &EnvKeyId) -> Option<CachedKey>`, where `CachedKey { id, environment: EnvName, owner: String, secret_sha256: [u8; 32], expires_at, suspended, revoked: bool }`.
  - `AuthCache::environment_exists(&EnvName) -> bool`.

- [x] **Step 1: Write the failing test:**

```rust
#[tokio::test] async fn revocation_reaches_other_replica_within_one_second() {
    let (store, _) = common::store().await;
    let (key, _) = store.create_key(&env, "alice@example.com", "ci", None).await.unwrap();
    let a = AuthCache::load(&store).await.unwrap(); a.spawn_refresh(store.clone());
    let b = AuthCache::load(&store).await.unwrap(); b.spawn_refresh(store.clone());
    store.revoke_key(&key.id).await.unwrap();
    let start = Instant::now();
    while !(a.key(&key.id).unwrap().revoked && b.key(&key.id).unwrap().revoked) { assert!(start.elapsed() < Duration::from_secs(1)); sleep(Duration::from_millis(20)).await; }
}
```

- [x] **Step 2: Run** `cargo test -p sekisho-hooks --test cache` — Expected: FAIL.
- [x] **Step 3: Implement** with an `RwLock<HashMap>` that is swapped as a whole on reload.
- [x] **Step 4: Run** the same command — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-hooks` — `feat(hooks): auth cache with cross-replica refresh`.

### Task 9: `extAuthz` HTTP hook

**Files:**
- Create: `crates/sekisho-hooks/src/authz.rs`, `tests/authz.rs`

**Interfaces:**
- Consumes: Task 8 `AuthCache`, Task 5 `applicable_budgets` and `status`.
- Produces:
  - `authz::router(HooksState) -> axum::Router`, which answers any method on any path, where `HooksState { cache: Arc<AuthCache>, store: Store, clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync> }`.
  - The environment comes from the forwarded path's `/env/<env>/…` prefix. *As built (final review, 2026-11-10):* it comes only from exactly one `x-sekisho-env` header, which each route adds to the hook request (Task 6); the path is not used, because agentgateway may match a route on a normalised path but forward the original one. Each route names its environment to the hook.
  - Responses:

    | Status | When | Body or headers |
    |---|---|---|
    | 200 | allowed | headers `x-sekisho-key: <id>`, `x-sekisho-person: <owner>`, `x-sekisho-env: <env>` |
    | 401 | missing or unparsable credential | `{"error":"unauthorized"}` |
    | 403 | unknown key, wrong secret, a key for another environment, or a suspended, expired or revoked key | `{"error":"forbidden","reason":"<revoked\|expired\|suspended\|wrong_environment\|unknown_key>"}` |
    | 429 | any applicable budget exhausted | `{"error":"budget_exhausted","budget":"<name>","resets_at":"<RFC 3339>","message":"Budget '<name>' is used up until <resets_at>."}` |

- [x] **Step 1: Write the failing tests:**

```rust
#[tokio::test] async fn authz_allows_active_key() { /* POST /env/data-team/openai/v1/chat/completions with Bearer token → 200 + x-sekisho-key */ }
#[tokio::test] async fn authz_rejects_malformed_and_foreign_credentials() {
    for (hdr, status) in [(None, 401), (Some("Basic abc"), 401), (Some("Bearer garbage"), 401),
                          (Some(other_env_token.as_str()), 403), (Some(expiring_now_token.as_str()), 403)] {
        let r = call(&app, "/env/data-team/openai/v1/chat/completions", hdr).await;
        assert_eq!(r.status, status, "{hdr:?}"); assert!(r.json["error"].is_string());
    }
}
#[tokio::test] async fn budget_exhausted_is_429_with_message() {
    // environment budget $0.01, pre-charged 13500 micro-USD
    let r = call(&app, path, Some(&token)).await;
    assert_eq!(r.status, 429);
    assert_eq!(r.json["error"], "budget_exhausted");
    assert!(r.json["message"].as_str().unwrap().contains("until 2026-12-01T00:00:00Z"));
}
#[tokio::test] async fn revoked_key_is_403_reason_revoked() { /* revoke → wait for cache → 403 reason "revoked" */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-hooks --test authz` — Expected: FAIL.
- [x] **Step 3: Implement.** Budget status is read from PostgreSQL per request (one indexed query). Keep it behind a function so plan 6 can cache it if the Task 12 latency target fails.
- [x] **Step 4: Run** the same command — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-hooks` — `feat(hooks): extAuthz key, environment and budget checks`.

### Task 10: Rate-limit charging and stream guard (gRPC)

**Files:**
- Create: `crates/sekisho-proto/{Cargo.toml,build.rs,src/lib.rs,proto/…}`, `crates/sekisho-hooks/src/{ratelimit,extproc}.rs`, `tests/{ratelimit,extproc}.rs`

**Interfaces:**
- Consumes: Task 8 cache, Task 5 `charge`, the protos vendored from agentgateway `v1.7.0` `crates/protos/proto/` (`rls.proto`, `ext_proc.proto`, `shared_envoy.proto`, `google/protobuf/*`).
- Produces:
  - `sekisho_proto::{ratelimit, ext_proc, common}` modules generated by `tonic-build` (server stubs only).
  - `ratelimit::Charger { cache, store, clock }` implements `RateLimitService`:
    - It reads descriptor entries `env` and `key` (the key id from `extauthz.key`; see Task 6's as-built note).
    - *As built (final review, 2026-11-10):* `Charger` also holds `charge_secret_sha256` and records nothing unless the descriptor's `secret` entry matches it (constant-time): its port is reachable without authentication, so a bare key id would let anyone drain budgets.
    - `hits_addend` (descriptor value, else request value) is micro-USD.
    - For cost > 0 it resolves the key and calls `charge(applicable_budgets)`. It ignores the returned `Charged` totals; plan 6 sends budget alerts from them.
    - It always answers `OK`: refusals happen in `extAuthz`, so clients get a message.
    - *As built (after plan 1, 2026-11-10):* M9: a database error while recording spend is retried twice (after 100 ms, then 400 ms): reading the budgets, then each budget's charge on its own, because `charge` commits budget by budget and retrying several at once would charge the committed ones again.
  - `extproc::StreamGuard { cache }` implements `ExternalProcessor`:
    - It reads the bearer key from `request_headers`.
    - It echoes every body chunk as a `streamed_response` mutation.
    - Once the key is revoked, suspended or expired, it sends `ImmediateResponse` 403 with body `{"error":"forbidden","reason":"revoked"}` and ends the stream.
    - It answers trailers with `TrailersResponse`.

- [x] **Step 1: Write the failing tests** (tonic in-process server plus a client from the same stubs):

```rust
#[tokio::test] async fn charge_records_exact_cost() {
    let resp = rls.should_rate_limit(req("data-team", &token, 4500)).await.unwrap().into_inner();
    assert_eq!(resp.overall_code, Code::Ok as i32);
    assert_eq!(store.status(&budgets, now).await.unwrap()[0].spent, MicroUsd(4500));
}
#[tokio::test] async fn precheck_with_zero_cost_charges_nothing() { /* hits_addend 0 → OK, spent unchanged */ }
#[tokio::test] async fn stream_cut_after_revocation() {
    let (tx, out) = open_stream(&guard, &token).await; // sends request_headers
    send_body_chunk(&tx, b"data: a\n\n").await; assert_eq!(next(&out).await.body(), b"data: a\n\n");
    store.revoke_key(&key.id).await.unwrap(); wait_cache_revoked(&cache, &key.id).await;
    send_body_chunk(&tx, b"data: b\n\n").await;
    assert_eq!(next(&out).await.immediate_status(), 403);
}
```

- [x] **Step 2: Run** `cargo test -p sekisho-hooks --test ratelimit --test extproc` — Expected: FAIL.
- [x] **Step 3: Implement.** `serve` binds both services on `SEKISHO_HOOKS_GRPC_LISTEN`, and the authz router on `SEKISHO_HOOKS_HTTP_LISTEN`.
- [x] **Step 4: Run** the same command — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-proto crates/sekisho-hooks crates/sekisho-server` — `feat(hooks): spend charging and stream guard`.

### Task 11: Gateway agent

**Files:**
- Create: `crates/sekisho-gateway/src/agent.rs`, `tests/agent.rs`
- Modify: `crates/sekisho-server/src/main.rs` (wire the `gateway-agent` subcommand)

**Interfaces:**
- Consumes: Task 7 `/internal/gateway/config`.
- Produces:
  - `AgentConfig { server_url: Url, gateway_token: String, config_path: PathBuf, retry: Duration }`
  - `run_agent(AgentConfig) -> Result<()>`: loops on long-poll with `after=<last version>`
  - `write_atomic(path: &Path, contents: &str) -> io::Result<()>`: writes a temp file in the same directory, fsyncs it, renames it over the target, and sets mode 0600 on Unix
  - The agent keeps the last good file whenever the server is unreachable, answers non-2xx, or sends YAML that doesn't parse
  - CLI: `sekisho gateway-agent --server <url> --config-path <path>`, with the token in `SEKISHO_GATEWAY_TOKEN`
  - *As built (after plan 1, 2026-11-10):* M8: an "unchanged" answer that comes back sooner than `retry` waits out the rest, so a server that answers at once can't make the agent spin.

- [x] **Step 1: Write the failing tests** (a fake server built with axum in the test):

```rust
#[tokio::test] async fn writes_new_versions() { /* fake returns v1 then v2 → file content == v2 within 2 s */ }
#[tokio::test] async fn keeps_last_good_on_server_error_and_bad_yaml() { /* v1 written; fake then returns 500, then 200 with "::not yaml" → file still v1 */ }
#[test] fn write_atomic_replaces_whole_file() { /* existing longer file replaced by shorter content, no leftovers, no temp files remain */ }
```

- [x] **Step 2: Run** `cargo test -p sekisho-gateway --test agent` — Expected: FAIL.
- [x] **Step 3: Implement.** Back off on errors with `retry` (1 s default), and log each version applied.
- [x] **Step 4: Run** the same command — Expected: PASS.
- [x] **Step 5: Commit** `crates/sekisho-gateway crates/sekisho-server` — `feat(gateway): gateway agent`.

### Task 12: End-to-end acceptance against agentgateway v1.7.0

**Files:**
- Create: `crates/sekisho-testkit/{Cargo.toml,src/main.rs}`, `Dockerfile`, `e2e/docker-compose.yml`, `crates/sekisho-e2e/{Cargo.toml,tests/e2e.rs}`

**Interfaces:**
- Consumes: everything above.
- Produces:
  - `sekisho-mock-model`: an OpenAI-compatible `POST /v1/chat/completions`.
    - It streams one chunk per second (`x-mock-chunks`, default 20) and ends with usage (`prompt_tokens: 1000`, `completion_tokens: <chunks>`).
    - It answers non-streaming requests with the same usage.
    - `TCP_NODELAY` is on, avoiding the spike's 40 ms artefact.
    - `GET /_last_headers` returns the headers of the last model request it received, for the credential-leak test.
  - `Dockerfile`: a multi-stage build producing `sekisho` and `sekisho-mock-model`.
  - `e2e/docker-compose.yml` services:
    - `postgres:18`;
    - `sekisho serve`, with hook targets `sekisho:9080` and `sekisho:9081`;
    - `gateway-agent`, sharing volume `agwcfg` with agentgateway;
    - `cr.agentgateway.dev/agentgateway:v1.7.0`, run with `-f /config/config.yaml`, `SESSION_KEY` set and port 3000 published;
    - `mock-model`.
  - The tests seed data through the admin API: provider `mock` (`OpenAiCompatible`, `base_url: mock-model:8000`), model `mock-model` priced 3 and 15 USD per 1M tokens, environment `data-team`.

- [x] **Step 1: Write the failing tests** (`#[ignore]`; run with the stack up):

```rust
#[tokio::test] #[ignore] async fn new_environment_live_under_5s() { /* PUT ml-team; poll POST /env/ml-team/openai/... until 200; assert elapsed < 5 s */ }
#[tokio::test] #[ignore] async fn revoke_cuts_running_stream_under_2s() { /* start 15-chunk stream; after 3 chunks revoke; assert no chunk arrives > 2 s after revoke and stream ends without [DONE]; next request → 403 reason revoked */ }
#[tokio::test] #[ignore] async fn budget_refuses_next_request_with_message() { /* env budget $0.01; 100-chunk requests cost $0.0045 each; 4th request → 429 budget_exhausted with message */ }
#[tokio::test] #[ignore] async fn spend_equals_catalog_price() { /* one request (1000 in, 100 out) → budget status spent == 4500 micro-USD */ }
#[tokio::test] #[ignore] async fn hooks_add_under_5ms_median() { /* 40 requests each to /bare/openai (SEKISHO_E2E_BARE_ROUTE=1) and /env/data-team/openai; median difference < 5 ms */ }
#[tokio::test] #[ignore] async fn sekisho_token_never_reaches_provider() {
    // send with both `Authorization: Bearer <sek_ token>` and `x-api-key: <sek_ token>`, as Claude Code does
    let h = mock_last_headers().await;
    assert!(h.values().all(|v| !v.contains("sek_")), "{h:?}");
    assert!(h.values().any(|v| v.contains(MOCK_PROVIDER_KEY)));
}
#[tokio::test] #[ignore] async fn unrelated_config_change_keeps_stream() { /* stream on data-team while PUT ml-team twice → all chunks + [DONE] */ }
#[tokio::test] #[ignore] async fn sekisho_down_requests_refused() { /* docker compose stop sekisho; request → status != 200 (agentgateway fails closed); start sekisho again */ }
```

- [x] **Step 2: Run:**

```bash
docker compose -f e2e/docker-compose.yml up -d --build
```
```bash
cargo test -p sekisho-e2e -- --ignored --test-threads=1
```

Expected: FAIL on the first missing piece.
- [x] **Step 3: Implement** the testkit, Dockerfile, Compose file and the bare-route test switch (render only, behind `SEKISHO_E2E_BARE_ROUTE`).
- [x] **Step 4: Run** both commands again — Expected: all eight PASS. Then run `docker compose -f e2e/docker-compose.yml down -v`.
- [x] **Step 5: Commit** `crates/sekisho-testkit crates/sekisho-e2e Dockerfile e2e` — `test(e2e): acceptance against agentgateway v1.7.0`.

## Independent review 2 (2026-11-11)

A second fresh reviewer (Opus, read-only) reviewed `fa72893..12339a4`,
weighted to the code the first review never saw (`f8aaf61` and M1, M6, M8,
M9, M10), and checked every finding at `HEAD` (`99e334b`). No Critical by
its grading, three Important:
- **Spend charging waited inside agentgateway's 10 s call**, so a slow or
  restarting database lost charges silently. Fixed: the rate-limit hook
  answers at once and charges on its own task. Test:
  `the_answer_never_waits_for_the_database`.
- **A stream ended early is charged nothing** (confirmed by e2e probes: a
  stream dropped by the client, cut by revocation, or a Bedrock stream
  dropped partway records $0). Re-graded Critical by effect: a budget
  bypass. Awaiting the owner's choice of remedy.
- **Admin price overrides are skipped when the provider reports a dated
  model name** that agentgateway's catalog knows. Awaiting the owner's
  choice.

Minors and rulings are in the ledger (`Review 2:` lines).

