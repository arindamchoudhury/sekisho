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

- [ ] **Step 1: Write the failing tests** (`tests/people.rs`; `tests/api.rs` moves to admin session tokens from `sekisho_testkit::people`):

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

- [ ] **Step 2: Run** `cargo test -p sekisho-server` — Expected: FAIL.
- [ ] **Step 3: Implement.** Delete `admin_auth.rs`; the gateway agents' `require_gateway` moves to `auth.rs` unchanged.
- [ ] **Step 4: Run** `cargo test --workspace`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-server crates/sekisho-testkit` — `feat(server): people API, admin sessions and offboarding`.

