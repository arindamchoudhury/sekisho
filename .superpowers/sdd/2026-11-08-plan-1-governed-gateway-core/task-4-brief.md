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

- [ ] **Step 1: Write the failing tests:**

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

- [ ] **Step 2: Run** `cargo test -p sekisho-store --test environments_keys` — Expected: FAIL.
- [ ] **Step 3: Implement.** Make resuming or suspending a revoked key return `StoreError::Conflict("revoked")`.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-store` — `feat(store): environments and environment keys`.

