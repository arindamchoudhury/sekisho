# Plan 6, Task 3: the audit store and its writer (D357, D358, D359)

Status: done, nothing committed (the controller reviews; no git write commands were run). Docs untouched, as the brief says.

## Files

New:
- `crates/sekisho-store/migrations/0026_audit.sql`: function `sekisho_audit_append_only()`; partitioned `audit_events` and `tool_calls` (range on `occurred_at`, PK `(occurred_at, id)`, `uuidv7()`, no foreign keys, no default partition), a row trigger on each parent (cloned to every partition, existing and later), the indexes, `details` capped at 8192 bytes.
- `crates/sekisho-store/src/audit/{mod,partitions,writer}.rs`
- `crates/sekisho-core/src/{audit,coding_tool,semconv}.rs` (`coding_tool.rs` has the types only)
- Tests: `crates/sekisho-core/tests/audit.rs` (4), `crates/sekisho-store/tests/audit.rs` (9), plus 2 unit tests in `partitions.rs`.

Changed:
- `crates/sekisho-core/src/lib.rs`: three `pub mod`.
- `crates/sekisho-store/src/lib.rs`: `pub mod audit`; `Store::migrate()` now ends with `ensure_partitions(now)` (see deviations).
- `crates/sekisho-store/Cargo.toml`: dev-dependency tokio features (io-util, macros, net, rt-multi-thread, sync, time) for the test proxy. No new crates; `Cargo.lock` unchanged.
- `crates/sekisho-server/Cargo.toml`: `uuid` gets feature `v4` (lockfile unaffected; e2e crate already enables it).
- `crates/sekisho-server/src/main.rs`, `app.rs`: start-up wiring (below).
- `crates/sekisho-hooks/src/authz.rs`: `HooksState` has a new field `pub audit: AuditWriter`.
- Every `HooksState` construction in tests: `crates/sekisho-hooks/tests/{a2a,agent_keys,authz,delegated,limits,readonly}.rs`, `crates/sekisho-mcp/tests/common/world.rs` (each builds `AuditWriter::start(store.clone(), 1_000).0`).

## Wiring in `serve()` (`main.rs`, not `app.rs`)

The brief names `app.rs`, but start-up is `serve()` in `crates/sekisho-server/src/main.rs`. Order: connect, `ensure_partitions` (start refuses with `.context("making the audit partitions")`), `start_partition_upkeep` (24 h, in `app.rs`; logs errors only), `AuditWriter::start(store, QUEUE_CAPACITY)`, the writer goes into `HooksState`, `audit.started` is submitted after the four listeners bind (details: `version`, `replica_id` = random v4 uuid), and after `try_join!` a `flush()` bounded by 10 s runs before the process ends.

## RED (WSL2, before the implementation was synced)

- `cargo test -p sekisho-core --test audit`: `error[E0432]: unresolved import sekisho_core::audit` and `sekisho_core::semconv`.
- `cargo test -p sekisho-store --test audit`: 15 compile errors: unresolved `sekisho_core::audit`, `coding_tool`, `semconv`, `sekisho_store::audit`, and "no method named `ensure_partitions`".

## GREEN (WSL2)

- core audit tests: 4 passed. store audit tests: 9 passed (8.4 s, the outage test included). store unit tests: 8 passed.
- `cargo fmt --all -- --check`: clean (after `cargo fmt --all`; the formatted files were copied back to the Windows tree, LF verified).
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- `cargo test --workspace --locked --no-fail-fast`, once: **1656 passed, 0 failed, 250 ignored**. No flaky test failed.
- e2e `people` on a fresh stack: **13/13 passed**. Query in the stack's Postgres (user `postgres`):
  `audit.started | success | system | {"version": "0.1.0", "replica_id": "fd4b35e6-..."} | 2026-12-22 09:40:09+00` and a second one from the `sekisho-short` replica (`dea746e0-...`, 09:40:10). Partitions `audit_events_y2026m12`, `y2027m01`, `y2027m02` and the same three for `tool_calls` exist. Stack taken down with `down -v`.

