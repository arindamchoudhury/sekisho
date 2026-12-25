# Task 9 report: admin changes, part 1

Status: DONE_WITH_CONCERNS (small ones, at the end). Nothing is committed or staged.

## What was built

- **Core** (`sekisho-core/src/audit.rs`): `EVENTS` has the new events of the brief and no longer the five nothing
  writes (`group.updated`, `budget.updated`, `agent.deleted`, `key.rotated`, `key.limits_changed`).
- **Store**: `audit/change.rs` (new) has `change_event`, `record_change` and the record types, each naming its fields.
  `insert_rows` replaces a `before`/`after` over 16,384 bytes by `{"dropped": true, "bytes": n}`. The functions of
  `users`, `groups`, `keys`, `key_limits`, `agents`, `agent_keys`, `tool_grants`, `budgets`, `offboarding`,
  `setup_links`, `signing_keys` and `catalog/syncs` take a trailing `ctx` and record in the change's transaction,
  comparing under the lock they take. New: `update_user`, `update_agent` (a whole `PATCH` in one transaction),
  `create_invited_account`, `reset_local_account`, `delete_local_account`.
- **Auth**: `local.rs` uses those; `/setup` and the setup link record as `anonymous` with the client's address,
  `admin-link` as `system`. `Dex::put_connector` says whether it created the connector.
- **Server**: the handlers pass `AuditContext`; connectors go through the writer after Dex has answered;
  `api/audited.rs` (new) has `AUDITED` and `ELSEWHERE`, held against the router and `EVENTS` by
  `tests/audit_coverage.rs`.
- **Hooks**: `agent_key.used`, `delegated_token.used` and `a2a.call` are `debug`; the `key_limits.refused` lines are
  plain `warn` lines without the target.
- **Docs**: `audit.md` (`## Changes`), `agents.md`, `a2a-agents.md`, `environments-and-keys.md`,
  `people-and-sign-in.md`, `README.md`.

## Deviations and choices the brief leaves open

1. `local_account.deleted` is recorded each time the delete succeeds, `user.disabled` beside it only when the person
   wasn't disabled: a second try after a database failure must be able to record it.
2. `user.offboarded` is written only when offboarding changed something, so repeating it adds no row.
3. `user.updated` also holds `groups_added` and `groups_removed` in `details`, since `before`/`after` cut long lists.
4. A revoked key's row has the reason `revoked`; one that offboarding revokes has `offboarded`.
5. `set_admin` now takes the user's row `for no key update` to compare under a lock. It is still its own transaction.
6. `validate_description` (public) and `revoke_grant`'s `by` parameter went: the store validates in `update_agent`,
   and the actor is in the context.
7. A call that changes nothing no longer notifies the other replicas either, except `change_user`, which always does.
8. The store's `update_user` writes `agent.disabled`/`agent.enabled` for the ID of an agent, as the brief's "agents'
   twin". No route reaches that: the users `PATCH` answers 404 for an agent. (Corrected in fix round 1.)
9. Deleting a connector reads Dex's list first: 404 if it isn't there, 503 if Dex can't be asked, nothing changed.
10. `GrantRecord` has `definition_sha256`, so a record says which definition was approved.
11. `audited.rs` has a second table, `ELSEWHERE`, for the events no route of Task 9 writes (sign-in, probes, `/setup`,
    `admin-link`, or a later task). `tool_grant.stale` also comes from the catalog syncs, whose routes are
    `Pending(10)`; it is named there.
12. Five functions carry `#[allow(clippy::too_many_arguments)]` for the added `ctx`.
13. The store's log-capture test helper is now `tests/common/log.rs` (it reads the plain `warn` lines); the server's
    was unused and is deleted.
14. 513 call sites in tests and the testkit got the new argument, by script.

## Assertions whose meaning changed (none dropped)

- A rotation is one `agent_key.rotated`, no longer also `agent_key.created`.
- Two "no event" assertions turned around, as the brief wants: a person's own key now has `key.*` records, and a
  person joining or leaving a group is recorded like an agent.
- `agent.described` is `agent.updated`; `agent_group.joined`/`left` are `group.members_changed`.
- The `agent.created` count is 1, not 0: rows include the one of the test's set-up, a log capture began later.
- `tool.first_seen_read_only` is one row per probe with a list, not one line per tool.
- A grant's `entry` is the entry's path, not its UUID.
- Tests that count refusals or calls use `rows_but_changes` (testkit) or `sign_in_rows` (auth tests), which leave out
  the records of the test's own set-up.

## RED (WSL2, signatures plumbed, no record written)

- `cargo test -p sekisho-store --test admin_changes`: 2 passed, 23 failed; each on a missing row
  (`assertion left == right failed: local_account.created: [] left: 0 right: 1`), but
  `a_huge_state_is_dropped_not_lost` on the state stored whole and `a_rolled_back_change_leaves_no_row` on a key
  made although its record couldn't be. The two that passed are "writes nothing" tests, which can only fail later.
