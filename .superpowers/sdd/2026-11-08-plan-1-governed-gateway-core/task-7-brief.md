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
    - A missing required value fails start-up with the variable's name.
  - Publishing a config: render, then `sekisho_gateway::validate`. Only a valid YAML is saved as a new version. On failure, keep the previous version and log the errors.
  - `app::router(AppState) -> axum::Router`. Admin routes require `Authorization: Bearer <SEKISHO_BOOTSTRAP_TOKEN>`:
    - `POST|GET /api/v1/providers`, `DELETE /api/v1/providers/{name}` (the API key is write-only)
    - `POST|GET /api/v1/models`, `DELETE /api/v1/models/{name}`
    - `PUT|GET|DELETE /api/v1/environments/{name}`, `GET /api/v1/environments`
    - `POST|GET /api/v1/environments/{name}/keys` (POST returns `{id, token}` once), `POST /api/v1/keys/{id}/{suspend|resume|revoke}`
    - `POST|GET /api/v1/budgets`, `DELETE /api/v1/budgets/{id}`, `GET /api/v1/budgets/{id}/status`
  - `GET /internal/gateway/config?after=<version>` requires `Bearer <SEKISHO_GATEWAY_TOKEN>`. It answers `200 {version, yaml}` when newer, otherwise long-polls up to 30 s, then `204`.
  - `Store::save_gateway_config(yaml) -> Result<i64>` inserts a new version only when the SHA-256 differs. `Store::gateway_config_after(i64) -> Result<Option<(i64, String)>>`.
  - The server re-renders on `Providers | Models | Environments` notifications (not on `Keys | Budgets`).
  - Errors are JSON `{error: <snake_case>, message, fields?}` with these statuses: Validation 422, Conflict 409, InUse 409, NotFound 404, auth 401.

- [ ] **Step 1: Write the failing tests** (in-process router against a testcontainers store):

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

- [ ] **Step 2: Run** `cargo test -p sekisho-server --test api` — Expected: FAIL.
- [ ] **Step 3: Implement.** `main.rs` uses clap subcommands `serve`, `migrate`, `gateway-agent` (the last is stubbed until Task 11). Make the long-poll timeout a field of `AppState` so tests can shorten it.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-server crates/sekisho-store` — `feat(server): admin API and gateway config versions`.

