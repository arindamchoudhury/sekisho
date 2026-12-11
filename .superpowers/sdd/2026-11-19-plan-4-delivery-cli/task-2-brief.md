### Task 2: What the server delivers

**Files:**
- Create: `crates/sekisho-core/src/delivery.rs` (the document's types,
  shared by server and CLI), `crates/sekisho-server/src/api/delivery.rs`,
  `crates/sekisho-server/src/api/package_registries.rs`,
  `crates/sekisho-server/src/api/check.rs`,
  `crates/sekisho-store/migrations/0014_package_registries.sql`
- Modify: `crates/sekisho-server/src/api/mod.rs` (routes),
  `crates/sekisho-server/src/auth.rs` (a caller that is a person or an
  environment key), `crates/sekisho-server/src/api/me.rs`
  (`GET /api/v1/me/spend`), `crates/sekisho-server/src/config.rs`
  (`SEKISHO_GATEWAY_URL`), `crates/sekisho-store/src/install.rs`
  (registries), `crates/sekisho-store/src/environments.rs` (the blob
  set an environment delivers)
- Test: `crates/sekisho-server/tests/delivery.rs`
- Docs: `docs/environments-and-keys.md` (a new section "What `sekisho
  use` reads": the delivery document's fields, who may read it, blobs;
  remove "Nothing reaches coding tools yet" and say what does now);
  `docs/api.md` (routes table: the delivery, blob, spend, package
  registries and reference-check routes; who may call them: a key now
  reaches these four `me` routes); `docs/running.md`
  (`SEKISHO_GATEWAY_URL`); `docs/catalogs.md` (package registries, and
  that machines fetch skills, plugins and prompts from Sekisho);
  `docs/budgets-and-spend.md` (`GET /api/v1/me/spend`)

**Interfaces:**
- Produces (`sekisho_core::delivery`), serde, snake_case:
  - `Delivery { environment, notice, revision: String (SHA-256 of the
    document without this field), gateway_url: String
    ("<SEKISHO_GATEWAY_URL>/env/<name>"), models: Vec<DeliveredModel {
    name, apis: Vec<ClientApi> }>, defaults: Defaults { anthropic,
    openai, gemini, small: Option<String> }, mcp: Option<McpEndpoint {
    url, client_id: Option<String> }> (always None until plan 5),
    entries: Vec<DeliveredEntry>, quarantined: Vec<EntryAddress>,
    registries: Registries { npm: Option<String>, python: Option<String>
    } }`;
  - `DeliveredEntry { kind, source, name, commit, digest, applied_at,
    tools: Option<Vec<String>>, spec: sekisho_catalog::model::EntrySpec,
    files: Vec<DeliveredFile { path, sha256, size, executable }> }`;
    toolkits never appear (plan 3's `environment_catalog` already merges
    them).
- Routes:
  - `GET /api/v1/me/environments/{name}/delivery`;
  - `GET /api/v1/me/environments/{name}/blobs/{sha256}`
    (`application/octet-stream`, `Cache-Control: private, max-age=31536000,
    immutable`);
  - `GET /api/v1/me/spend` (a person: the budgets that count them, the
    environments they may use and their keys, each `{scope, name,
    limit_usd, spent_usd, resets_at}`; a key: its own and its
    environment's);
  - `GET`, `PUT /api/v1/package-registries` (admins; `{npm, python}`,
    each `https://` or `null`);
  - `POST /api/v1/check/references` (any person or key;
    `{references: [{kind, reference}]}` → `[{kind, reference, source,
    name}]` or `{…, error}`).

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-server/tests/delivery.rs
#[tokio::test] async fn delivery_carries_models_defaults_and_entries() {
    // an environment with two models, an anthropic default, a small model, a skill, a plugin and a toolkit:
    // models with the client APIs reaching each; defaults as effective_default_models; each entry once
}
#[tokio::test] async fn delivery_is_only_for_those_who_may_use_it() {
    // a person outside the access groups and a missing environment get the same 404; a key of another environment: 404;
    // a key of this environment: 200; an admin outside the groups: 404
}
#[tokio::test] async fn blobs_are_only_what_the_environment_delivers() {
    // a listed skill's file: 200 and the bytes; a file of an entry in another environment: 404;
    // after quarantining the skill: 404; an unknown sha256: 404; not 64 lowercase hex: 404
}
#[tokio::test] async fn quarantined_entries_are_listed_for_removal() {}
#[tokio::test] async fn the_revision_changes_when_anything_delivered_changes() {
    // a model added, an apply, a quarantine, a registry change: each changes revision; nothing else does
}
#[tokio::test] async fn package_registries_are_https_and_reach_the_delivery() {}
#[tokio::test] async fn references_are_checked_for_anyone_signed_in() {
    // "pdf" ok with its source; "nope" not found; a bare name in two sources: ambiguous with both; no credential: 401
}
#[tokio::test] async fn people_see_the_spend_that_counts_them() {}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test delivery`
Expected: compile errors.

- [ ] **Step 3: Implement**

The blob route checks the hash is in the set of files of the
environment's delivered, unquarantined entries' applied revisions (one
query) before `Store::blob`. The key caller reuses the auth cache's key
lookup (plan 1) and needs the key `active`. Migration 0014 adds
`npm_registry` and `python_registry` to the install settings, with a
`ChangeKind::Environments` notice on change.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-server --test delivery && cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Docs**

Write the pages listed in **Files** from the code as built.

- [ ] **Step 6: Commit**

```bash
git add crates/sekisho-core crates/sekisho-server crates/sekisho-store docs/environments-and-keys.md docs/api.md docs/running.md docs/catalogs.md docs/budgets-and-spend.md
git commit -m "feat(server): delivery documents, blobs, package registries and reference checks"
```

