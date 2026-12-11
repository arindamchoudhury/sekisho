### Task 1: The CLI's sign-in: login, logout, token

**Files:**
- Create: `crates/sekisho-cli/Cargo.toml`, `src/lib.rs`, `src/config.rs`,
  `src/server.rs` (the HTTP client), `src/credentials.rs`, `src/login.rs`,
  `src/token.rs`, `src/output.rs`
- Modify: `Cargo.toml` (member dependency `sekisho-cli`; `keyring`,
  `keyring-core`, `open`, `fs4`, `etcetera`), `crates/sekisho-server/Cargo.toml`,
  `crates/sekisho-server/src/main.rs` (subcommands `login`, `logout`,
  `token`)
- Test: unit tests in each module; `crates/sekisho-cli/tests/sign_in.rs`
  (against `sekisho_testkit`'s server with `FakeDex`)
- Docs: create `docs/cli.md` ("The `sekisho` CLI": installing for now
  with `cargo install --path crates/sekisho-server`, signing in, where
  tokens are kept on each platform and who can read them, Windows over
  SSH and in services, WSL keeping its own sign-in, `SEKISHO_URL` and
  `SEKISHO_KEY`, exit codes); link it
  from `docs/README.md`; in `docs/people-and-sign-in.md` "Signing in",
  replace "isn't built yet" with `sekisho login` and keep the curl device
  flow as the way without the CLI; `docs/running.md`'s commands table
  gains the developer commands, pointing to `docs/cli.md`

**Interfaces:**
- Produces (`sekisho_cli`):
  - `config::{Config, ServerUrl}`: `ServerUrl::parse(&str) ->
    Result<ServerUrl, UrlError>` (D197); `Config::load()`/`save()`
    (`config.json`, mode 0600 on Unix, written atomically);
    `Config::server() -> Result<ServerUrl>` (`SEKISHO_URL` first).
  - `server::Server`: a reqwest client with `redirect::Policy::none()`,
    TLS through hyper-rustls with `ring` and the platform verifier
    (plan 3's `sekisho_server::catalog::outbound` pattern, moved to
    `sekisho_core` or duplicated in `sekisho-cli` as built), methods
    `get_json`, `post_json`, `get_bytes`, each taking a `Credential`;
    `ApiError { status, error, message }` from Sekisho's JSON errors.
  - `credentials::{Store, Tokens, Credential}`: `trait Store { fn
    load(&self, origin) -> Result<Option<Tokens>>; fn save(&self, origin,
    &Tokens) -> Result<()>; fn delete(&self, origin) -> Result<()> }`;
    `KeyringStore` (keyring 4.2.0's default store for the platform, then
    keyutils on Linux; one entry per origin holding `Tokens` as UTF-8
    JSON through `set_secret`/`get_secret`; on Windows built with
    `keyring_core::Entry::new_with_modifiers` and `target:
    sekisho:<origin>`, `persistence: Local`, D213), `MemoryStore`, `fn
    open_store() -> Box<dyn Store>` (a `KeyringStore` unless the keyring
    answers `NoStorageAccess` or `NoDefaultStore`, then a `MemoryStore`
    and a flag `login` reports, D195); `Tokens { access: String,
    access_expires_at: OffsetDateTime, refresh: String }` (serde, with a
    `Debug` that hides both tokens); `Credential::{Session(String),
    Key(String)}`.
  - `login::{login_browser, login_device}`: the code flow with PKCE (S256)
    on `http://127.0.0.1:<free port>/callback` with `state`, checking the
    callback's state and origin; the device flow polling at `interval`,
    adding 5 s on `slow_down`; both for client `sekisho-cli`.
  - `token::current(&Server, &dyn Store) -> Result<Credential>`:
    `SEKISHO_KEY` first; then a running `sekisho run`'s proxy
    (`SEKISHO_RUN_URL` and `SEKISHO_RUN_KEY`, Task 7); then the store,
    refreshing under the lock (Global Constraints).

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-cli/tests/sign_in.rs
#[test] fn server_urls_are_https_or_loopback() {
    // ok: https://s.example.com, http://127.0.0.1:8080, http://[::1]:1, http://localhost:9;
    // refused: http://s.example.com, ftp://x, https://u:p@x, https://x/?q, https://x/#f
}
#[tokio::test] async fn redirects_are_never_followed() {
    // a server answering 302 to another origin: the CLI errors naming 302, and the other origin saw no request
}
#[tokio::test] async fn the_device_flow_signs_in() {
    // testkit server + FakeDex: login_device shows the user code, the test approves it, tokens land in a MemoryStore
}
#[tokio::test] async fn the_browser_flow_checks_state() {
    // a callback with the wrong state is refused; the right one stores tokens
}
#[tokio::test] async fn an_access_token_is_reused_until_near_expiry() {
    // two token::current calls 1 s apart make one refresh at most; at expiry - 4 min it refreshes
}
#[tokio::test] async fn concurrent_refreshes_use_the_token_once() {
    // 8 tasks call token::current at once with an expired access token: one refresh reaches the server,
    // all get the same new token, and the session is still alive afterwards
}
#[tokio::test] async fn sekisho_key_wins_and_needs_no_config() {
    // SEKISHO_URL + SEKISHO_KEY set, no config dir: Credential::Key, no store touched
}
#[tokio::test] async fn logout_revokes_and_forgets() {
    // after logout the refresh token is refused by /oauth/token and the store is empty
}
#[test] fn tokens_never_reach_logs_or_errors() {
    // every error path of login/token/server formatted with {:?} and {} holds no token text
}

