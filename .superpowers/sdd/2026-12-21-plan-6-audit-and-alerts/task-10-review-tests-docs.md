# Plan 6, Task 10: review of tests and docs

Reviewed: the working tree on base `304490f`, read only. No test, build or e2e
run was made for this review: every claim comes from reading the code. The one
thing computed is the size in finding 1. Paths are under `crates/` unless they
start with `docs/`.

**Counts: 0 Critical, 1 Important, 5 Minor.**

## Findings

### 1. Important: no test sees an environment's OAuth scopes in a record

`sekisho-store/tests/admin_changes.rs:1896` (`huge`, `scopes: None` at 1925),
and the environment tests from 1741 on.

- Every environment in this file has `scopes: None`. The only assertion about
  the field is `"scopes": []` (line 1775). No other test file reads an
  `environment.updated` record's scopes.
- Whether a save is stored is decided by `before.spec == spec`
  (`sekisho-store/src/environments.rs:876`), but whether it is recorded is
  decided field by field in `EnvironmentChange::of`
  (`sekisho-store/src/audit/change.rs:565-583`). A field missing there is saved
  with no record.
- **Broken code that passes:** delete the line
  `("scopes", narrowed_scopes(before) != narrowed_scopes(after))`, or make
  `narrowed_scopes` return an empty list. An admin who widens an MCP server's
  scopes from `[read]` to `[read, write]` then leaves no record at all. The one
  test that changes only scopes,
  `connections_a_sync_ends_name_the_admin_who_started_it`
  (`sekisho-server/tests/git_mode.rs`), checks only `account.disconnected`.
- `default_anthropic` and `default_gemini` have the same gap: they are null in
  every record a test reads.
- `the_largest_environment_fits_a_record` is weaker than its name for the same
  reason. The comment on `huge` says "as much as it can hold in each field",
  but scopes and two of the three defaults are empty. Removing the 1 KiB cap on
  scopes still passes.
- With those fields filled, the test's own kind of values come to about 15.7 to
  16.1 KB of the 16,384-byte limit, so it should still pass. The true extreme
  (200 control characters in both texts, and a 254-character email of 4-byte
  characters) comes to about 16.6 KB and would be dropped. So "together they
  always fit one" (`change.rs`, above `ENV_MODELS_MAX_BYTES`) is not quite
  true. That case is not realistic; the missing fields are the finding.

**Fix:** one test that changes only a server's scopes and reads `changed`,
`before` and `after`; and scopes and all the defaults in `huge`.

### 2. Minor: two counts are only ever checked at zero

- `admin_changes.rs:2506`: `catalog_source.deleted` is only checked with
  `"tool_grants": 0`. A constant 0 there passes. `docs/audit.md` promises the
  number of tool approvals that went.
- `admin_changes.rs:2588` and `2692`: `catalog_source.applied` is only checked
  with `"refused": 0` and `"refused_entries": []`. Leaving `applied.refused`
  out of the record passes. `tests/catalog.rs` has applies that refuse an entry
  (from line 1286 on), but reads only their reports. The brief asks for the
  count and the paths of all three lists.

### 3. Minor: `no_secret_reaches_an_admin_record` doesn't look for the new ciphertexts

`admin_changes.rs:3841`. The test searches the whole row
(`row_to_json(a)::text`), so it covers every column. It gives, replaces and
removes all six kinds of secret the brief names, and looks for each in plain
text, as a hash, in hex and in base64.

`sealed`, though, holds only `signing_keys.seed_ciphertext`. The sealed provider
key, source token, registry password, client secret, header value and GitHub
token are never read back. A `SourceRecord` that gained the `sealed_token`
column would pass, although `change.rs` says that no state has a ciphertext.
The brief doesn't ask for this by name.

### 4. Minor: the docs say an owner change is recorded where offboarding doesn't

`docs/audit.md`, the rows for `environment.updated` ("or gets a new owner") and
`catalog.entry_owner_changed` ("A catalog entry gets a new owner").

Offboarding gives environments and entries a new owner with plain updates
(`sekisho-store/src/offboarding.rs:233` and `:247`) and writes neither event:
only `user.offboarded`, and `key.revoked` or `agent_key.revoked`. Someone who
follows an entry's owner by `catalog.entry_owner_changed` misses that change.

It is Minor because the `user.offboarded` row on the same page says that `after`
lists what was handed over. One clause in the two rows would do: offboarding is
recorded as `user.offboarded` alone.

### 5. Minor: the list of records without `before` and `after` is out of date

`docs/audit.md`, "Before and after": "Some records have neither, because
`details` says it all: joining a group, getting a level, and what happens to a
local account's password and links."

This change adds three more: `catalog.entry_quarantined`,
`catalog.entry_quarantine_lifted` and `catalog_source.synced`. All three have
only `details` (`a_sync_is_one_record_with_counts` checks that for the sync).
The sentence reads as the full list.

### 6. Minor: the docs mix up what an apply refuses and what a sync refuses

