### Task 8: Auth cache shared across replicas

**Files:**
- Create: `crates/sekisho-hooks/{Cargo.toml}`, `src/{lib,cache}.rs`, `tests/cache.rs`

**Interfaces:**
- Consumes: Task 4 keys, `Store::listen`.
- Produces:
  - `AuthCache::load(&Store) -> Result<Arc<AuthCache>>`; `AuthCache::spawn_refresh(self: &Arc<Self>, Store)`, which reloads keys and environments on `Keys | Environments` notifications and also every 30 s as a safety net.
  - `AuthCache::key(&self, &EnvKeyId) -> Option<CachedKey>`, where `CachedKey { id, environment: EnvName, owner: String, secret_sha256: [u8; 32], expires_at, suspended, revoked: bool }`.
  - `AuthCache::environment_exists(&EnvName) -> bool`.

- [ ] **Step 1: Write the failing test:**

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

- [ ] **Step 2: Run** `cargo test -p sekisho-hooks --test cache` — Expected: FAIL.
- [ ] **Step 3: Implement** with an `RwLock<HashMap>` that is swapped as a whole on reload.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-hooks` — `feat(hooks): auth cache with cross-replica refresh`.

