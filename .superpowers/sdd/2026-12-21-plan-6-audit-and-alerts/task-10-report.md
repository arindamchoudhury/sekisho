# Task 10 report: admin changes, part 2

Base `304490f`. Nothing is committed or staged. No new dependency, no new
migration.

## What was built

**Core and `change.rs`.** `EVENTS` gained the nine **+** events and lost
`model.updated` and `model.prices_changed`. `audit/change.rs` has a record
type for each state (provider, model, environment, access groups, source,
commit, registry credential, package registry, MCP settings, MCP client,
agent credential, Git mode, owner), each naming its fields one by one, and
`EnvironmentChange`, which compares the whole environments and not the cut
records.

**Providers and models.** `provider.updated` and `provider.key_replaced` are
two rows when both happened. A cloud identity given again writes nothing.

**Environments.** `before` is read under the row's `for no key update` lock.
A save that lost a race rolls back and is tried again, three tries in all,
then Conflict; `create_environment` is never tried again. The access groups
have a row of their own. A deletion locks the environment and then its keys,
revokes the keys, records them and the budgets, and deletes.

**Sources, syncs, entries.** `update_source` merges the patch under the lock.
`catalog_source.synced`, `catalog_source.applied`,
`catalog.entry_owner_changed` and both quarantine events are written as in the
table.

**Git mode.** Turned on in one transaction, through the `add_in` and
`update_in` that `add_source` and `update_source` share, in the brief's lock
order. Its source has no `catalog_source.*` rows. Turning it on again always
moves the source's `updated_at`, so the commit is read again (fix round 1, J1).

**Settings and credentials.** MCP settings, package registries and registry
credentials are read, compared and written under one advisory lock. MCP client
and agent credential changes lock the catalog entry.

**Issuer.** `PUT …/oauth-client` answers 400 to an issuer with a user name,
password, query or fragment.

**Backfill.** `audit/backfill.rs`, run in `serve` after `ensure_partitions`.
An error stops the start.

**Coverage.** `Audit::Pending` is gone. `setting.changed` is
`Writer::Pending(11)`, and the range starts at 11.

**Docs.** `docs/audit.md`, `catalogs.md`, `providers-and-models.md`,
`environments-and-keys.md`, `mcp.md` and `README.md`.

## The brief's tests

In `crates/sekisho-store/tests/admin_changes.rs`, under the names the brief
gives: every store test in its list. Its unnamed "one test per event family"
are:

- `a_providers_life_is_recorded`, `a_models_life_is_recorded`
- `an_environments_life_is_recorded`, `a_sources_life_is_recorded`
- `a_quarantine_and_its_lifting_are_recorded`, `git_modes_life_is_recorded`
- `a_registry_credentials_life_is_recorded`,
  `package_registries_are_recorded_one_by_one`,
  `new_mcp_settings_are_recorded`
- `an_agent_credentials_life_is_recorded`; MCP clients are in
  `deleting_a_replaced_mcp_client_records_the_current_one`

Added beyond the list:

- `a_provider_that_takes_the_cloud_identity_says_so`
- `a_url_saved_with_a_password_is_recorded_without_it`
- `a_save_that_keeps_losing_is_a_conflict`
- `a_new_path_in_git_is_stored_and_not_recorded`
- `a_sources_first_token_is_kept_and_recorded`
- `settings_changed_at_once_are_recorded_one_after_the_other`

Server:

- `tests/git_mode.rs`: `a_commit_records_only_the_environments_it_changed`;
  `a_proposal_opens_a_pull_request` checks that no row is written;
  `git_mode()` waits for `synced("environments", 1)`.
- `tests/connections.rs`: `an_issuer_with_credentials_is_refused`.
- `tests/audit_coverage.rs`: as the brief says.

e2e: `crates/sekisho-e2e/tests/audit.rs`, `a_quarantine_is_recorded`.

## RED

`cargo test -p sekisho-store --test admin_changes`, before the store code:
`could not compile sekisho-store (test "admin_changes") due to 75 previous
errors` (E0061 and E0599: the new `ctx` parameters and functions). The server
and e2e tests were written after the code they test, so they have no RED run.

Since a compile failure proves little, each lock, retry and marker was taken
out of the WSL copy in turn and its test run:

