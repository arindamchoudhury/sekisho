### Task 5: Catalogs in the store

**Files:**
- Create: `crates/sekisho-store/migrations/0009_catalogs.sql`, `crates/sekisho-store/src/catalog/mod.rs`, `src/catalog/sources.rs`, `src/catalog/syncs.rs`, `src/catalog/entries.rs`, `src/catalog/registries.rs`
- Modify: `crates/sekisho-store/Cargo.toml` (`sekisho-catalog`), `src/lib.rs`, `src/notify.rs` (`ChangeKind::Catalog`)
- Test: `crates/sekisho-store/tests/catalog.rs`

Docs: none (nothing reaches the API until Task 7).

**Interfaces:**
- Consumes: Tasks 1–3's names, `EntrySpec`, `CheckedEntry`, `Refusal`,
  `Warning`, `ObotVmcp`; `SecretBox`.
- Produces (`sekisho_store`):
  - Tables (0009): `catalog_sources` (id, name unique, kind, url,
    git_ref, folder, username, sealed_token, allow_private_network,
    added_by → users, applied_commit, created_at, updated_at,
    next_sync_at, claimed_until); `catalog_syncs` (id, source_id →
    cascade, started_at, finished_at, commit, outcome `ok|unchanged|failed`,
    error, report jsonb, applied_at); `catalog_entries` (id, source_id →
    restrict, kind, name, owner_id → users, applied_revision_id,
    latest_revision_id, latest_sync_id, removed_at, quarantined_at,
    quarantine_reason, quarantined_by, created_at; unique (source_id,
    kind, name)); `catalog_revisions` (id, entry_id → cascade, commit,
    digest, spec jsonb, applied_at, created_at; unique (entry_id,
    digest)); `catalog_revision_files` (revision_id → cascade, path,
    sha256 → catalog_blobs, size, executable; pk (revision_id, path));
    `catalog_blobs` (sha256 bytea pk, bytes bytea); `catalog_quarantines`
    (id, entry_id → cascade, reason, quarantined_by, quarantined_at,
    lifted_by, lifted_at); `registry_credentials` (host pk, username,
    sealed_password, updated_at).
  - `NewSource { name: SourceName, kind: SourceKind, url: SourceUrl,
    git_ref: Option<GitRef>, folder: Folder, username: Option<String>,
    token: Option<String>, allow_private_network: bool }`; `SourcePatch`
    (each field optional; `token: Option<Option<String>>` clears with
    `Some(None)`); `Source { id, name, kind, url, git_ref, folder,
    username, has_token: bool, allow_private_network, added_by,
    applied_commit, latest_sync: Option<SyncSummary>, pending: bool,
    syncing: bool }`.
  - `Store::add_source(&self, &SecretBox, NewSource, actor: Uuid) ->
    Result<Source>` (Conflict on a taken name; `next_sync_at = now`);
    `update_source(&SecretBox, &SourceName, SourcePatch)`; changing `url`
    needs the token again unless the source has none, as providers do
    (D69); `delete_source(&SourceName)` (cascades its entries and
    revisions); `get_source`, `list_sources`;
    `source_token(&SecretBox, &SourceName) -> Result<Option<String>>`.
  - `Store::claim_due_source(now, lease: Duration) ->
    Result<Option<SourceName>>` and `claim_source(&SourceName, now,
    lease) -> Result<bool>` (one replica per source: `update … set
    claimed_until = now + lease where (claimed_until is null or
    claimed_until < now) … returning`).
  - `SyncRecord { commit: Option<String>, started_at, finished_at,
    outcome: SyncOutcome /* Ok(SyncFound) | Unchanged | Failed(String) */
    }`; `SyncFound { entries: Vec<FoundEntry>, refused: Vec<Refusal>,
    warnings: Vec<Warning>, vmcps: Vec<ObotVmcp>, environments:
    serde_json::Value /* Task 10's report */ }`; `FoundEntry { kind,
    name, spec: EntrySpec, digest: String, files: Vec<TreeFile> }`.
    `Store::record_sync(&SourceName, SyncRecord, next_sync_at) ->
    Result<SyncReport>`: in one transaction, blobs inserted `on conflict
    do nothing`, entries created (owner = the source's `added_by`) or
    found, a revision per new digest, each found entry's
    `latest_revision_id` and `latest_sync_id` set, the sync row with the
    report (refused, warnings, vmcps, which entries are new, updated,
    unchanged, missing). If the source has no `applied_commit`, the sync
    is applied in the same transaction (`apply_in`). Releases the claim.
    Never stores the token. (`delete_source`'s `in_use` refusal needs
    Task 8's `environment_entries`, so Task 8 adds it and its test.)
  - `Store::apply_source(&SourceName, now) -> Result<Applied { updated:
    Vec<(EntryKind, EntryName)>, removed: Vec<(EntryKind, EntryName)> }>`:
    the latest `ok` sync's entries get `applied_revision_id =
    latest_revision_id` (revision `applied_at = now` where null); entries
    not in that sync's found or refused lists get `removed_at`; an entry
    found again loses `removed_at`; `applied_commit` and the sync's
    `applied_at` set. Notifies `Catalog` and `Environments`. Conflict when
    there is no `ok` sync.
  - `EntryKey { kind: EntryKind, source: SourceName, name: EntryName }`;
    `Entry { id, key, owner, applied: Revision, pending: Option<Revision>,
    removed_at, quarantine: Option<Quarantine> }`; `Revision { id, commit,
    digest, spec: EntrySpec, applied_at, files: Vec<FileMeta> }`;
    `FileMeta { path, sha256: String, size: u64, executable: bool }`.
    `Store::list_entries(Option<EntryKind>) -> Result<Vec<Entry>>` (files
    left empty), `get_entry(&EntryKey)`, `resolve_entry(kind, &EntryRef)
    -> Result<Uuid, ResolveError /* NotFound | Ambiguous(Vec<SourceName>)
    */>`, `entry_file(&EntryKey, path) -> Result<Vec<u8>>` (applied
    revision), `blob(sha256) -> Result<Vec<u8>>`.
  - `Store::set_entry_owner(&EntryKey, owner: Uuid)` (enabled user, else
    Validation on `owner`); `quarantine(&EntryKey, reason: &str, actor,
    now)` (Conflict if quarantined; reason 1–500 characters) and
    `lift_quarantine(&EntryKey, actor, now)` (Conflict if not), each
    writing `catalog_quarantines` and notifying `Catalog`.
  - `Store::environment_catalog(env_id) -> Result<Vec<EnvEntry>>` for
    plan 5 and Task 8: each listed entry with its applied revision,
    `quarantined` and `removed` flags.
  - `Store::set_registry_credential(&SecretBox, host, username, password)`,
    `delete_registry_credential(host)`, `registry_hosts() -> Vec<(String,
    String /* username */)>`, `registry_credential(&SecretBox, host) ->
    Option<(String, String)>`. Hosts are lowercase `host[:port]`.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/sekisho-store/tests/catalog.rs (each test its own postgres:18 via sekisho-testkit)
#[tokio::test] async fn a_source_is_added_with_a_sealed_token() { /* has_token true; the row's bytes don't contain the token */ }
#[tokio::test] async fn a_first_sync_applies_itself() { /* entries' applied == latest; applied_commit set; owner = adder */ }
#[tokio::test] async fn a_later_sync_waits_for_apply() {
    // second sync with a changed skill: applied stays the first revision, pending is the new one, source.pending true;
    // apply -> applied is the new one, revision applied_at set
}
#[tokio::test] async fn refused_and_removed_entries_keep_their_revision() {
    // sync 2 refuses "a" and drops "b": after apply, "a" keeps revision 1 (not removed), "b" keeps revision 1 with removed_at
}
#[tokio::test] async fn an_unchanged_digest_makes_no_revision() {}
#[tokio::test] async fn identical_files_are_stored_once() { /* two skills sharing a file -> one blob row */ }
#[tokio::test] async fn only_one_replica_claims_a_source() { /* two concurrent claim_source -> one true */ }
#[tokio::test] async fn a_failed_sync_changes_no_entry() {}
#[tokio::test] async fn bare_references_resolve_or_name_the_sources() { /* same skill in two sources -> Ambiguous([a, b]); "pdf@a" resolves */ }
#[tokio::test] async fn quarantine_is_kept_with_its_history() { /* quarantine, lift, quarantine again: three history rows with actors */ }
#[tokio::test] async fn owners_must_be_enabled_users() {}
#[tokio::test] async fn registry_passwords_are_sealed() {}
#[tokio::test] async fn sync_reports_never_hold_the_token() { /* record a Failed whose message the caller built; the stored report has no token */ }
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-store --test catalog`
Expected: compile errors.

- [ ] **Step 3: Write migration 0009 and the store functions**

Lock order as everywhere: users, then sources, then entries. `record_sync`
takes the source's row `for update`.

- [ ] **Step 4: Run every store test**

Run: `cargo test -p sekisho-store`
Expected: PASS (Docker Desktop running).

- [ ] **Step 5: Commit**

```bash
git add crates/sekisho-store Cargo.lock
git commit -m "feat(store): catalog sources, syncs, entries, revisions and quarantine (migration 0009)"
```