What the store tests prove: update and delete are refused on the parent, on a partition, on a partition created later by `ensure_partitions`, and on `tool_calls`; month edges (UTC) land in the right partition; `ensure_partitions` is idempotent and safe with 4 concurrent callers; the writer collapses identical refusals within the window (count, first_seen, last_seen), writes a collapsed group when its window ends, never blocks `submit` with the database cut (60 submits, queue 10, 3.5 s outage) and `written + lost == submitted`, with the summed `audit.records_lost` details equal to `writer.lost()`; a record inside a rolled-back transaction is gone; every audit column has a field name. The "database stopped" case uses a local TCP proxy that can be cut and restored, so it is deterministic and takes about 4 s.

## Delete and truncate paths

Searched `crates/` (`*.rs`, `*.sql`) for `delete from`, `truncate`, `drop table`: the only deletes touching the audit tables are in the new test (which expects them to fail). Offboarding and the testkit reset helpers do not touch them, and the tables have no foreign keys, so no cascade can reach them. The e2e stack is reset by `down -v` (drops the volume), not by SQL.

## EVENTS and REASONS seeded (`sekisho_core::audit`)

EVENTS (about 95), from the plan's later tasks:
- Task 3 and Tasks 12, 13: `audit.started`, `audit.records_lost`, `audit.viewed`, `audit.exported`, `audit.log_level_changed`, `audit.retention_changed`, `audit.retention_applied`, `audit.legal_hold_changed`.
- Task 5 (collapsing): `auth.refused`, `access.refused`, `token.refresh_refused`, `token.exchange_refused`, `mcp.scope_beyond_cap`.
- Task 8: `auth.succeeded`, `auth.failed`, `session.ended`, `token.delegated_issued`, `account.client_registered|approved|denied`, `account.connected`, `account.connect_refused`, `account.disconnected`.
- Task 7: `agent.call_ended`, `tool_probe.failed`.
- Task 9: the `user.*`, `group.*`, `local_account.*`, `key.*`, `agent.*`, `agent_key.*`, `agent_budget.*`, `tool_grant.*`, `tool.first_seen_read_only`, `budget.created|updated|deleted`, `connector.*`, `signing_key.rotated` names as the plan lists them.
- Task 10: `provider.*` (incl. `key_replaced`), `model.*` (incl. `prices_changed`), `environment.*` (incl. `access_changed`), `catalog_source.*` (incl. `synced`), `catalog.entry_quarantined|entry_quarantine_lifted`, `mcp_settings.updated`, `git_mode.applied`, `setting.changed`.
- Task 14: `webhook.disabled`.
- My reading of Task 10's `.*`: `registry_credential.created|updated|deleted`, `package_registry.created|updated|deleted`.
- Deliberately left out (alert types, not audit events): `budget.threshold_crossed`, `budget.exhausted`, `webhook.test`, `audit.write_failed`.

REASONS:
- From existing hook and API answers: `no_credential`, `malformed_credential`, `unknown_key`, `revoked`, `expired`, `suspended`, `invalid`, `invalid_token`, `token_expired`, `session_ended`, `unavailable`, `wrong_environment`, `no_access`, `not_admin`, `model_not_allowed`, `model_not_found`, `api_not_served`, `key_limits`, `limits_too_large`, `agent_tools_too_many`, `budget_exhausted`, `server_quarantined`, `tool_not_granted`, `delegation_refused`, `bad_origin`, `scope_beyond_cap`, `wrong_person`.
- From the A2A refusals: `not_json`, `batch`, `duplicate_key`, `respelled_key`, `method_not_allowed`, `push_notifications`, `list_tasks`, `too_large`.
- Refresh and exchange: `session_expired`, `refresh_reused`, `idp_refused`, `invalid_request`, `invalid_grant`, `invalid_target`.
- Sign-in: `invalid_credentials`, `user_disabled`.
- Why a session ended: `logout`, `offboarded`, `admin`, `idle`, `absolute_limit`.
- Why a connected account ended: `by_person`, `source_removed`, `no_environment`, `client_removed`, `cap_narrowed`, `server_moved`.
- Invented by me, not read from code: `wrong_person`, `invalid_credentials`, `user_disabled`, `not_admin` (from the ACH research note), and the two registry event families. Later tasks may add to the lists; `every_event_and_reason_is_listed_once` checks uniqueness and the dotted-lowercase / snake_case format, and `AuditEvent::new` / `with_reason` `debug_assert` membership.

## Deviations and decisions to confirm

