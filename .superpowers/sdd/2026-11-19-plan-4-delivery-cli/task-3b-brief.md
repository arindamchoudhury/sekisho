### Task 3b: Install-wide names for skills and local MCP servers

Added 2026-11-21 for the user's D217, before Task 4 builds on it.

**Files:**
- Create: `crates/sekisho-store/src/catalog/holders.rs` (the advisory
  lock and `holder(tx, kind, name, except_source) -> Option<SourceName>`)
- Modify: `crates/sekisho-store/src/catalog/{mod.rs,syncs.rs}`
  (`record_sync` refuses beside the toolkit binding; `apply_source`
  checks again and refuses the entry's new version, keeping its last),
  `crates/sekisho-e2e/tests/catalogs.rs` and the mock's catalog fixtures
  (skill names unique per run, since the stack keeps earlier runs'
  sources)
- Test: `crates/sekisho-store/tests/catalog.rs`
- Docs: `docs/catalogs.md` (names: skills and local MCP servers unique
  across the install, the refusal's text, and why).

**Interfaces:** `Refusal { path, kind, name, reason }` as today; the
reason names the holding source and never quotes file content.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-store/tests/catalog.rs
#[tokio::test] async fn two_sources_cannot_hold_one_skill_name() {
    // a applies skill "deploy"; b's sync refuses its "deploy" naming a; b's other entries are recorded
}
#[tokio::test] async fn a_local_server_name_is_unique_but_a_remote_one_is_not() {
    // two remote "github" servers in two sources: both kept; two local "fetch": the second refused;
    // a remote and a local of one name: both kept
}
#[tokio::test] async fn a_server_turned_local_is_checked() {
    // b's remote "fetch" becomes local in b's next sync while a holds local "fetch": that version refused, the remote one kept
}
#[tokio::test] async fn the_first_applied_keeps_the_name() {
    // a and b both record "deploy" before either applies (b's first sync applies itself first): a's apply refuses it
}
#[tokio::test] async fn concurrent_applies_keep_one_holder() { /* two applies at once: exactly one holds the name */ }
#[tokio::test] async fn a_freed_name_can_be_taken() {
    // deleting a's source frees "deploy"; b's next sync records it
}
#[tokio::test] async fn a_source_resyncing_its_own_skill_is_not_a_clash() {}
```

- [ ] **Step 2: Run them to see them fail** (`cargo test -p sekisho-store --test catalog`).
- [ ] **Step 3: Implement**: `pg_advisory_xact_lock` on one fixed key
  for every sync record and apply; the holder query joins
  `catalog_entries` to their applied revision and, for MCP servers, the
  revision's runtime; refused entries go through the existing
  `found.refused` path so the report, `missing` and apply treat them as
  today.
- [ ] **Step 4: Run the tests**, the workspace and clippy, then e2e
  (`make e2e` in WSL, or the by-hand steps) for the catalog tests.
- [ ] **Step 5: Docs** as listed.
- [ ] **Step 6: Commit**

```bash
git add crates/sekisho-store crates/sekisho-e2e docs/catalogs.md
git commit -m "feat(store): skills and local MCP servers have names unique across the install"
```

