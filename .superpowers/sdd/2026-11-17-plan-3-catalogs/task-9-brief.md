### Task 9: Environments from Obot's virtual servers

**Files:**
- Create: `crates/sekisho-server/src/api/obot_vmcps.rs`
- Modify: `crates/sekisho-server/src/api/mod.rs`, `crates/sekisho-store/src/catalog/syncs.rs` (read offers)
- Test: `crates/sekisho-server/tests/catalog_api.rs`
- Docs: `docs/catalogs.md`, `docs/api.md`

**Interfaces:**
- Consumes: Task 2's `ObotVmcp` (kept in the latest applied sync's
  report); Task 8's `upsert_environment`.
- Produces:
  - `GET /api/v1/catalog-sources/{name}/vmcps`: the applied sync's offers
    `[{key, display_name, description, servers: [{server, tools}],
    differences: [...], missing: [...]}]`, where `missing` names
    components whose server isn't an applied entry of the source (refused
    or absent).
  - `POST /api/v1/catalog-sources/{name}/vmcps/{key}/environment` with
    `{name, access_groups?, models?}` → 201 `{environment, differences,
    missing}`: an environment whose `mcp_servers` are the offer's servers
    as `server@source` with their tools, and whose `description` is the
    offer's; missing components are left out and listed. Conflict when
    the environment exists; refused in Git mode (Task 10 adds the check).

- [ ] **Step 1: Write the failing tests**

```rust
#[tokio::test] async fn vmcp_offers_are_listed_with_differences() {}
#[tokio::test] async fn an_offer_becomes_an_environment() { /* servers with tool lists, @source references; differences returned */ }
#[tokio::test] async fn components_without_an_entry_are_left_out_and_listed() {}
#[tokio::test] async fn an_existing_environment_is_never_overwritten() {}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test catalog_api`
Expected: failures.

- [ ] **Step 3: Implement**

- [ ] **Step 4: Run every test**

Run: `cargo test --workspace`
Expected: PASS.

- [ ] **Step 5: Docs**

`docs/catalogs.md`: "Importing Obot catalogs" gains virtual servers, what
carries over and what is listed as a difference. `docs/api.md`: both
routes.

- [ ] **Step 6: Commit**

```bash
git add crates/sekisho-server crates/sekisho-store/src/catalog docs/catalogs.md docs/api.md
git commit -m "feat(api): environments from Obot virtual MCP servers"
```