- `cargo test -p sekisho-auth --test local`: 16 passed, 3 failed (the three new ones, `local_account.created: []`).
- `cargo test -p sekisho-server --test people`: 19 passed, 2 failed (the two new ones: no `connector.*` row, no
  `user.admin_granted`).
- `cargo test -p sekisho-server --test audit_coverage`, against an `audited.rs` broken on purpose (an entry removed,
  one misspelt): 2 failed (`nothing writes [("key.created", 0)]`, and the list of missing routes), 2 passed.
- The new e2e test was written after the code; its RED is the store's and server's, not its own.

## GREEN (WSL2)

- While converting: server `audit_coverage` and `people` 25 passed; store `admin_changes`, `agent_keys`,
  `key_limits`, `offboarding`, `tool_grants` 81 passed.
- A run of auth, cli, hooks, mcp and server found 12 failures, all tests that counted every row and now also saw their
  own set-up's records (`device` 4, `oauth` 4, `api_refusals` 3, `agent_grants` 1). Fixed in the tests with the
  filters above. Two of them also check now that a refused `PATCH` or approval leaves no change record.

## Final verification (WSL2, on the final code)

- `cargo fmt --all --check`: exit 0. `cargo clippy --workspace --all-targets -- -D warnings`: exit 0.
- Workspace tests, all crates, run as two `cargo test` groups side by side: **1970 passed, 1 failed**, 272 ignored
  (the e2e suites among them). The failure is `a_loss_report_that_committed_late_is_not_counted_twice` (store
  `tests/audit.rs:1144`, `lost()` 1, expected 3). Neither the test nor `audit/writer.rs` is changed here. It is a
  timing race in the test: with several worker threads the writer can take the first record before the test has
  queued the other two, and the 1.2 s wait is then too short for the second batch. The same suite run alone right
  after: 26 passed, 0 failed.
- e2e, one fresh stack, image rebuilt offline from this tree, each suite once: `people` 14 passed, `audit` 4 passed
  (the new test included). `docker compose down -v`: exit 0.

## Files changed

`git status` lists them: about 90 files. New: `store/src/audit/change.rs`, `store/tests/admin_changes.rs`,
`store/tests/common/log.rs`, `server/src/api/audited.rs`, `server/tests/audit_coverage.rs`. Deleted:
`store/tests/common/audit.rs` (now `log.rs`), `server/tests/common/audit.rs`. No migration, no dependency,
`Cargo.lock` unchanged. `progress.md` and `task-9-brief.md` in the tree are the controller's, not this task's.

## Not tested

- End to end, only a key an admin revokes is read back from a running stack; the other events are proven in the
  store, auth and server tests. `docs/README.md` says so.
- The e2e suites `a2a`, `mcp`, `hosts`, `spend` and `scale` weren't run (not asked). The hooks' changes are log levels.
- Two admins changing the same thing at once: the comparison is under the row lock, but no test races it.

## Concerns

- The loss-report test above can fail again under a loaded run; it could wait for `lost()` to be 3 instead of a
  fixed time.
- A connector's change can be made at Dex and its record lost, if the queue is full or the process is killed before it
  is written. That is the brief's design; `docs/audit.md` says it.
- `/setup` and the setup link still set the admin mark after the password, in a transaction of its own (the brief).

## Fix round 1

### Findings

- **Important 1 (connector changed at Dex with no record): fixed.** `put` and `delete` in `api/connectors.rs` make the
  Dex call, submit the record and run `connector_deleted` on a task of their own. When Dex may have made the change
  and never answered, the record has the outcome `unknown` (`connector.created` when there was none before, else
  `connector.updated`; a delete then ends no sessions) and the answer is still 503.
  - `DexError` couldn't tell this apart, so it has a new variant, `NoAnswer`: our timeout, any failure tonic saw itself
    except a `tonic::ConnectError` (never sent), and the codes `Unavailable`, `DeadlineExceeded`, `Cancelled` and
    `Internal`. When in doubt it is `NoAnswer`, so a needless `unknown` record rather than a missing one.
  - RED also showed that a connection lost during a call was answered as 422 "Dex refused this connector's config".
    It is a 503 now.
  - The setup link's password goes through `use_link` in `local.rs`, on `on_task`: Dex, `use_up`, then `set_admin` in
    its own transaction, in the same lock order. An unanswered password is recorded as `unknown`; the link still works.
  - An admin's delete or reset of a local account that Dex didn't answer now says "the sign-in service didn't answer"
    instead of "nothing was changed", which could be untrue.
- **Important 2 (group lists cut too short): fixed.** `listed_within(list, max_bytes)` in core, counted on the escaped
  JSON; `listed` is it with 2,048 for everyone else. `idp_groups` has 14,000 bytes in each state, `groups_added` and
  `groups_removed` 1,536 each. The state's email and name are cut to 254 and 100 characters, as a provider's have no
  limit and could push the state over 16,384 bytes.