`docs/audit.md:239`, the `catalog_source.applied` row ("How many entries were
updated, removed and refused, and their paths"), and `docs/audit.md:546-549`, a
new sentence: "`catalog_source.applied` names the entry; the answer to the
apply, or the sync's report, gives the reason."

The record holds only what the apply itself refused: `Applied.refused`, filled
in `apply_in` (`sekisho-store/src/catalog/syncs.rs`). The sync's report holds
only what the sync refused: it is stored before the apply, and neither
`apply_in` nor `apply_source` adds to it.

- **An apply's refusal:** an admin reads in the audit that an apply refused a
  toolkit, and looks in the sync's report for the reason, as the docs say. It
  isn't there. Only the answer to the apply had it.
- **A sync's refusal:** a source's first sync takes two entries and refuses
  three invalid files. Its record says `"refused": 0`, while its report lists
  three under `refused`. `catalog_source.synced` doesn't count them either.

**Fix:** drop "or the sync's report", and say that a sync's own refusals are
only in its report.

## The brief's tests

"Yes" means that the test exists, covers the cases in the brief's parentheses,
and would fail if the behaviour were wrong.

| Test | Verdict |
|---|---|
| One test per event family (row, actor, target, `before`, `after`) | Yes, but for the environment's scopes and two defaults (finding 1) and two counts (finding 2) |
| `a_change_that_changes_nothing_writes_nothing` | Yes. The cloud identity given again is in `a_provider_that_takes_the_cloud_identity_says_so` instead |
| `a_replaced_secret_is_recorded_though_nothing_else_changed` | Yes, all six, each with `before` equal to `after` |
| `new_access_groups_have_a_row_of_their_own` | Yes |
| `a_group_list_longer_than_the_environments_share_is_whole_there` | Yes |
| `the_largest_environment_fits_a_record` | Partly (finding 1) |
| `a_change_past_a_lists_cut_names_what_changed` | Yes, a tool and a dropped list |
| `a_save_racing_a_save_records_the_right_before` | Yes, waits on the lock |
| `an_environment_made_meanwhile_is_a_conflict_for_a_create_and_an_update_for_a_put` | Yes |
| `a_save_whose_owner_changed_meanwhile_keeps_the_new_owner` | Yes, `PUT` and Git mode |
| `two_edits_of_a_source_at_once_both_stay` | Yes |
| `a_sync_that_finds_nothing_new_is_not_recorded` | Yes |
| `a_failed_sync_is_not_recorded` | Yes |
| `a_sync_is_one_record_with_counts` | Yes |
| `a_first_sync_records_its_apply` | Yes |
| `an_apply_is_recorded` | Yes, but for refusals (finding 2) |
| `an_entry_newly_missing_is_recorded_once` | Yes |
| `the_largest_apply_keeps_its_counts` | Yes, a source's and Git mode's; the source's refused list stays empty |
| `an_entrys_new_owner_is_recorded` | Yes |
| `deleting_a_replaced_mcp_client_records_the_current_one` | Yes, and it checks that the connection keeps the old client |
| `an_mcp_client_deleted_while_it_is_replaced_is_recorded_as_the_new_one` | Yes |
| `git_mode_turns_on_whole_or_not_at_all` | Yes |
| `deleting_an_environment_records_its_keys_and_budgets` | Yes, all the cases |
| `a_key_or_budget_made_meanwhile_is_recorded_too` | Yes, both |
| `deleting_an_entry_keeps_its_quarantine_records` | Yes |
| `the_backfill_runs_once_across_replicas` | Yes; both replicas are past their first read before either writes |
| `the_backfill_makes_old_months` | Yes |
| `no_secret_reaches_an_admin_record` | Yes for the six kinds, in every column; not for ciphertexts (finding 3) |
| Server: `a_commit_records_only_the_environments_it_changed` | Yes, with no `catalog_source.*` row |
| Server: `an_issuer_with_credentials_is_refused` | Yes |
| Server: a proposal writes no row | Yes, in `a_proposal_opens_a_pull_request` |
| Server: `git_mode()` waits for `synced("environments", 1)` | Yes |
| Server: `audit_coverage` | Yes; `Audit::Pending` is gone and pending tasks are 11 to 17 |
| e2e: `a_quarantine_is_recorded` | Read only, not run. No mistake found: both calls answer 200, as `catalogs.rs` expects, and it covers the admin, entry, revision and marker |

## Checked, with nothing to report

- **Changed older tests.** Outside `admin_changes.rs` the changes to existing
  tests are the new `ctx` argument and formatting. No assertion was removed or
  loosened, apart from the coverage test's pending range, as the brief asks. In
  `admin_changes.rs`, the older tests moved and grew.
- **`CHANGES` in the testkit.** Every event the new prefixes match is a change,
  so no call or refusal is hidden from the tests that use `rows_but_changes`.
- **The coverage table.** The source routes can't reach Git mode's source, since
  `SourceName::parse` refuses `environments`. So they rightly don't list
  `git_mode.*`.
- **Races in the tests.** The lock tests wait for the lock itself, not for a
  time. `obot_urls_become_catalog_sources` starts real syncs of GitHub in the
  background, and one that finished during a refused call would now fail that
  call's check. The window is a few milliseconds, so it is not a finding.
- **Docs.** Links and anchors resolve, there are no links to private notes, and
  there are no plan, task or decision numbers in `docs/` or `README.md`. The
  other sentences checked against the code are true.

While listing the folder I saw the first finding of `task-10-review-plan.md` (a
`PUT` of the same Git mode settings may no longer apply the commit again). It
isn't counted here. The tests couldn't catch it: `git_modes_life_is_recorded`
records the second sync directly and never goes through the `PUT`.
