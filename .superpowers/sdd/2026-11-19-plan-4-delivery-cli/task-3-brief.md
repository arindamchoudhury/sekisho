### Task 3: env list and keys

**Files:**
- Create: `crates/sekisho-cli/src/commands/env.rs`,
  `crates/sekisho-cli/src/commands/keys.rs`
- Modify: `crates/sekisho-server/src/main.rs` (`env list`, `keys list`,
  `keys create`, `keys suspend|resume|revoke`)
- Test: `crates/sekisho-cli/tests/env_and_keys.rs`
- Docs: `docs/cli.md` (both commands, their table and `--json` output);
  `docs/environments-and-keys.md` (making a key with `sekisho keys
  create`, beside curl)

**Interfaces:**
- `sekisho env list [--json]`: name, description, models, and `*` beside
  each environment installed in the folder (from `.sekisho/lock.json`),
  with the tools that take their models from it (D216).
- `sekisho keys list [--env <env>] [--json]`; `sekisho keys create <env>
  --name <name> [--expires <RFC 3339 date or 30d>]` prints the token once
  on stdout, with a warning on stderr that it isn't stored; `sekisho keys
  suspend|resume|revoke <name or id> [--env <env>]` (a name must match one
  non-revoked key).

- [ ] **Step 1: Write the failing tests** (`env_list_shows_what_i_may_use`,
  `a_key_is_shown_once_and_never_stored`, `a_key_name_must_be_unique`,
  `expiry_accepts_days_or_a_date`).
- [ ] **Step 2: Run them to see them fail** (`cargo test -p sekisho-cli --test env_and_keys`).
- [ ] **Step 3: Implement** over the `me` routes.
- [ ] **Step 4: Run the tests** and clippy.
- [ ] **Step 5: Docs** as listed.
- [ ] **Step 6: Commit**

```bash
git add crates/sekisho-cli crates/sekisho-server/src/main.rs docs/cli.md docs/environments-and-keys.md
git commit -m "feat(cli): sekisho env list and sekisho keys"
```