| Taken out | Test that then failed |
|---|---|
| The lock on the environment's row in a save | `a_save_racing_a_save_records_the_right_before` |
| The retry (one try) | `an_environment_made_meanwhile_…`, `a_save_whose_owner_changed_meanwhile_…`, `a_save_that_keeps_losing_is_a_conflict` |
| The check that the kept owner is still the owner | `a_save_whose_owner_changed_meanwhile_…` |
| The source's lock | `two_edits_of_a_source_at_once_both_stay` |
| The entry's lock when an MCP client is deleted | `an_mcp_client_deleted_while_it_is_replaced_…` |
| The environment's lock in a deletion | `a_key_or_budget_made_meanwhile_is_recorded_too` |
| The keys' lock in a deletion | the same |
| The settings' advisory lock | `settings_changed_at_once_…` |
| Git mode's single transaction | `git_mode_turns_on_whole_or_not_at_all` |
| The backfill's marker check | `the_backfill_runs_once_across_replicas` |
| "A token was given" as a change of a source | `a_sources_first_token_is_kept_and_recorded` |

The last two weren't caught at first. The backfill test passed without the
marker check, because the replicas never overlapped: it now holds both at the
marker's insert. No test gave a first token to a source without one: that test
is new.

## GREEN

All in WSL2.

| Command | Result |
|---|---|
| `cargo fmt --check` | Clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | Clean |
| `cargo test --workspace --no-fail-fast` | 2,027 passed, 0 failed, 273 ignored (the ignored ones include every e2e test) |

One workspace run, on the code as first handed over; the runs after the review
are under "Fix round 1". In it, `admin_changes` passed 68 of 68,
`audit_coverage` 6, `git_mode` 12 and the server's `connections` 6.

## Files changed

- `crates/sekisho-core/src/audit.rs`
- `crates/sekisho-store/src/`: `audit/{change,mod}.rs`, `audit/backfill.rs`
  (new), `budgets.rs`, `environments.rs`, `install.rs`, `models.rs`,
  `oauth_clients.rs`, `providers.rs`, `users.rs`,
  `catalog/{entries,git_mode,registries,sources,syncs}.rs`,
  `mcp/{agents,servers}.rs`
- `crates/sekisho-server/src/`: `main.rs`,
  `api/{audited,catalog_entries,catalog_sources,connections,environments,git_mode,mcp_settings,models,package_registries,providers,registry_credentials}.rs`
- `crates/sekisho-testkit/src/audit.rs`, `crates/sekisho-e2e/src/lib.rs`
- Tests in the auth, cli, e2e, gateway, hooks, mcp, server and store crates,
  mostly the new `ctx` argument
- The six pages in `docs/` named above

`obot_vmcps.rs` and the server's `catalog/{sync,git_mode}.rs` are in the
brief's list but needed no change: they already passed `ctx` on.

## Deviations and choices

- **URLs in records lose their user info, query and fragment** (`public_url`),
  since a row saved before these were refused can still hold a password.
- **`owner_email` is recorded beside `owner`** wherever a state has an owner.
- **`catalog_source.synced`'s "first" means no earlier sync was `ok`**, so a
  source whose first try failed still gets its record.
- **`provider.updated` and `provider.key_replaced` both show a changed
  credential kind** (since fix round 1, J2).
- **A Git mode source left without its `git_mode` row** (possible with the old
  two transactions) records `github_api_url: null`.
- **An unchanged save skips the key-limit check and the pruning**, as nothing
  changed. A new `git_path` alone isn't announced either.
- **`save_environment`'s race check runs before validation errors are
  returned**, so an error is never based on a stale read.
- **Deleting an MCP client that isn't there no longer announces a change.**
- **`account.disconnected` is listed for each route whose change can end
  connections**, which the brief's table doesn't mention.
- **e2e's `rows()` helper accepts `/`** in the value it looks up, for an
  entry's path.

## Not run or not proven

- The e2e suites, as instructed. The new e2e test compiles, but has never run.
- The backfill was tested on history rows that the tests insert with SQL, not
  on a database an older release filled.

## Concerns

- A replica still on the old version that quarantines something after the
  backfill leaves no audit record. The brief accepts this; it is in
  `docs/audit.md`.
- For whoever tests by editing the WSL copy: rsync puts back the older file
  times, so cargo can keep a build of the edited code. One run here failed that
  way. The final runs touched every source first.

