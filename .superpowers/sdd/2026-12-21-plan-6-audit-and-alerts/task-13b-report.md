# Task 13b report: the auditor role and audit keys

Status: DONE_WITH_CONCERNS (at the end). Steps 1 to 7 are built. Step 8 (review, WSL2, e2e, commit) is not.
Nothing is committed or staged.

## What was built

- **Core**: `access.rs` (`is_auditor`), `audit_keys.rs` (new: the ID, the token, its making and parsing), `keys.rs`
  (the code both kinds of key share), `audit.rs` (the actor and credential kinds, `Actor::audit_key`, four events).
- **Store**: migration `0031_auditors_and_audit_keys.sql`; `audit_keys.rs` (new: make, list, find, revoke);
  `users.rs` (`UserChange`, the mark, its events), `offboarding.rs` (`audit_keys_made`), `audit/change.rs`.
- **Server**: `auth.rs` (`Caller.auditor`, `AuditCaller`, `require_audit_reader`, `still_stands`, the ID of an audit
  key that is refused elsewhere); `api/audit_keys.rs` (new: three routes); `api/mod.rs` (the router `audits`, the
  context of a key); `api/{audit,audit_export,audited,users,local_accounts,me,groups,keys}.rs`; `config.rs` and
  `app.rs` (`SEKISHO_AUDITOR_GROUPS`); `main.rs` (a help text).
- **Testkit**: `audit_key.` in `CHANGES`.
- **E2e** (`tests/audit.rs`): `an_audit_key_reads_the_audit_and_the_gateway_refuses_it`,
  `an_auditor_exports_the_audit`. They compile; they have not been run.
- **Docs**: `audit.md` (new "Audit keys", the loop, the tables), `people-and-sign-in.md` (new "Admins and auditors"),
  `api.md`, `running.md`, `agents.md`, `cli.md`, `docs/README.md`, `README.md`.

## RED and GREEN

| Step | RED | GREEN |
|---|---|---|
| 1, core | Didn't compile: 18 errors (`is_auditor` 7, `parse_audit_token` 6, `generate_audit_key` 4, `AuditKeyId` 1) | `cargo test -p sekisho-core`: all pass |
| 2, store | The partition test: `new row for relation "audit_events_y2026m12" violates check constraint "audit_events_actor_kind_check"`. The others didn't compile (functions and types missing) | `cargo test -p sekisho-store`: 452 passed, 0 failed |
| 3, the role | Config test: `left: []`. Agent into an auditor group: 204, not 422. Three tests: 400 "unknown field `auditor`". `an_auditor_changes_and_reads_nothing_else`: `me.auditor` was null | The five test binaries: 0 failed |
| 4, audit keys | All 9 of `tests/audit_keys.rs` failed: 404 where 201 (200 for the list) was expected | 9 passed |
| 5, bookkeeping | `every_event_has_a_writer`: "nothing writes [audit_key.created, audit_key.revoked, user.auditor_granted, user.auditor_revoked]" | `audit_coverage` 6 passed; all of `sekisho-server`: 263 passed, 0 failed |
| 6, e2e | None: not run | Compiles |

## Final run, on Windows, on the final code

