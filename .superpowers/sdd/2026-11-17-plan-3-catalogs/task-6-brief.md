### Task 6: The sync engine

**Files:**
- Create: `crates/sekisho-server/src/catalog/mod.rs`, `src/catalog/outbound.rs`, `src/catalog/git.rs`, `src/catalog/registry.rs`, `src/catalog/cards.rs`, `src/catalog/sync.rs`; `crates/sekisho-testkit/src/git_http.rs`, `crates/sekisho-testkit/src/registry.rs`, `crates/sekisho-testkit/src/agents.rs`
- Modify: `Cargo.toml` (reqwest `rustls-no-provider`, `rustls` with `ring`), `crates/sekisho-server/Cargo.toml`, `src/main.rs` (install the provider; start the scheduler), `src/app.rs` (`Settings::catalog`), `src/config.rs` (`SEKISHO_CATALOG_SYNC_INTERVAL`, `SEKISHO_E2E_PLAIN_HTTP`), `crates/sekisho-store/src/address.rs` (`resolve_checked`), `crates/sekisho-testkit/src/lib.rs`, `crates/sekisho-testkit/Cargo.toml`, `Dockerfile` (`git`, `ca-certificates`)
- Test: `crates/sekisho-server/tests/catalog_sync.rs`, unit tests in `catalog/git.rs` and `catalog/registry.rs`
- Docs: `docs/running.md`

**Interfaces:**
- Consumes: Tasks 1–5.
- Produces (`sekisho_store::address`):
  `resolve_checked(host: &url::Host, port: u16, allow_private: bool) ->
  Result<Vec<SocketAddr>, String>`; `check_destination` becomes a wrapper
  that drops the addresses (its tests unchanged).
- Produces (`sekisho_server::catalog`):
  - `outbound::Outbound { allow_plain_http: bool }` with `get(&self, url:
    &Url, allow_private: bool, headers: HeaderMap, limit: usize) ->
    Result<Fetched { status, headers, body: Vec<u8> }, String>`,
    `head(…)` and `send(&self, method, url, allow_private, headers, body,
    limit)` for Task 10; each call resolves and checks, builds a client
    with `resolve_to_addrs`, `redirect::Policy::none()`, 30 s timeout, and
    reads at most `limit` bytes.
  - `git::Git { program: PathBuf, allow_plain_http: bool }` with
    `ls_remote(&self, src: &GitSource<'_>) -> Result<String /* 40 hex */,
    GitError>` and `checkout(&self, src: &GitSource<'_>, dest: &Path) ->
    Result<String /* commit */, GitError>`; `GitSource { url: &SourceUrl,
    git_ref: Option<&GitRef>, username: &str, token: Option<&str>, pin:
    SocketAddr }`; `GitError` carries a message with no secret.
    `ls_remote` without a ref reads `HEAD`.
  - `registry::resolve_digest(out: &Outbound, image: &ImageRef, creds:
    Option<(String, String)>, allow_private: bool) -> Result<String,
    String>`: `HEAD https://<registry>/v2/<repo>/manifests/<tag>` with
    `Accept` for the OCI index and manifest and Docker's manifest list and
    v2 manifest; on 401 the `WWW-Authenticate: Bearer
    realm=…,service=…,scope=…` token flow (Basic with credentials when
    held), then once again; the answer's `Docker-Content-Digest`, which
    must be `sha256:<64 hex>`.
  - `cards::fetch_card(out, spec: &A2aAgentSpec, allow_private) ->
    Result<PinnedCard, String>` per design 9.8 (D163), through
    `sekisho_catalog::card::check_card`.
  - `sync::sync_source(state: &AppState, name: &SourceName, force: bool)
    -> Result<SyncReport, ApiError>`: claim (Conflict "a sync is running"
    for an on-demand sync of a claimed source), resolve and check the
    host, `ls_remote`; when the commit equals the latest sync's and the
    kind isn't `catalog`, record `Unchanged`; otherwise `checkout` into a
    temporary folder, `check_source_with`, then for `catalog` sources and
    plugins resolve every image tag (`McpRuntime::Container`,
    `Launch::Docker`) with the registry credential for its host, and
    fetch every agent's card; an entry whose lookup fails becomes a
    `Refusal`; record. The `environments` kind hands the check to Task
    10's applier (a no-op until then).
  - `sync::start_scheduler(state: AppState, every: Duration) ->
    JoinHandle<()>`: every 30 s, `claim_due_source` and sync it; next due
    time is `every` after it finishes (one minute for `environments`).
  - `Settings.catalog: CatalogSettings { sync_every: Duration /* default
    1 h */, allow_plain_http: bool, git_program: PathBuf /* "git" */ }`.
