### Task 7b: Toolkits

Added 2026-11-17, after Task 2, for the owner's D181–D183 (our calls
D184–D186; design 9.9 "Toolkits"). Built before Task 8, so environments
list toolkits from the start.

**Files:**
- Create: `crates/sekisho-store/migrations/0010_toolkits.sql`, `crates/sekisho-store/src/catalog/toolkits.rs`, `crates/sekisho-catalog/tests/fixtures/catalog/toolkits/`
- Modify: `crates/sekisho-catalog/src/names.rs` (`EntryKind::Toolkit`), `src/model.rs` (`EntrySpec::Toolkit`), `src/sekisho_format.rs` (`kind: Toolkit`); `crates/sekisho-store/src/catalog/syncs.rs` (binding in `record_sync`), `src/catalog/entries.rs`, `src/catalog/sources.rs` (`in_use`); `crates/sekisho-server/src/api/catalog_entries.rs`
- Test: `crates/sekisho-catalog/tests/catalog_source.rs`, `crates/sekisho-store/tests/catalog.rs`, `crates/sekisho-server/tests/catalog_api.rs`
- Docs: `docs/catalogs.md` (toolkits: the format with an example, binding, apply, quarantine), `docs/api.md`

**Interfaces:**
- Consumes: Task 1's `EntryRef`; Task 2's `sekisho_format` and
  `CheckedEntry`; Task 5's `record_sync`, `apply_source`, `resolve_entry`,
  `quarantine`, `delete_source`; Task 7's entry routes.
- Produces (`sekisho_catalog`):
  - `EntryKind::Toolkit` (`toolkit`, path segment `toolkits`), listed in
    `SourceKind::Catalog.entry_kinds()` after `A2aAgent`.
  - `model::ToolkitSpec { description: String, mcp_servers:
    Vec<ToolkitServer { server: EntryRef, tools: Option<Vec<String>> }>,
    a2a_agents: Vec<EntryRef>, skills: Vec<EntryRef>, plugins:
    Vec<EntryRef>, prompts: Vec<EntryRef> }` and `EntrySpec::Toolkit`. The
    spec keeps references as written; their bindings live in the store,
    outside the digest.
  - Sekisho's format gains `kind: Toolkit`: `name`, `description`,
    `mcp_servers` (a string, or `{server, tools}` as environments write
    them), `a2a_agents`, `skills`, `plugins`, `prompts`. Unknown fields
    are refused, `models` (D182) and `toolkits` (D185) among them, with a
    reason naming the rule. Also refused: a toolkit with no member, a
    member repeated within its kind, a tool name empty or repeated.
- Produces (`sekisho_store`):
  - 0010: `catalog_toolkit_members (revision_id → catalog_revisions on
    delete cascade, kind, position, written text /* as in the spec */,
    entry_id → catalog_entries on delete cascade, tools text[] /* null =
    all */, primary key (revision_id, kind, entry_id))`.
  - `record_sync` binds each new toolkit revision once the sync's own
    entries exist, through `resolve_entry`. A reference with no entry, or
    one in several sources, refuses the toolkit in that sync's report
    (`Refusal { kind: Some(Toolkit), reason: "no skill named x" | "x is in
    sources a, b: write x@a or x@b" }`), as a sync refuses any entry: no
    revision is made, so environments keep the applied one. A revision
    with an unchanged digest keeps the bindings it has, so a later second
    source changes nothing (D185).
  - `ToolkitMember { kind, written: String, key: EntryKey, tools:
    Option<Vec<String>> }`; `Store::toolkit_members(revision_id) ->
    Result<Vec<ToolkitMember>>`; `Entry` gains `toolkits: Vec<EntryKey>`
    (the toolkits whose applied revision lists it).
  - `delete_source` answers `InUse` when an applied or pending toolkit
    revision lists one of its entries, naming the toolkit (bindings of
    older revisions cascade).
- Produces (API): `toolkits` is a kind segment of Task 7's entry routes
  (`GET /api/v1/catalog/toolkits`, …, quarantine included). A toolkit's
  answer gains `members` for the applied and the pending revision
  (`[{kind, reference, source, name, tools, quarantined, removed}]`); every
  entry's answer gains `toolkits` (`["<source>/<name>"]`).

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-catalog/tests/catalog_source.rs (fixtures/catalog/toolkits/)
#[test] fn toolkits_list_entries_of_every_kind() { /* finops: a server with tools, one without, an agent, a skill@source, a plugin, a prompt */ }
#[test] fn toolkits_cannot_hold_models_or_toolkits() { /* models: [..] and toolkits: [..] each refused, reasons name the rule */ }
#[test] fn empty_and_repeating_toolkits_are_refused() {}
// crates/sekisho-store/tests/catalog.rs
#[tokio::test] async fn toolkit_members_are_bound_at_sync() { /* members of the source and of another source, by ID */ }
#[tokio::test] async fn toolkit_references_stay_bound() { /* bare "pdf"; source b adds pdf; re-sync, same digest: still a's pdf */ }
#[tokio::test] async fn a_toolkit_naming_no_entry_or_two_is_refused() { /* the report says why; the applied revision stays */ }
#[tokio::test] async fn a_toolkit_update_waits_for_apply() { /* a member added upstream: pending until apply_source */ }
#[tokio::test] async fn a_source_a_toolkit_uses_cannot_be_deleted() {}
// crates/sekisho-server/tests/catalog_api.rs
#[tokio::test] async fn toolkits_show_members_and_entries_their_toolkits() {}
#[tokio::test] async fn a_toolkit_can_be_quarantined() {}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog --test catalog_source && cargo test -p sekisho-store --test catalog && cargo test -p sekisho-server --test catalog_api`
Expected: compile errors (`EntryKind::Toolkit`, `ToolkitSpec`, `toolkit_members`).

- [ ] **Step 3: The library: the kind, the spec and `kind: Toolkit`**

- [ ] **Step 4: 0010, binding in `record_sync`, `toolkit_members`, `in_use`, the API**

- [ ] **Step 5: Run every test**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 6: Docs**

`docs/catalogs.md`: what a toolkit is, a full example, references and
`name@source`, when references are bound and that they stay bound, that a
change waits for apply, quarantine, why a source can't be deleted while a
toolkit lists its entries. `docs/api.md`: `toolkits` among the kinds,
`members` and `toolkits` in entry answers.

```yaml
apiVersion: sekisho/v1alpha1
kind: Toolkit
name: finops
description: Cloud cost questions and reports.
mcp_servers:
  - aws-cost-explorer
  - server: github
    tools: [search_issues, get_issue]
a2a_agents: [cost-analyst]
skills: [finops-report]
plugins: [focus-export@platform-plugins]
prompts: [monthly-review]
```

- [ ] **Step 7: Commit**

```bash
git add crates/sekisho-catalog crates/sekisho-store crates/sekisho-server docs/catalogs.md docs/api.md
git commit -m "feat(catalog): toolkits, reusable sets of catalog entries (migration 0010)"
```