## Fix round 1

The judge's ten findings (`task-10-review-judge.md`), all fixed, none disputed.
All runs in WSL2.

| Finding | What changed | Test |
|---|---|---|
| J1 | `enable_git_mode`: when `update_in` changed nothing, it moves the source's `updated_at` in the same transaction and reads the source again for its answer. `update_in` and `update_source` are as they were | Server, new: `the_same_settings_again_apply_the_same_commit_again` |
| J2 | `provider.updated`'s `after` is the saved row, with its credential kind | New: `a_provider_moved_with_another_kind_of_credential_is_recorded_as_saved` |
| J3 | `delete_agent_credential` locks the entry (`for no key update`) before its `delete` | New: `an_agent_credential_deleted_while_it_is_replaced_is_recorded_as_the_new_one` |
| J4 | Tests only | New: `new_scopes_or_one_new_default_are_recorded` (scopes and each of the three defaults, alone). `the_largest_environment_fits_a_record` fills scopes and all three defaults |
| J5 | An environment's description and notice show each control character as a space, then stop at 200 characters. `changed` is still decided on the whole texts | `the_largest_environment_fits_a_record`, extended |
| J6 | `budgets_of_environment` reads `for update of b`: environment, keys, budgets | New: `a_budget_deleted_meanwhile_is_not_the_environments` |
| J7 | `docs/audit.md`: the reason for an apply's refusal is only in its answer; the two rows say where a sync's refusals are | None asked |
| J8 | `docs/audit.md`: a handover by offboarding is in `user.offboarded` alone, in both rows | None asked |
| J9 | `docs/audit.md`: quarantines, their liftings and syncs have neither `before` nor `after` | None asked |
| J10 | Tests only | `a_sources_life_is_recorded` deletes a source with a tool grant; new: `an_apply_names_what_it_refused`. Both compare the whole `details` |

J5's test was reshaped: its environment has the longest name (63), its owner an
email of 254 four-byte characters, one of its two versions has texts of control
characters and the other of four-byte ones, and the lists' items are sized to
fill each list's room exactly (they are shorter than before, so there is less
left unused). The largest state measured is now 15,836 bytes, of 16,384.
`docs/audit.md` says that control characters are shown as spaces.

`catalog_source.synced` has no `refused` count, so its row only says that what
the sync refused is in its report.

### RED

On the code before the fixes:

- J1: `late never appeared` (`tests/git_mode.rs:132`), after the first apply had
  recorded `refused_environments: ["late"]`; the other 12 passed.
- J2: `left: ("key", "key")`, `right: ("key", "cloud_identity")`.
- J3: `it never waited for the lock`.
- J6: `environment.deleted` listed `deleted: environment, …` too.
- J5: with only the cleaning taken out, `{"bytes":16636,"dropped":true}`.

J4 and J10 found nothing wrong in the code, so their tests passed at once. The
behaviour was then taken out of the WSL copy, one piece at a time:

| Taken out | Test that then failed |
|---|---|
| `default_anthropic`, `default_openai`, `default_gemini` or `scopes` in `EnvironmentChange::of` (four runs) | `new_scopes_or_one_new_default_are_recorded` and `the_largest_environment_fits_a_record`, each time |
| The entry's lock in `delete_agent_credential` | J3's |
| `for update of b` | J6's |
| The saved credential kind | J2's |
| `tool_grants` (0) | `a_sources_life_is_recorded` |
| `refused` (0); `refused_entries` (empty) | `an_apply_names_what_it_refused`, each time |

### GREEN

On the final code, every source touched first:

| Command | Result |
|---|---|
| `cargo fmt --check` | Clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | Clean |
| `cargo test -p sekisho-store -p sekisho-server --no-fail-fast` | 618 passed, 0 failed, 0 ignored. `admin_changes` 73 of 73, `git_mode` 13 of 13 |

The whole workspace and the e2e suites weren't run in this round.

### Files changed

- `crates/sekisho-store/src/`: `audit/change.rs`, `budgets.rs`, `providers.rs`,
  `catalog/git_mode.rs`, `mcp/agents.rs`
- `crates/sekisho-store/tests/admin_changes.rs`,
  `crates/sekisho-server/tests/git_mode.rs`
- `docs/audit.md`
