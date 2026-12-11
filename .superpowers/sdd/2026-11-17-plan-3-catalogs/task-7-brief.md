### Task 7: The catalog API, owners and offboarding

**Files:**
- Create: `crates/sekisho-server/src/api/catalog_sources.rs`, `src/api/catalog_entries.rs`, `src/api/registry_credentials.rs`; `docs/catalogs.md`
- Modify: `crates/sekisho-server/src/api/mod.rs` (routes), `src/api/users.rs` (offboarding answer), `crates/sekisho-store/src/offboarding.rs`
- Test: `crates/sekisho-server/tests/catalog_api.rs`, `crates/sekisho-store/tests/people.rs` (offboarding)
- Docs: `docs/catalogs.md` (new), `docs/api.md`, `docs/README.md`, `docs/people-and-sign-in.md`, `README.md` (docs index line only)

**Interfaces:**
- Consumes: Tasks 5 and 6.
- Produces (admin routes; answers in the API's conventions):

  | Route | Does |
  |---|---|
  | `GET`, `POST /api/v1/catalog-sources` | List; add `{name, kind, url, ref?, folder?, username?, token?, allow_private_network?}` → 201, then a sync starts in the background |
  | `GET`, `PATCH`, `DELETE /api/v1/catalog-sources/{name}` | Read (never the token: `has_token`), change, delete (409 `in_use`) |
  | `POST /api/v1/catalog-sources/{name}/sync` | 202; 409 `conflict` while one runs |
  | `GET /api/v1/catalog-sources/{name}/syncs/latest` | The latest sync's report: commit, outcome, error, entries new/updated/unchanged/missing, refused (path, kind, name, reason), warnings |
  | `POST /api/v1/catalog-sources/{name}/apply` | Apply the latest sync: `{updated, removed}`; 409 when there's nothing to apply |
  | `POST /api/v1/catalog-sources/import-obot` | `{urls: [...], token?}` → 201 `{sources: [...]}` (kind `catalog`; Obot's URL forms, D176; names `obot-<repo>`, then `-2`, `-3`… when taken) |
  | `GET /api/v1/catalog/{kind}` | Entries of a kind (`mcp-servers`, `a2a-agents`, `skills`, `plugins`, `prompts`), with source, owner, quarantine, removed, pending |
  | `GET`, `PATCH /api/v1/catalog/{kind}/{source}/{name}` | An entry with its applied and pending revisions (spec, files with size and SHA-256) and the environments that list it; change `{owner}` |
  | `GET /api/v1/catalog/{kind}/{source}/{name}/files/{*path}` | A file of the applied revision, `application/octet-stream` |
  | `POST`, `DELETE /api/v1/catalog/{kind}/{source}/{name}/quarantine` | Quarantine `{reason}` (409 if already); lift (409 if not) |
  | `GET /api/v1/registry-credentials`, `PUT`, `DELETE /api/v1/registry-credentials/{host}` | Hosts and usernames; set `{username, password}`; delete |

- Produces (`sekisho_store`): `Offboarded` gains `handed_over_entries:
  Vec<EntryKey>`; offboarding refuses without `new_owner` when the person
  owns environments or entries, and hands both over. The users API's
  offboarding answer gains `handed_over_entries` as `"<kind>/<source>/<name>"`.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-server/tests/catalog_api.rs (a signed-in admin, a git_http repo on 127.0.0.1)
#[tokio::test] async fn an_admin_adds_a_source_and_sees_its_entries() { /* POST, wait for latest sync ok, GET /catalog/skills lists it */ }
#[tokio::test] async fn people_who_are_not_admins_are_forbidden() {}
#[tokio::test] async fn sources_never_answer_their_token() { /* POST with token; GET, list, PATCH and syncs/latest bodies lack it */ }
#[tokio::test] async fn invalid_sources_are_refused_per_field() { /* ssh URL, "--x" ref, "../" folder, unknown kind, name "environments" -> 422 with fields */ }
#[tokio::test] async fn apply_moves_an_update_to_environments() { /* new commit, sync, entry pending; apply; applied revision changed */ }
#[tokio::test] async fn a_running_sync_conflicts() {}
#[tokio::test] async fn obot_urls_become_catalog_sources() {
    // "https://github.com/obot-platform/mcp-catalog" -> url https://github.com/obot-platform/mcp-catalog.git, no ref;
    // ".../mcp-catalog/release" -> ref "release"; "https://git.example.com/a/b.git/dev" -> ref dev; "ssh://..." -> 422
    // (sources are added with a sync that will fail offline: only the source rows are checked here)
}
#[tokio::test] async fn entries_show_files_and_serve_them() {}
#[tokio::test] async fn quarantine_and_lift() { /* 409s for the wrong order; entry shows reason, who, when */ }
#[tokio::test] async fn registry_credentials_never_answer_the_password() {}
// crates/sekisho-store/tests/people.rs
#[tokio::test] async fn offboarding_hands_over_catalog_entries() {}
#[tokio::test] async fn offboarding_without_a_new_owner_is_refused_for_entry_owners() {}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test catalog_api && cargo test -p sekisho-store --test people`
Expected: compile errors, then failures.

- [ ] **Step 3: Implement the routes and the offboarding change**

- [ ] **Step 4: Run every test**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Docs**

- `docs/catalogs.md` (new): sources and their kinds; what each kind reads
  (Obot's YAML and `.obotcatalogs`, Sekisho's format with an example of
  each kind, skills, marketplaces and plugins, APM bundles and the hash
  check, prompts); sync, the first sync applying itself, apply, refused
  and removed entries; exact versions and image digests; agent cards;
  hidden characters; limits; credentials, `allow_private_network` and
  registry credentials; importing Obot catalogs; owners; quarantine and
  what it does today (environments keep listing; the gateway part comes
  with MCP and A2A routes). Every status, field and limit from the code.
- `docs/api.md`: every new route in the table, linking `catalogs.md`
  anchors.
- `docs/README.md`: the page in the table; catalogs leave the "doesn't
  exist yet" sentence (MCP servers and A2A agents still can't be called).
- `docs/people-and-sign-in.md`: offboarding hands over catalog entries,
  and refuses without a new owner when the person owns any.
- `README.md`: nothing beyond the docs table if it lists pages.

- [ ] **Step 6: Commit**

```bash
git add crates/sekisho-server crates/sekisho-store/src/offboarding.rs crates/sekisho-store/tests/people.rs docs/catalogs.md docs/api.md docs/README.md docs/people-and-sign-in.md
git commit -m "feat(api): catalog sources, entries, quarantine and registry credentials; offboarding hands over entries"
```