1. `Store::migrate()` also calls `ensure_partitions(now)`, so a freshly migrated database (testkit, e2e, first start) accepts records. The server also calls it explicitly at start-up before binding.
2. `submit_call` is not implemented: `ToolCall` is Task 7's type. The `tool_calls` columns are my choice, made from the brief's list and the design; Task 7 may adjust the migration only if it lands before release (it is a new, unreleased migration).
3. `semconv::field_name` maps OTel columns explicitly (SEMCONV 1.46.0, GenAI 0.1.0, `SCHEMA_VERSION` 1) and gives every other column `sekisho.<column>`, through a small leaking interner bounded by the fixed column set. Convention for Task 6: a column `cost_<part>` becomes `sekisho.cost.<part>_usd`.
4. `details` over 4096 bytes (as JSON text) are replaced by `{"details_dropped":true,"bytes":n}`, so a record is never refused for size; the table CHECK is 8192.
5. `AuditWriter::start_with` and `WriterOptions` (batch, retry window, attempt timeout, collapse window, max groups, report interval) exist so tests can use short timings; defaults are batch 500, retry 30 s, attempt 10 s, window 60 s.
6. Server wiring lives in `main.rs` (see above), with only the upkeep helper in `app.rs`.

## Concerns

- A timeout in the middle of an insert can, rarely, make the retry write a duplicate row (the first attempt may have committed). Acceptable for an audit log (a duplicate is visible; a loss is not), but worth knowing.
- Collapse groups are in memory per replica (D355 says per replica); a crash loses at most 60 s of collapsed counts, which are not counted in `records_lost`.
- Task 13 must extend the collapse key and rule for `audit.viewed`; `collapses()` today is `outcome != Success && name in COLLAPSING`.
- Task 6 must add `model_calls` to `PARTITIONED` in `partitions.rs`.
- The final flush at stop is bounded to 10 s; with the database down at that moment queued records are lost and only logged (the `audit.records_lost` event cannot be written either).
- `audit.records_lost` after recovery reports deltas since the last report; the sum of its rows equals the writer's `lost()` (tested).

## Fix round 1

