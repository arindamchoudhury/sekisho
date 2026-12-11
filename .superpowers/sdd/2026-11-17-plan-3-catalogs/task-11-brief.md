### Task 11: Acceptance end to end

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs` (mount `git_http`, `registry`, `agents` and `github` on the mock, with `/_git/{repo}/commit` to commit JSON-described files and `/_registry/{repo}/{tag}` and `/_cards/{agent}` to change answers), `e2e/docker-compose.yml` (`SEKISHO_E2E_PLAIN_HTTP: "1"`), `crates/sekisho-e2e/src/lib.rs` (helpers)
- Create: `crates/sekisho-e2e/tests/catalogs.rs`
- Docs: `docs/README.md` (what isn't proven end to end), `docs/catalogs.md` (corrections), `README.md` (status paragraph), `.claude/CLAUDE.md` (status line)

Docs: as listed; this task proves what the earlier tasks documented.

**Interfaces:**
- Consumes: everything above; the e2e stack of plan 1d with the mock
  serving Git, a registry, agent cards and GitHub at
  `http://mock-model:8000`.

- [ ] **Step 1: Write the e2e tests**

```rust
// crates/sekisho-e2e/tests/catalogs.rs (#[ignore], run against the stack; sources on http://mock-model:8000 with allow_private_network)
#[tokio::test] #[ignore] async fn obot_catalogs_and_skills_appear() {
    // the first-hour story's step 2: an Obot catalog with npx, uvx, containerized and remote entries, plus a vmcp; a skills repo:
    // entries listed; the containerized one carries the mock registry's digest; refused entries listed with reasons
}
#[tokio::test] #[ignore] async fn an_update_reaches_environments_only_when_applied() {
    // environment lists the skill; commit a change; sync: GET entry shows pending, environment's catalog_status unchanged; apply: changed
}
#[tokio::test] #[ignore] async fn plugins_and_apm_bundles_sync() { /* a marketplace with a plain plugin and an APM bundle; then a tampered bundle commit is refused and the old revision stays */ }
#[tokio::test] #[ignore] async fn agent_cards_are_pinned_and_updates_wait() {}
#[tokio::test] #[ignore] async fn quarantine_marks_every_environment() { /* two environments list it; both show quarantined; a third can't add it; lift restores */ }
#[tokio::test] #[ignore] async fn a_toolkit_reaches_the_environments_that_list_it() {
    // a finops toolkit in a catalog source naming a server, a skill of a skills source and a prompt; two environments list it,
    // one also lists the server itself: `delivered` has it once; a toolkit commit adding a member waits for apply, then reaches both
}
#[tokio::test] #[ignore] async fn obot_virtual_servers_become_environments() {}
#[tokio::test] #[ignore] async fn git_mode_round_trip() { /* enable, environments appear, propose a change, merge on the mock, applied within 2 sync intervals */ }
```

- [ ] **Step 2: Build and start the stack**

Run: `docker compose -f e2e/docker-compose.yml up -d --build --wait`
(or the vendored offline build in `CLAUDE.local.md`).
Expected: every service healthy.

- [ ] **Step 3: Run the whole e2e suite twice**

Run: `cargo test -p sekisho-e2e -- --ignored --test-threads=1` (twice), then `docker compose -f e2e/docker-compose.yml down -v`.
Expected: every test passes both times (plan 1d's 56 plus this task's).

- [ ] **Step 4: Docs and status**

- `docs/README.md`: catalogs are proven end to end against a Git server,
  a registry and agents in the mock, not against GitHub, GitLab, Docker
  Hub, GHCR or real agents; Git mode's pull requests are proven against
  a mock of GitHub's API, not GitHub itself.
- `docs/catalogs.md`: correct anything the e2e run showed differently.
- `README.md`: the status paragraph says plan 3 is built.
- `.claude/CLAUDE.md`: the status line adds plan 3.

- [ ] **Step 5: Commit**

```bash
git add crates/sekisho-testkit crates/sekisho-e2e e2e/docker-compose.yml docs/README.md docs/catalogs.md README.md .claude/CLAUDE.md
git commit -m "test(e2e): catalogs, quarantine, Obot import and Git mode end to end"
```

Then the independent review of the whole range, as Global Constraints say.
