# Task 13 report: reading and exporting audit

Status: DONE_WITH_CONCERNS (at the end). Nothing is committed or staged.

## What was built

- **Core** (`sekisho-core/src/audit.rs`): `collapses`, so that `audit.viewed` merges though it isn't a refusal.
- **Store**: migration `0030_audit_by_target.sql` (two partial indexes on `audit_events`); `src/audit/query.rs`
  (new: filters, reader, browse, pull, the watermark, one request's records, both call tables merged);
  `audit/writer.rs`, `audit/mod.rs`, `lib.rs` (the merge key, the pull's delay, exports of the types).
- **Server**: `api/audit.rs` (new: the three routes, parameters, cursor, who reads what, `audit.viewed`);
  `api/audit_export.rs` (new: NDJSON and CSV streams, the hash, `audit.exported`); `auth.rs` (`still_stands`);
  `app.rs`, `config.rs` (the 30 s stall limit, waiting for exports at a stop); `main.rs` (a stop that a client which
  reads nothing can't hold up, `sekisho audit export`); `api/mod.rs`, `api/audited.rs`.
- **CLI**: `commands/audit.rs` (new), `server.rs` (`download` with an idle limit in place of a total one).
- **E2e**: `the_audit_is_read_and_exported` in `tests/audit.rs`. It compiles; it has not been run.
- **Docs**: `audit.md` ("Reading and exporting" and its parts), `api.md`, `cli.md`, `budgets-and-spend.md`,
  `people-and-sign-in.md`, `agents.md`, `mcp.md`, `running.md`, `docs/README.md`, `README.md`.

## RED and GREEN

- **Store**: RED: `cargo test -p sekisho-store --test audit_query --no-run` didn't compile (12 errors: nothing of it
  existed). GREEN: 10 passed. Breaking the watermark, cutting the cursor to milliseconds and leaving the ID out of
  the merge each failed the tests meant for it; all restored.
- **Server**: the tests were written before the code, but RED was taken afterwards, with the three routes out of the
  router: 0 passed, 18 failed. With them back: 16 passed and 2 failed, both mistakes in the test drafts (an event name
  that doesn't exist; a null check that caught `next_cursor`). Fixed: 18 passed.
- **CLI**: the first build already had the code, so there is no RED from before it. RED by mutation (a total limit in
  place of the idle one; the file kept on an error): 2 passed, 4 failed. Restored: 6 passed.

## Final run, on Windows, on the final code

| Command | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | clean |
| `cargo test -p sekisho-core -p sekisho-store -p sekisho-server -p sekisho-cli --no-fail-fast` | 1072 passed, 0 failed, 0 ignored |
| `cargo test -p sekisho-e2e --no-run` | compiles |
| `cargo test -p sekisho-store --features e2e --test providers_models an_e2e_build` | 1 passed |

Of the 1072: store `audit_query` 10, `audit` 26, `retention` 11, `pool` 1, `model_calls` 19; server `audit_api` 18,
`audit_coverage` 6, `api` 36, `api_refusals` 3, `main.rs` 7; CLI `audit` 6. After that run only a key ID in an example
in `docs/audit.md` changed.

## Deviations and readings

1. **A test outside the task is fixed.** `an_e2e_build_lets_cloud_credentials_reach_a_mock`
   (`sekisho-store/tests/providers_models.rs`) hadn't compiled with `--all-features` since `9e21adf`, which gave
   `create_provider` a context. Clippy couldn't pass without it. Only the missing argument was added.
2. The gateway answers no request ID to its clients, so the e2e test takes it from the `calls` record, not from "the
   ID the gateway answered".
3. No "changed" event exists for a key: `the_key_filter_finds_a_keys_whole_history` covers created, rotated,
   suspended, resumed and revoked.
4. In `a_person_sees_what_an_admin_did`, `account.disconnected` is a seeded row; the others come from real API calls.
5. The watermark's statement also returns the settled time, and maps `-infinity` to null.
6. A UUID as `credential` on `/calls` without `kind` is a 400 that names `kind=mcp` and `kind=agent`.
7. `cursor` isn't under the 256-byte rule: over 1,024 bytes it is `invalid_cursor`.
8. `audit.viewed` holds the filter and times as given. A next page that leaves out a `from` that was given is
   therefore a second row (documented).
9. A read isn't recorded when a filter names the admin's own ID; for `target` that is `person:<own ID>` only.
10. Only the first type in `Accept` counts.
11. `sha2` moved from the server's dev-dependencies to its normal ones, and its tests use `time`'s `macros`. Both were
    already in the workspace; `Cargo.lock` is unchanged.
12. The comment "Nothing reads them through the API yet" in e2e `spend.rs` went too; the brief named two others.

Tests beyond the brief: `an_export_waits_for_what_is_being_written`, `a_browse_covers_a_day` (server);
`a_refused_export_says_why_and_leaves_no_file`, `calls_without_a_record_are_an_empty_file`,
`only_its_owner_reads_the_file` (CLI); `a_client_that_reads_nothing_does_not_hold_the_stop`,
`an_export_needs_its_times_and_its_file` (`main.rs`).

## Concerns

1. **The e2e test has never run**, and `docs/README.md` already says what it proves. If it fails or changes, check that
   paragraph. It signs in and out at the shared `tools-desk`.
2. `only_its_owner_reads_the_file` (mode 0600) is Unix only and hasn't run.
3. An export with a very selective filter could keep the database busy over 30 s before a byte is sent; the CLI's
   silence limit would then cut it. Not seen, not measured.
4. Killing the CLI during an export (Ctrl-C) leaves a `.sekisho-audit-*.part` file beside the target.
5. The SIEM loop in `docs/audit.md` was only checked for syntax (`bash -n`), not run against a server.
6. The OCSF table is the brief's mapping; the class numbers weren't checked against OCSF's own schema.

# Fix round 1

J1 to J13 of `task-13-review-judge.md` are in. Nothing is committed or staged. Paths are short: `query.rs` and
`audit_query.rs` in `sekisho-store`; `audit.rs`, `audit_export.rs` and `audit_api.rs` in `sekisho-server`.

| Fix | What changed | Test and evidence |
|---|---|---|
| J1 | `query.rs:467` `audit_read`, which all five readers use: the query owns its permit and connection on a task of its own | `audit_query.rs:557` `a_reader_who_leaves_keeps_its_place`. RED: "the readers who left hold the whole pool". GREEN |
| J2 | `audit.rs:208`: an export over HTTP/1.0 is a 400. `docs/audit.md` | `audit_api.rs:530` `an_export_needs_http_1_1`. RED: `HTTP/1.0 200 OK`. GREEN |
| J3 | `docs/audit.md`, "Into a SIEM": the judge's loop and two bullets | No Rust test. The published block was run once in bash with stubs: with the admin mark lost before page 2 it stopped with exit 1, and page 2 and its cursor weren't stored |
| J4 | `query.rs:599` `watermark` asks once more when the first answer has no `served` | None, as the judge says (a race). `only_writers_of_the_audit_hold_a_pull_back` still passes |
| J5 | `audit_export.rs:285`: the waiting chunk always counts. `docs/audit.md` | `audit_api.rs:1794` `a_cut_export_never_looks_whole`. RED: 995 rows recorded, 1,000 received. GREEN. See deviation 1 |
| J6 | `main.rs:1206`, `:1263`: a second flush within what is left of the budget | None, as the judge says |
| J7 | `commands/audit.rs:37` in `sekisho-cli`: Ctrl-C (or SIGTERM) ends the export, exit 1, and the unfinished file goes. `docs/cli.md` | None, as the judge says. Not tried by hand |
| J8 | `audit.rs`, `Asked::parse`: a cursor's times are on the record when the request has no `from`. `docs/audit.md` | `audit_api.rs:1170` `an_admin_read_is_recorded`. RED: "no from". GREEN |
| J9 | `audit.rs:394` and `Cursor::read`: a cursor brings its order. `docs/audit.md` | `audit_api.rs:686` `an_empty_pull_gives_its_cursor_back`. RED: 400 `invalid_cursor`. GREEN. Two forged orders more in `a_cursor_belongs_to_its_query`, and one case in the unit test `a_cursor_reads_back` |
| J10 | No code | `audit_query.rs:590` `every_column_is_read`. It passed at once, so it was shown to fail by leaving `grant_id` out of the list; restored |
| J11 | `api/mod.rs`, the module comment | None |
| J12 | `docs/audit.md`, `docs/api.md`, `docs/README.md` as listed | None |
| J13 | T1 to T7 as listed | Tests only, all pass |

## Final run, on Windows, on the final code

| Command | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | clean |
| `cargo test -p sekisho-e2e --no-run` | compiles |
| `cargo test -p sekisho-core -p sekisho-store -p sekisho-server -p sekisho-cli --no-fail-fast` | 1076 passed, 0 failed, 0 ignored |

Four more than before: `audit_query` 12 (was 10), `audit_api` 20 (was 18). While that run went on, one line of
`docs/README.md` was wrapped again; nothing else changed after it began.

## Deviations

1. **J5's test is stricter for `client_gone`.** The judge's check (received `<=` recorded) passed without the fix too:
   hyper drops the last chunk when the body fails. Now the client reads the whole first page, a lock holds the second
   back, and the client leaves: the record must have exactly those 1,000 rows, bytes and hash. For `stalled` the
   judge's check is in, but it proves nothing about the fix.
2. **T4:** `stalled` is a test of its own, `a_stalled_export_never_looks_whole`, with its own app.
3. **T7:** refusals on both routes merge into one record, so the test still expects one row with the whole count.
4. **J8:** in the test, the first page is a second record of the same filter, because reading the records had closed
   the group before it.
5. **J10** compares the calls' two tables together, as listed. A column that both tables have and only one list lacks
   isn't caught.

## Concerns

- Of the first list, 4 (the `.part` file after Ctrl-C) is fixed by J7, and 5 (the loop never run) is now only true
  against a real server. For 6 the judge checked the OCSF classes. 1, 2 and 3 stay.
- `docs/README.md` now lists reading and exporting the audit under what is proven end to end. That is true only once
  the e2e test has passed.
