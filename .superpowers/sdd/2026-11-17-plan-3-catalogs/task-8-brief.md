### Task 8: Environments list catalog entries, toolkits, default models and labels

**Files:**
- Create: `crates/sekisho-store/migrations/0011_environment_catalog.sql`
- Modify: `crates/sekisho-store/src/environments.rs`, `src/catalog/entries.rs` (InUse), `crates/sekisho-server/src/api/environments.rs`, `src/api/mod.rs` (`PATCH`)
- Test: `crates/sekisho-store/tests/environments_keys.rs`, `crates/sekisho-server/tests/api.rs`
- Docs: `docs/environments-and-keys.md`, `docs/api.md`, `docs/catalogs.md`

**Interfaces:**
- Consumes: Task 4's `EnvironmentDoc`; Task 5's `resolve_entry`,
  `environment_catalog`; Task 7b's `toolkit_members`; `reaches_format`.
- Produces:
  - 0011: `environments` gains `labels jsonb not null default '{}'`,
    `default_anthropic_model_id`, `default_openai_model_id`,
    `default_gemini_model_id`, `small_model_id` (→ models, `on delete
    restrict`), `git_path text`; `environment_entries (environment_id →
    cascade, entry_id → catalog_entries restrict, kind, position, written
    text /* the reference as saved */, tools text[] /* null = all */, pk
    (environment_id, entry_id))`.
  - `EnvironmentSpec` gains `default_models: DefaultModels`, `small_model:
    Option<ModelName>`, `labels: Labels`, `mcp_servers: Vec<McpServerUse>`,
    `a2a_agents`, `skills`, `plugins`, `prompts`, `toolkits: Vec<EntryRef>`
    (`environment_entries` rows of kind `toolkit`, `tools` null).
    `Environment` gains `entries: Vec<EnvEntry { kind, written: String,
    key: EntryKey, tools: Option<Vec<String>>, quarantined: bool, removed:
    bool }>` and `effective_defaults: EffectiveDefaults { anthropic,
    openai, gemini, small: Option<ModelName> }`.
  - `environment_catalog(env_id)` answers what the environment delivers
    (D186): its own entries and the entries of its unquarantined toolkits'
    applied revisions, each entry once, as `Delivered { key, revision,
    tools: Option<Vec<String>> /* the union; None if any grant allows
    all */, listed: bool /* by the environment itself */, via:
    Vec<EntryKey> /* toolkits */, quarantined, removed }`. A quarantined
    toolkit brings nothing; what the environment lists itself or gets
    from another toolkit stays. Plan 5 renders from it and plan 4
    delivers from it.
  - `upsert_environment` validates with `EnvironmentDoc::check` plus: each
    reference resolves (`no <kind> named x`, or `x is in sources a, b:
    write x@a or x@b`); a newly added entry is neither quarantined nor
    removed (one already listed may stay); defaults reach their format.
    On save, a reference already listed keeps its stored entry ID when
    written the same way (D167), so a later second source changes
    nothing.
  - `Store::set_environment_owner(&EnvName, owner)` (both modes).
  - API: the PUT body and GET answer gain `default_models`, `small_model`,
    `labels`, `mcp_servers` (string or `{server, tools}`), `a2a_agents`,
    `skills`, `plugins`, `prompts`, `toolkits` and, read-only,
    `effective_default_models`, `catalog_status` (`[{kind, reference,
    source, name, quarantined, removed}]`, toolkits included) and
    `delivered` (`[{kind, source, name, tools, via}]`); `kind` accepted. `PUT` with `Content-Type:
    application/yaml` parses YAML; `GET` with `Accept: application/yaml`
    answers `EnvironmentDoc::to_yaml`. `PATCH
    /api/v1/environments/{name}` takes `{owner}` only.
  - Deleting a catalog source or a model listed as a default is refused
    with `in_use`.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-store/tests/environments_keys.rs
#[tokio::test] async fn environments_list_catalog_entries() { /* each kind, order kept, tools kept */ }
#[tokio::test] async fn a_bare_name_in_two_sources_is_refused() { /* message names both sources */ }
#[tokio::test] async fn a_saved_reference_stays_bound() { /* save "pdf"; add source b with pdf; re-save the same spec: still a's entry */ }
#[tokio::test] async fn toolkit_entries_reach_the_environment_once() { /* github listed and in two toolkits: one Delivered, via both */ }
#[tokio::test] async fn allow_lists_from_toolkits_are_unioned() { /* [a] + [b] -> [a, b]; [a] + all -> all */ }
#[tokio::test] async fn a_quarantined_toolkit_drops_only_what_it_alone_brings() {}
#[tokio::test] async fn quarantined_and_removed_entries_cannot_be_added_but_stay() {}
#[tokio::test] async fn defaults_must_be_listed_and_reach_their_format() {
    // openai default = an Anthropic-provider Claude model -> refused (Responses can't reach it); a Gemini default on OpenAI -> refused
}
#[tokio::test] async fn effective_defaults_fall_back_to_the_first_reachable_model() {
    // models [claude (anthropic kind), gpt (openai kind)], none named: anthropic -> claude, openai -> gpt, gemini -> None,
    // small -> None (plan 4 falls back to each tool's default model); with small_model named: that model
}
#[tokio::test] async fn labels_are_stored_and_checked() {}
#[tokio::test] async fn a_source_with_listed_entries_cannot_be_deleted() {}
// crates/sekisho-server/tests/api.rs
#[tokio::test] async fn an_environment_round_trips_as_yaml() { /* PUT YAML, GET YAML equal; GET JSON then PUT it back unchanged */ }
#[tokio::test] async fn yaml_with_an_owner_is_refused() {}
#[tokio::test] async fn the_owner_changes_with_patch() {}
#[tokio::test] async fn environments_made_before_plan_3_still_load() { /* a row from 0010's shape: empty lists, no defaults */ }
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-store --test environments_keys && cargo test -p sekisho-server --test api`
Expected: failures and compile errors.

- [ ] **Step 3: Write 0011, the store changes and the API**

- [ ] **Step 4: Run every test, the e2e build included**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo build -p sekisho-e2e --tests`
Expected: PASS (e2e helpers that build environment bodies still compile).

- [ ] **Step 5: Docs**

`docs/environments-and-keys.md`: the new fields with a full JSON and YAML
example; references and `name@source`; toolkits, and what the environment
delivers from them (`delivered`: each entry once, allow-lists unioned); default models, how they're
checked and how they fall back (`effective_default_models`); labels and
their rules; `catalog_status`; YAML in and out; `PATCH` for the owner.
`docs/api.md`: the `PATCH` route and the YAML content types.
`docs/catalogs.md`: environments that list an entry keep it when it's
quarantined or removed; new ones can't add it.

- [ ] **Step 6: Commit**

```bash
git add crates/sekisho-store crates/sekisho-server docs/environments-and-keys.md docs/api.md docs/catalogs.md
git commit -m "feat(environments): catalog entries, default models and labels; YAML in and out (migration 0011)"
```