- **Minor 1, 6:** `docs/agents.md` corrected. **Minor 2:** both events dropped from the users `PATCH` in `audited.rs`.
  `local_account.password_set`'s writer there is now the setup link's page only; it wrongly named `/setup` too.
  **Minor 5:** both module comments rewritten.
- **Minor 3:** the coverage test refuses `::post(` and the like, and any merged router it doesn't know.
  **Minor 4:** new `every_event_is_named_by_some_code`.
- **Minor 7:** code left, as told.
- **Minor 8:** `TestApp::call` in the server's tests compares the records of things done (not a failure, not the
  system's) before and after every call that isn't a `GET`, and fails if a 4xx added one. It covers every server test
  that goes through `call`. It leaves out the records that go through the queue (`connector.*`,
  `token.delegated_issued`), which could arrive late; `a_connector_change_dex_didnt_make_is_not_recorded` covers a
  refused connector change. No wrong record was planted to see the check fail. The refusal tests in hooks and MCP are not changed.
- **The flaky loss-report test:** only the test changed. It waits (at most 20 s) for `lost()` to be 3, then for the
  report to be held by the trigger on the server (`pg_stat_activity`), instead of 1.2 s and 1.5 s. The 4 s wait and
  both final checks, that `lost()` and the reported sum are still 4, stay.

### RED (WSL2, before the fixes)

`cargo test --no-fail-fast -p sekisho-store -p sekisho-auth -p sekisho-server --test admin_changes --test local --test
dex --test people -- idp_groups too_big hangs_up never_answer times_out lost_during a_connector_change`: 3 passed, 8
failed:

- `a_connector_changed_by_someone_who_hangs_up_is_recorded`: no `connector.created`.
- `a_connector_change_dex_never_answers_is_recorded_as_unknown`: `connector.created: []`.
- `a_password_set_by_someone_who_hangs_up_is_recorded`: the change wasn't finished.
- `a_password_dex_never_answered_for_is_recorded_as_unknown`: one row, not two.
- `a_connection_lost_during_a_change_is_no_answer`: `Invalid("gRPC Unknown: transport error")`.
- `a_silent_dex_times_out`: `Unreachable`, now wanted as `NoAnswer` for the password call (a changed expectation).
- `a_long_list_of_idp_groups_is_recorded_whole` and `no_identity_is_too_big_for_its_record` (store).

`a_connector_change_dex_didnt_make_is_not_recorded` passed before and after: it guards against recording too much.
`a_list_given_a_size_stays_within_it_escaped` (core) was written after the code, so it has no RED. The changes to the
coverage test and to `call` are checks on tests and have none either, except `the_reader_refuses_a_method_by_its_path`,
which must panic.

### GREEN and verification (WSL2, on the final code)

- The same command: 11 passed, 0 failed.
- The loss-report test alone: 10 of 10; beside 32 busy loops: 10 of 10. With the writer changed, in the WSL copy only,
  to rebuild a report instead of retrying it as it was, the test fails ("each loss is reported once", 15, expected 4).
- `cargo fmt --all --check`: exit 0. `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (a first run
  found one lint in `audit_coverage.rs`, fixed).
- `cargo test --no-fail-fast -p sekisho-core -p sekisho-testkit -p sekisho-store -p sekisho-auth -p sekisho-server
  -p sekisho-cli`: 1156 passed, 1 failed, `a_forwarded_link_stores_nothing_and_is_used_up` (server `connections`).
  The new check in `call` caused it: it flushed the audit writer, which ends the minute in which refusals are one row.
  It now reads the table without a flush. Only that test file changed after this run, so then only the server was run
  again: `cargo test --no-fail-fast -p sekisho-server`: 204 passed, 0 failed.
- Not run, as told: the whole workspace and e2e.

### Files changed in this round

`core`: `src/audit.rs`, `tests/audit.rs`. `store`: `src/audit/change.rs`, `src/audit/mod.rs` (a comment),
`src/users.rs`, `tests/admin_changes.rs`, `tests/audit.rs`. `auth`: `src/dex.rs`, `src/local.rs`, `src/oauth.rs`,
`src/revalidate.rs`, `tests/dex.rs`, `tests/local.rs`. `server`: `src/api/connectors.rs`, `src/api/local_accounts.rs`,
`src/api/audited.rs`, `src/api/agents.rs`, `src/api/agent_grants.rs`, `tests/people.rs`, `tests/audit_coverage.rs`,
`tests/common/mod.rs`. `testkit`: `src/fake_dex.rs`. `docs`: `audit.md`, `agents.md`.

### Left open

- `/setup` isn't on a task of its own (not in the finding). Someone who hangs up there can leave the first admin's
  password set at Dex with no admin made; doing it again works, and the account's creation is recorded.
- An admin's delete or reset of a local account that Dex never answered has no record until it is tried again and
  works. `docs/audit.md` says so.
- Someone with more than 14,000 bytes of groups (a few hundred) still has a cut list, with the number left out.
- The connector concern above still holds for a full queue or a killed process.