- Produces (`sekisho_testkit`): `git_http::serve(root: PathBuf) ->
  axum::Router` (smart HTTP through `git http-backend` as a CGI, under
  `/git/`) and `git_http::Repo::create(root, name)` with `commit(files:
  &[(&str, &[u8])], message) -> String` and `branch(name)`;
  `registry::router(images: Arc<Mutex<HashMap<String /* repo:tag */,
  String /* digest */>>>, require_token: bool) -> Router` under `/v2/`
  and `/token`; `agents::router(cards: Arc<Mutex<HashMap<String,
  Value>>>) -> Router` serving `/a2a/{agent}/.well-known/agent-card.json`.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-server/tests/catalog_sync.rs: postgres:18, a temp bare repo served by sekisho_testkit::git_http on 127.0.0.1,
// sources with allow_private_network and Settings.catalog.allow_plain_http
#[tokio::test] async fn a_skills_source_syncs_and_applies_itself() {}
#[tokio::test] async fn a_new_commit_is_found_and_waits() { /* commit again, sync: pending; nothing applied */ }
#[tokio::test] async fn an_unmoved_ref_is_unchanged() { /* skills source: outcome unchanged, no checkout */ }
#[tokio::test] async fn a_ref_and_a_folder_choose_what_is_read() { /* ref "release", folder "skills" */ }
#[tokio::test] async fn image_tags_resolve_to_digests() { /* containerized ghcr-like image on the testkit registry: spec's image carries the digest; with require_token the token flow is used */ }
#[tokio::test] async fn a_moved_tag_is_an_update() { /* change the registry's digest, sync: new revision pending */ }
#[tokio::test] async fn an_unresolvable_image_refuses_its_entry() {}
#[tokio::test] async fn agent_cards_are_pinned() { /* card served by testkit agents: pinned in the spec; changed card -> pending update; 404 at first sync -> refused */ }
#[tokio::test] async fn the_v02_card_path_is_tried_after_a_404() {}
#[tokio::test] async fn git_goes_only_to_the_checked_address() {
    // a source on 127.0.0.1 without allow_private_network: failed, "needs allow_private_network", git never ran (the repo server saw no request);
    // https://169.254.169.254/r.git (an address literal) is refused even with allow_private_network
}
#[tokio::test] async fn outside_fetches_never_follow_redirects_or_reach_metadata() { /* card URL answering 302 to another host: refused, the target saw nothing */ }
#[tokio::test] async fn the_token_never_appears_in_errors_or_argv() {
    // a source with token "s3cr3t-token" on a repo that answers 401: the stored error and the logs (tracing test subscriber) lack it;
    // git::Git's argv builder (unit test) never contains it
}
#[tokio::test] async fn a_huge_repository_is_stopped() { /* git::Git with a 1 MiB test limit on a 2 MiB commit: GitError names the limit */ }
#[tokio::test] async fn the_scheduler_syncs_due_sources() { /* sync_every 1 s in the test */ }
// unit tests in catalog/git.rs
#[test] fn every_git_call_is_hardened() { /* the built argv starts with the -c pins, ends "-- <url>", has no token; env has GIT_CONFIG_* */ }
// crates/sekisho-server/src/config.rs
#[test] fn plain_http_needs_an_e2e_build() { /* as the bare route's test */ }
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test catalog_sync`
Expected: compile errors.

- [ ] **Step 3: Implement the testkit servers, `resolve_checked`, `Outbound`, `Git`, the registry and card lookups, `sync_source` and the scheduler**

Install `rustls::crypto::ring::default_provider()` once in `main` (and in
the test helper that builds `AppState`); reqwest's `rustls-no-provider`
uses it. The size watcher sums file sizes under the destination every
500 ms (the test can lower its limit through `Git::with_limit`). The
testkit's CGI passes `GIT_PROJECT_ROOT`, `GIT_HTTP_EXPORT_ALL=1`,
`PATH_INFO`, `QUERY_STRING`, `REQUEST_METHOD`, `CONTENT_TYPE`,
`HTTP_GIT_PROTOCOL` and the body, and turns `Status:` into the answer's
status.

- [ ] **Step 4: Run every test**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Docs**

`docs/running.md`: under "What it needs", `git` 2.31 or later on the
server (in the image), and that Sekisho reaches Git hosts, container
registries and A2A agents itself; under "Settings",
`SEKISHO_CATALOG_SYNC_INTERVAL` (default `1h`, its syntax as the other
durations) and, for e2e builds only, `SEKISHO_E2E_PLAIN_HTTP`. Write from
the code as built.

- [ ] **Step 6: Build the image**

Run: `docker build -t sekisho-check .` (or the vendored build of
`CLAUDE.local.md` when Norton blocks crates), then
`docker run --rm --entrypoint git sekisho-check --version`.
Expected: a git version, from the image's `git` package.

- [ ] **Step 7: Pin and commit**

Run `pin-versions.sh --lock --since HEAD` and apply its pins, then:

```bash
git add Cargo.toml Cargo.lock Dockerfile crates/sekisho-server crates/sekisho-store/src/address.rs crates/sekisho-testkit docs/running.md
git commit -m "feat(server): sync catalog sources with hardened git, digests and pinned agent cards"
```

