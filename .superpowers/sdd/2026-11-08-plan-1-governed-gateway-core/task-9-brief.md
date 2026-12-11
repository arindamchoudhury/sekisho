### Task 9: `extAuthz` HTTP hook

**Files:**
- Create: `crates/sekisho-hooks/src/authz.rs`, `tests/authz.rs`

**Interfaces:**
- Consumes: Task 8 `AuthCache`, Task 5 `applicable_budgets` and `status`.
- Produces:
  - `authz::router(HooksState) -> axum::Router`, which answers any method on any path, where `HooksState { cache: Arc<AuthCache>, store: Store, clock: Arc<dyn Fn() -> OffsetDateTime + Send + Sync> }`.
  - The environment comes from the forwarded path's `/env/<env>/…` prefix.
  - Responses:

    | Status | When | Body or headers |
    |---|---|---|
    | 200 | allowed | headers `x-sekisho-key: <id>`, `x-sekisho-person: <owner>`, `x-sekisho-env: <env>` |
    | 401 | missing or unparsable credential | `{"error":"unauthorized"}` |
    | 403 | unknown key, wrong secret, a key for another environment, or a suspended, expired or revoked key | `{"error":"forbidden","reason":"<revoked\|expired\|suspended\|wrong_environment\|unknown_key>"}` |
    | 429 | any applicable budget exhausted | `{"error":"budget_exhausted","budget":"<name>","resets_at":"<RFC 3339>","message":"Budget '<name>' is used up until <resets_at>."}` |

- [ ] **Step 1: Write the failing tests:**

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

- [ ] **Step 2: Run** `cargo test -p sekisho-hooks --test authz` — Expected: FAIL.
- [ ] **Step 3: Implement.** Budget status is read from PostgreSQL per request (one indexed query). Keep it behind a function so plan 6 can cache it if the Task 12 latency target fails.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-hooks` — `feat(hooks): extAuthz key, environment and budget checks`.