// crates/sekisho-cli/src/credentials.rs (unit tests, on keyring_core::mock's store)
#[test] fn tokens_are_saved_in_one_write() {
    // save() makes one set_secret call holding access, expiry and refresh; load() reads them back;
    // a mock error on that write leaves the previous Tokens readable whole
}
#[test] fn no_keyring_falls_back_to_memory() {
    // the mock answers NoStorageAccess (Windows' ERROR_NO_SUCH_LOGON_SESSION), then NoDefaultStore:
    // open_store() gives a MemoryStore and the no-keyring flag; nothing is an error
}
#[cfg(windows)]
#[test] fn windows_entries_stay_on_this_machine() {
    // on the real Credential Manager, a test origin: save(), then the entry's attributes read
    // persistence "Local" and target_name "sekisho:<origin>"; the blob is UTF-8 and under 2,560 bytes
    // with a 1,000-character access token; delete() removes it
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-cli`
Expected: compile errors (the crate doesn't exist).

- [ ] **Step 3: Implement**

`login` opens the browser with `open` unless `--no-browser`, prints the
link and code on stderr either way, and waits at most 10 minutes. It
saves the server URL and the person's email (from `GET /api/v1/me`) to
the config, the tokens to the store. A failed keyring save is a warning
naming D195's fallbacks, not an error. `logout` posts the refresh token to
`/oauth/revoke` and deletes the store's entry even if the revoke fails.
`token` prints the credential's secret and a newline to stdout, nothing
else. All tokens for an origin are one keyring entry written in one
`set_secret` (D213): Windows caps a credential at 2,560 bytes, and
`set_password` would spend two bytes a character, so write UTF-8 bytes,
never UTF-16. Pass the Windows modifiers only on Windows: the other
stores refuse modifiers they don't know. Call `keyring::Entry::store_status()`
before `keyring_core::Entry::new_with_modifiers`: that first call is what
sets keyring-core's default store to the platform's. When `open_store()` finds no
keyring, `login` says where tokens can't be kept (naming SSH, services
or a headless Linux) and points to `sekisho run` and `SEKISHO_KEY`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-cli && cargo clippy -p sekisho-cli --all-targets -- -D warnings`
Expected: PASS, no warnings. Then by hand on this Windows machine:
`cargo run -p sekisho-server -- login http://127.0.0.1:<port>` against a
local `serve`; `cmdkey /list` shows one `sekisho:` entry with "Local
machine persistence"; `sekisho token`; then `sekisho logout`, after which
`cmdkey` lists none. `refresh.lock` is under `%LOCALAPPDATA%\sekisho`.

- [ ] **Step 5: Docs**

Write the pages listed in **Files** from the code as built.

- [ ] **Step 6: Pin and commit**

Run `pin-versions.sh --lock --since HEAD`, apply any pins, then:

```bash
git add Cargo.toml Cargo.lock crates/sekisho-cli crates/sekisho-server/Cargo.toml crates/sekisho-server/src/main.rs docs/cli.md docs/README.md docs/people-and-sign-in.md docs/running.md
git commit -m "feat(cli): sekisho login, logout and token"
```

