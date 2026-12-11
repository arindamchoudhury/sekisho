### Task 10: Git mode

**Files:**
- Create: `crates/sekisho-server/src/catalog/git_mode.rs`, `src/catalog/github.rs`, `src/api/git_mode.rs`; `crates/sekisho-store/src/catalog/git_mode.rs`; `crates/sekisho-testkit/src/github.rs`
- Create also: `crates/sekisho-store/migrations/0012_git_mode.sql`
- Modify: `crates/sekisho-server/src/catalog/sync.rs` (the `environments` kind), `src/api/environments.rs` (refusals), `src/api/obot_vmcps.rs` (refusal), `src/api/mod.rs`
- Test: `crates/sekisho-server/tests/git_mode.rs`
- Docs: `docs/environments-and-keys.md` (a "Git mode" section), `docs/api.md`, `docs/catalogs.md` (the `environments` kind)

**Interfaces:**
- Consumes: Task 4's `SourceCheck::environments`; Tasks 5, 6 and 8.
- Produces:
  - 0012: `git_mode (singleton boolean primary key default true check
    (singleton), source_id → catalog_sources on delete cascade,
    github_api_url text not null, sealed_github_token bytea not null,
    enabled_by → users, enabled_at)`.
  - Store: `enable_git_mode(&SecretBox, GitModeSettings { url, git_ref,
    folder, username, token, allow_private_network, github_api_url,
    github_token }, actor) -> Result<GitMode>` (adds or replaces the
    `environments` source named `environments`), `disable_git_mode()`
    (deletes the source; environments stay, `git_path` cleared),
    `git_mode() -> Result<Option<GitMode>>`, `github_token(&SecretBox)`;
    `apply_git_environment(spec: EnvironmentSpec, git_path: &str, owner:
    Uuid) -> Result<Environment>` (keeps a stored owner; validation as a
    save); `set_git_paths_missing(names_found) -> Vec<EnvName>` (the
    environments whose `git_path` is set but weren't found).
  - Server: the `environments` sync applies every found document (D175),
    recording in the sync report `{applied: [names], refused: [{path,
    name, fields}], not_in_git: [names]}`; it runs every minute.
  - `github::GitHub { api: Url, token, out: Outbound }` with
    `propose(&self, repo: &RepoPath /* owner/name */, base: Option<&str>,
    path: &str, content: Option<String> /* None deletes */, title: &str,
    body: &str) -> Result<PullRequest { number: u64, url: String },
    String>`: `GET /repos/{o}/{r}` (`default_branch`) when no base, `GET
    /repos/{o}/{r}/git/ref/heads/{base}` (`object.sha`), `POST
    /repos/{o}/{r}/git/refs` (`refs/heads/sekisho/<env>-<8 hex>`), `GET
    /repos/{o}/{r}/contents/{path}?ref=<branch>` (`sha`, 404 = new), `PUT`
    or `DELETE /repos/{o}/{r}/contents/{path}` (`message`, base64
    `content`, `sha`, `branch`), `POST /repos/{o}/{r}/pulls` (`title`,
    `head`, `base`, `body`); headers per Global Constraints. `RepoPath`
    comes from the source URL's last two segments without `.git`.
  - API: `GET`, `PUT`, `DELETE /api/v1/git-mode` (`PUT` body: `{url, ref?,
    folder?, username?, token?, allow_private_network?, github_api_url?,
    github_token}`; `github_api_url` defaults to `https://api.github.com`
    for `github.com` and is required otherwise; tokens never answered);
    `POST /api/v1/environments/{name}/proposals` with `{environment}`
    (JSON or YAML document, checked as a save would, without saving) or
    `{delete: true}` → 201 `{number, url}`; the pull request's body names
    the proposing admin's email and says it was proposed in Sekisho; path
    is the environment's `git_path`, else `<folder>/<name>.yaml`.
  - While Git mode is on: `PUT /api/v1/environments/{name}` and the vMCP
    route → 409 `conflict` "environments are kept in Git: propose the
    change with POST /api/v1/environments/{name}/proposals"; `DELETE` of
    one with a `git_path` → the same; `DELETE` of one without (gone from
    Git, or made before Git mode) works.
- Produces (`sekisho_testkit::github`): `router(repos_root: PathBuf) ->
  Router` that implements those six calls against the `git_http` bare
  repos (with `git` plumbing) and `POST /_github/{o}/{r}/pulls/{n}/merge`
  for tests; it records requests and checks the version header.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-server/tests/git_mode.rs (git_http + testkit github on 127.0.0.1)
#[tokio::test] async fn git_mode_applies_the_repository() { /* two environment files -> both exist, owned by the admin who enabled it */ }
#[tokio::test] async fn each_new_commit_is_applied() { /* change a file, sync: applied without apply */ }
#[tokio::test] async fn a_bad_file_keeps_its_environment() { /* invalid default model -> refused with fields; the old version stays */ }
#[tokio::test] async fn a_sync_never_deletes_an_environment() { /* remove a file -> not_in_git lists it; it still exists; DELETE works */ }
#[tokio::test] async fn the_api_refuses_edits_in_git_mode() { /* PUT, DELETE of a git env, vMCP create -> 409; PATCH owner works */ }
#[tokio::test] async fn a_proposal_opens_a_pull_request() {
    // POST proposals: the mock saw the version header, a new branch, the YAML at environments/<name>.yaml, a PR naming the admin's email;
    // merging it and syncing applies it
}
#[tokio::test] async fn a_proposal_is_checked_first() { /* an unknown model -> 422, nothing reached the mock */ }
#[tokio::test] async fn a_delete_proposal_removes_the_file() {}
#[tokio::test] async fn turning_git_mode_off_keeps_the_environments() {}
#[tokio::test] async fn the_github_token_is_never_answered() {}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test git_mode`
Expected: compile errors.

- [ ] **Step 3: Implement 0012, the store, the applier, the GitHub client, the API and the mock**

- [ ] **Step 4: Run every test**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Docs**

`docs/environments-and-keys.md`: "Git mode": turning it on and off, the
token's permissions (contents and pull requests, read and write, on that
repository), the file layout and format, what each sync does (applies,
refuses per file, never deletes), what the API refuses, proposals and
the pull request they open, GitHub Enterprise Server. `docs/api.md`: the
routes. `docs/catalogs.md`: the `environments` kind points to that
section.

- [ ] **Step 6: Commit**

```bash
git add crates/sekisho-store crates/sekisho-server crates/sekisho-testkit docs/environments-and-keys.md docs/api.md docs/catalogs.md
git commit -m "feat: Git mode: environments applied from a repository, changes proposed as GitHub pull requests"
```