Status: all findings addressed (Minors 6 and 9 left to the controller, as asked). Verified in WSL2 after the disk-full interruption (the corrupt incremental build cache of the WSL test copy was removed and rebuilt; `writer.rs` compiles, the IDE's `missing field id` flag was stale):
- `cargo fmt --all -- --check` clean; `cargo clippy --workspace --all-targets --locked -- -D warnings` clean (after touching every .rs file, so no cached warnings).
- `cargo test --workspace --locked --no-fail-fast`, once: **1665 passed, 0 failed, 250 ignored** (1656 before, plus 9 new tests: 1 core, 8 store). No flaky test failed.
- Store audit tests 17/17, core audit tests 5/5, store unit tests 8/8.
- e2e `people` on a fresh stack (up --build --wait, test, down -v): **13/13 passed**. `audit_events` holds two `audit.started` rows (one per replica, 10:38:01 UTC); 8 `no_truncate` triggers exist (2 parents and 6 partitions).
- `Cargo.lock` unchanged.

RED (WSL2, before the fix): `what_a_client_writes_is_cut_where_the_record_takes_it` (left 5000, right 256); store: `a_very_long_user_agent_is_cut_and_never_refused`, `truncate_is_refused_like_update_and_delete`, `a_quiet_replica_reports_its_loss_when_the_database_returns`, `a_pass_with_the_database_away_does_not_wait_for_every_chunk` ("the flush took 6.0 s"). The same-id and `ensure_partition_for` tests were RED as compile errors (new API).

Per finding:
- Important 1: `sekisho_core::audit::cut` (character boundary); `with_context` and `with_user_agent` cut to 256, and `insert_rows` cuts again (the field is public). Tested in a committed transaction (`record`), with a field set around the setter, and through the writer: 5,000 characters stored as 256.
- Important 2: each row has a client-side `Uuid::now_v7()` (uuid `v7` feature on `sekisho-store`; no lockfile change), bound, with `on conflict (occurred_at, id) do nothing`; `record` returns the bound id; new `record_with_id` (public) and `record_collapsed_with_id` (`#[doc(hidden)]`, for the test). The writer's `Held` keeps its id through every try, and the loss report keeps the same id and time while its counts stand (otherwise a retried report would not conflict). Test: same id twice leaves one plain row, one collapsed row (count 5, not 10) and one `audit.records_lost` row (sum 7).
- Important 3: the audit flush now runs inside the gRPC drain (`drained` in `main.rs`), after `drain.run`, bounded by the budget the drain has left (`grace + 1 s + CHARGE_WAIT` from the start of the drain) and by 10 s, so a stop is still at most the grace plus 8 seconds (28 s by default). The post-`try_join` flush is gone. `docs/running.md` step 4 says so. Not testable in a unit test; covered by reading and by e2e (not run, see above).
- Minor 1: `BEFORE TRUNCATE ... FOR EACH STATEMENT` triggers on both parents (migration) and on every partition (created in `ensure_partition`, since statement triggers aren't cloned). The same function raises the same message. Tested on both parents, on a partition made later, and with a multi-table TRUNCATE.
- Minor 2: after a give-up `report_due` is armed, so a quiet replica writes `audit.records_lost` once the database is back. Tested with the proxy, no submit and no flush.
- Minor 3: `AuditWriter::pending()` (queued plus held) and a `held` gauge; at the stop `main.rs` logs `pending` and `lost`, and counts what `abort()` discards. The returned `JoinHandle` is now a watcher: a panic of the writer task is logged at error, aborting the handle aborts the task, and a submit to a task that is gone is counted in `lost()` (as `write_failed`) with its own error log, not as "queue full". Tested by aborting the handle (4 later submits counted, `pending()` is 5 beforehand). The panic path itself is not tested: there is no way to make the task panic without a test hook in production code; it is the same `Closed` path.
- Minor 4: setters cut `credential.id`, request ID, trace ID and tool version/session to 128 characters (`ID_MAX`), and target id/name, environment name and actor names to 256 (`NAME_MAX`); the collapse key cuts the credential id too. At the group cap the warn "collapsing is saturated" is written at most once a minute. Tested in core (cuts) and store (`max_groups` 2: five refusals and a repeat are five rows, sum of counts 6, none lost). The group cap itself behaves as before.
- Minor 5: after the first give-up of a pass the remaining chunks (and the remaining rows of a split chunk) are dropped and counted at once. Tested: 6 groups, 3 chunks, flush with the database away took 6.0 s before and under 4.2 s after (one retry window for the batch, one for the report).
- Minor 7: `Store::ensure_partition_for(at: OffsetDateTime)` makes the one UTC month `at` falls in, for every partitioned table, with the same lock and code. It takes an `OffsetDateTime`, not a chrono `DateTime<Utc>`, because the crate uses `time` throughout. Tested for a past month (record fails before, works after, exactly one partition per table) and for a month that already has a row (nothing changes). Task 10 should call it before a backfill.
- Minor 8: partitions are made with `CREATE TABLE ... (LIKE parent INCLUDING ALL)`, the truncate trigger, then `ALTER TABLE parent ATTACH PARTITION`, in one transaction under the advisory lock. Attaching takes SHARE UPDATE EXCLUSIVE on the parent, which inserts do not conflict with, and clones the row triggers (tested). The new code needs a re-check under the lock that reads `pg_class`, not `to_regclass`, which answered from a stale name cache and made the 4-caller concurrency test fail with "relation already exists" before it was fixed.
- Left alone as asked: Minor 6 (`semconv::own` leak) and Minor 9.

Nothing outstanding.

## Fix round 2

- Minor 1 (loss report counted twice): `report_lost` now keeps the pending report (id, time, counts) and retries exactly that row until the database confirms it; then `reported` is set to its counts and, if more was lost meanwhile, `report_due` is set to now so the remainder goes in a new row. New test `a_loss_report_that_committed_late_is_not_counted_twice`: an AFTER INSERT trigger makes the server commit an `audit.records_lost` row 1.5 s after it is sent, so the writer's 0.3 s try times out on a committed row; a fourth record is lost meanwhile (no partition for its month). RED before the fix: reported 7 for 4 lost. GREEN after: 4.
- Minor 2: the `AbortOnDrop` comment now says what it does (the watcher's drop, on abort or end, aborts the task; a plain `JoinHandle` would only detach it).
- Minor 3: stray `\'` escapes removed from `partitions.rs`; migration line 18 reflowed.
- WSL2: store audit tests 18/18; `cargo fmt --all -- --check` clean; clippy `-D warnings` clean (workspace); `cargo test --workspace --locked --no-fail-fast`: **1666 passed, 0 failed, 250 ignored**. e2e skipped, as agreed (start-up path unchanged). Nothing committed; `Cargo.lock` unchanged.
