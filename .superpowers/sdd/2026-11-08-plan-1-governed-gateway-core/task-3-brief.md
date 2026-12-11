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
  - Models:
    - `NewModel { name: ModelName, provider: ProviderName, input_price: Option<MicroUsd>, output_price: Option<MicroUsd> }` (prices are micro-USD per 1M tokens; `None` means agentgateway's catalog)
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

- [ ] **Step 1: Write the failing tests** (`tests/common/mod.rs` starts `postgres:18` with testcontainers `GenericImage`, returns a migrated `Store` and a test `SecretBox`):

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

- [ ] **Step 2: Run** `cargo test -p sekisho-store --test providers_models` — Expected: FAIL.
- [ ] **Step 3: Implement** the store, migration and repositories with sqlx runtime queries (no compile-time `DATABASE_URL` needed). `listen()` uses `PgListener` on `sekisho_changes`.
- [ ] **Step 4: Run** the same command — Expected: PASS (Docker required).
- [ ] **Step 5: Commit** `crates/sekisho-store` — `feat(store): postgres store, providers and models`.