| Command | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` (the Makefile's) | clean |
| `cargo test -p sekisho-core -p sekisho-store -p sekisho-server -p sekisho-cli -p sekisho-testkit --no-fail-fast` | **1152 passed, 8 failed**, 0 ignored |
| `cargo test -p sekisho-e2e --no-run` | compiles |

**The 8 failures** all say `Db(PoolTimedOut)`: seven while the test kit migrates a new database (`migrate:
Db(PoolTimedOut)`, `sekisho-testkit/src/lib.rs:200`), one in the middle of a test (`tests/mcp.rs:1154`).

- server `agents`: `an_agents_key_takes_limits_shows_them_and_rotating_copies_them`
- store `key_limits`: `limits_are_stored_and_read_back_by_id`, `null_and_an_empty_list_are_stored_apart`,
  `a_model_the_environment_doesnt_list_is_refused`,
  `a_toolkit_version_that_takes_a_key_past_its_cap_keeps_the_last`
- store `mcp`: `checks_are_retried_and_a_real_challenge_stays`
- store `people`: `migrated_owners_become_users`, `environment_owner_defaults_to_the_creator`

What was looked at:

- The error means that no connection could be had from the pool for 30 s. The first connection had worked, and
  migration 0031 runs on one that is already held, so a slow migration doesn't give this error. The test kit replaces
  a container whose port doesn't answer only at the first connection, not after it.
- All 8 have passed on this code: the `agents` one in the whole `sekisho-server` suite before the final run (263
  passed, 0 failed), and the seven store ones in a run of the whole `sekisho-store` suite afterwards, made as a
  diagnosis (452 passed, 0 failed). Between those runs only docs and one comment changed. Nine more runs of `key_limits` gave 162
  passed, 0 failed.
- 2,560 plain connections to 64 new `postgres:18` containers, without Sekisho's code, all worked, so the fault wasn't
  reproduced outside the tests either. The clocks of Windows and Docker agreed.
- Another session's e2e stack was running in the same Docker Desktop all the time. `docs/testing-on-wsl.md` and the
  state log know the same error from before this task, from Docker Desktop's port publishing and from a clock.

So it looks like Docker Desktop on this machine and not like this change, but **the cause isn't proven**, and the
commit before this task was not run to compare.

Since that run began, only this report and the wording or wrapping of three docs pages changed (`docs/README.md`,
`docs/people-and-sign-in.md`, `docs/agents.md`). `git diff` and the new files add no CR. `Cargo.lock` is unchanged.
Every changed line of the agentgateway `1.8.1-3` pin bump is still in the diff as it was. Every link and anchor
between `README.md` and `docs/*.md` was checked by a script: none broken.

## The SIEM loop

The block in `docs/audit.md` was taken out of the page and run in bash against a small **stub** server, not Sekisho,
with the server, the key's path and the 60 s waits changed. It pulled three pages and kept the cursor, and stopped
with exit 1 on a 401, on a 400 and on a file with another token. A page cut short with status 200 and a 503 were each
printed and tried again with the same cursor. **The run by hand against the e2e stack, which the brief asks for, was
not done**: this task may not start the stack.

## Deviations and readings

1. `create_audit_key` answers `NotFound` when its maker doesn't exist. The brief says nothing of it.
2. Someone already disabled for whom offboarding has nothing left to end still leaves no `user.offboarded` record, as
   before, so the count isn't on the record then. The answer has `audit_keys_made` all the same.
3. The "elsewhere" part of `an_auditor_changes_and_reads_nothing_else` is in two places: another person's agent and
   keys are in that test; `GET /api/v1/grants/pending` is in `agent_grants.rs`
   (`pending_requests_show_only_to_the_entrys_owner_and_to_admins`), which has a waiting request.
4. The audit tests' shared helpers moved to `sekisho-server/tests/common/audit.rs`, a new file the brief doesn't list,
   since `audit_api.rs` and `audit_keys.rs` both use them.
5. `require_audit_reader` also records a 403 that a handler gives an audit key, as for a person. No handler gives one
   today.
6. `sekisho-store/tests/people.rs` needed no change. Beyond the list, `api/keys.rs` changed (`state_name` is visible to
   `api/audit_keys.rs`), and one comment in `sekisho-store/tests/audit_query.rs`.
7. The docs have a section of their own for the two roles ("Admins and auditors" in `people-and-sign-in.md`), which
   the other pages link to, in place of a sentence in "People".
8. The page says how the loop treats a cut page (`HTTP 000`), which the brief's list of notes doesn't mention.
9. The Makefile's lint flags have `--locked` and no `--all-features`; both forms were run.

## Concerns

1. **The final run had 8 failures** (above), whose cause isn't proven. The whole run in WSL2 has to be clean.
2. **The two e2e tests have never run**, and `docs/README.md` already says what they prove. If one fails or changes,
   check that paragraph. `an_auditor_exports_the_audit` signs in and out at the shared `tools-desk`, as
   `the_audit_is_read_and_exported` does.
3. Everything here ran on Windows only. WSL2 is Step 8's.
4. Disabling a person with `PATCH` says nothing of the audit keys they made; only offboarding lists them. That is as
   designed, and `GET /api/v1/audit-keys` shows who made each.
5. How long migration 0031 takes on a large `audit_events` was not measured; `docs/running.md` says only that it
   grows with the records.

## Fix round 1

J1, J2 and J3 of `task-13b-review-judge.md`, and nothing else.

- **J1** (`docs/people-and-sign-in.md`): offboarding by `PATCH` now says that the audit keys the person made go on
  working, that `GET /api/v1/audit-keys` shows who made each, and to revoke those they may still have. This closes
  concern 4. The link `audit.md#audit-keys` resolves (`docs/audit.md`, "### Audit keys").
- **J2** (`crates/sekisho-server/tests/`): `routes` in `common/mod.rs` also refuses `head(`, `options(`, `trace(`,
  `connect(` and `_service(`, and a route where it reads no method. `audit_coverage.rs` refuses the other ways to add
  a route (`.nest(`, `.nest_service(`, `.route_service(`, `.fallback(`, `.fallback_service(`), and has two
  `should_panic` tests: `the_reader_refuses_a_method_it_does_not_read` and
  `the_reader_refuses_handlers_it_does_not_see`. The comment in `audit_keys.rs` is corrected.
- **J3**: the comments in `sekisho-store/src/audit/query.rs`, `sekisho-core/src/audit.rs` and
  `sekisho-server/src/api/audit.rs`.

**RED** (the two tests, no guard), `audit_coverage`: `FAILED. 6 passed; 2 failed; 0 ignored`, both "test did not
panic as expected". **GREEN**: `ok. 8 passed; 0 failed; 0 ignored`.

**On the final code, Windows:** `cargo fmt --all --check` and clippy (`--workspace --all-targets --all-features --
-D warnings`) exit 0. No CR in the diff, `Cargo.lock` unchanged, the pin-bump lines all there.

**`cargo test -p sekisho-server -p sekisho-store --no-fail-fast`, once: 714 passed, 3 failed, 0 ignored** (45 result
lines). It is not clean. The three are in server `agents` (`FAILED. 19 passed; 3 failed`, 53.90 s):
`levels_decide_what_a_person_sees_of_an_agent`, `managers_and_admins_budget_an_agent` and
`an_agent_cannot_be_added_to_an_auditor_group`. In each, creating the model in the shared setup
(`common/mod.rs:453`) got a 500 instead of a 201.

**`PoolTimedOut`: most likely back.** The word isn't in that run's output, but these tests don't print the server's
log, where the cause of a 500 goes, so its absence proves nothing. What these three logged is lost. To find out, I ran
`agents` from two scratch copies that print the log, BASE (`9c53b50`) and this tree. These runs are a diagnosis and
don't replace the result above:

| Runs of `agents` | BASE | This tree |
|---|---|---|
| Alone, 4 each | 4 clean, about 22 s | 4 clean, about 22 s |
| Four at once (two of each), 5 rounds | 5 of 10 runs failed, 5 tests | 5 of 10 runs failed, 8 tests |

All 13 failures under load are pool timeouts: 8 the same 500, logged as "pool timed out while waiting for an open
connection", 3 while reading the audit records, 2 while migrating. So the failure is older than this task and comes
with load. Two of the 8 are at the same setup line as the three above. Not known: what loaded the machine during the
full run (a build was going on in WSL2), and why a connection takes over 30 s then.

**Deviations:** none from J1-J3. The full run was not repeated, so there is no clean full run on Windows; WSL2's has
to be. Nothing was changed for the timeouts. HEAD moved to `c32a10b` meanwhile (a design commit, not mine).
