# Task 12, review of the text: tests and docs

Against `1511b30`. Read only; no suite was run. Dependency sources were read
in the local Cargo registry at the locked versions. Plan lines are those of
`2026-12-21-plan-6-audit-and-alerts.md`.

**0 Critical, 9 Important, 6 Minor.** One point (finding 5) should be put to
the owner.

## Important

### 1. At `debug` the log would hold prompts, tool arguments and answers

- **Text:** "what each level logs, and that no level logs a token or body"
  (Docs); Step 1 has no test for it.
- **Evidence:** Sekisho's own MCP server runs on rmcp's
  `StreamableHttpService` (`crates/sekisho-mcp/src/services.rs:255`), locked
  at 3.10.0. rmcp's service loop logs, at `debug`,
  `tracing::debug!(%id, ?request, "received request")`
  (`rmcp-3.10.0/src/service.rs:1588`) and
  `tracing::debug!(%id, ?result, "response message")` (`:1641`), and at
  `trace` `?evt` (`:1488`). For `ask_<agent>` the request holds the message to
  the agent and the result its answer. Today `Targets` at `INFO`
  (`crates/sekisho-server/src/main.rs:856-866`) hides them.
- **If built as written:** `SEKISHO_LOG=debug`, or the admin's setting, writes
  prompts, tool arguments and answers to standard output, against the Global
  Constraint ("no token, secret, prompt, answer, tool argument … a log
  line") and against the sentence the docs would print. No named test notices.
  The existing `TRACE` test (`crates/sekisho-mcp/tests/exchange.rs:398-420`)
  makes a token exchange, not a tool call.
- **Change:** the filter Sekisho builds always caps such targets (`rmcp` at
  `info`, whatever the setting says, also when it names `rmcp`), or a chosen
  level applies to `sekisho*` targets only and dependencies stay at `info`.
  The second is simpler to promise and to test. Add to Step 1:
  `no_level_logs_a_prompt_or_a_token`: with the filter `trace` as
  `log::init` builds it, `tools/call` of `ask_<agent>` with a marker in the
  message and in the mock's answer, a refused request with a token, and a
  provider key saved; none is in the captured text, and a known `debug` line
  is, so the check isn't vacuous.

### 2. "An invalid filter is refused" isn't what `EnvFilter` does, and its test can pass anyway

- **Text:** "`LogHandle::set` … (an invalid filter is refused, the old one
  kept)"; "an invalid filter is refused" (Step 1).
- **Evidence:** in `tracing-subscriber` 0.3.23 a bare word that is no level is
  a *target* at `TRACE`, not an error
  (`src/filter/env/directive.rs:158-165`); an empty string is accepted
  (`builder.rs`, `parse`: `if dirs.is_empty()`), and `off` and `0`–`5` are
  levels. So `set("verbose")`, `set("inof")` and `set("warning")` succeed.
- **If built as written:** an admin's typo is stored, answered 200, sent to
  every replica, and turns off every line but those of a target named `inof`:
  errors, and the refusal lines SIEMs read. A test written with, say,
  `set("=!")` passes and hides it. Also unsaid and untested: what a bad
  `SEKISHO_LOG` does. `log::init` returns `LogHandle`, not a `Result`, while
  `docs/running.md:80` promises that a bad value stops the server, naming the
  variable.
- **Change:** say what is accepted. Proposed: `log_level` is one of `error`,
  `warn`, `info`, `debug`, `trace`; if `SEKISHO_LOG` also takes
  `target=level` pairs, each needs its `=level`. `init` returns a `Result`, and a bad
  `SEKISHO_LOG` stops the start. Tests, by table: `verbose`, `inof`, the empty
  string, `off`, `info,verbose` and `=!` are refused (422 on `log_level`) and
  the old filter still applies.

### 3. The log tests can't be written as described, and the e2e build's debug line would be lost

- **Text:** "`main.rs:850-852` fixes the log level with
  `with_max_level(Level::INFO)`"; `log::init(env) -> LogHandle`; test file
  `crates/sekisho-server/tests/log.rs`; "`SEKISHO_LOG=debug` logs a `debug!`;
  `set("warn")` hides `info` and is recorded".
- **Evidence:**
  - The found fact is old. `init_logs` (`main.rs:854-867`) now uses
    `Targets`, keeps `sekisho_hooks::context` at `DEBUG` in the e2e build, and
    says that a per-layer filter lost lines in the e2e stack.
  - Three e2e suites read that line: `hook_saw_claude_code`
    (`crates/sekisho-e2e/src/lib.rs:1110`), used in `a2a.rs:328`,
    `hosts.rs:751` and `mcp.rs:754`. A plain `EnvFilter` of `info` drops it.
    Step 4 names no e2e suite, so that would show only in Task 17.
  - `init` sets the process's one subscriber (a second `.init()` panics) and
    writes to standard output, which a test in the same process can't read.
    The repository already knows that a scoped subscriber
    (`set_default`) loses events while other tests run
    (`crates/sekisho-store/tests/common/log.rs:42-45`,
    `crates/sekisho-mcp/tests/exchange.rs:405`).
  - "is recorded" isn't something `LogHandle::set` can do: the record is
    the store's.
- **If built as written:** flaky or impossible log tests, and broken `hosts`,
  `mcp` and `a2a` e2e suites found several tasks later.
- **Change:** correct the found fact. Split `init`: a function that builds the
  subscriber and its handle for a given writer, and `init`, which installs it
  on standard output. `tests/log.rs` holds **one** test function (its own
  process), which installs the subscriber once with a buffer as writer, and
  steps through: `debug` shows a `debug!`; `warn` hides `info`; a refused
  filter changes nothing; back to `info`. The filter stays the whole
  subscriber's, not a layer's. State that the e2e build keeps
  `LOG_TARGET` at `debug` whatever filter is set. `AppState` in tests takes a
  handle that isn't installed (`tests/common/mod.rs:119` and
  `crates/sekisho-cli/tests/common/mod.rs:95` build one). Step 4 runs e2e
  `hosts`, `mcp` and `a2a` once.

### 4. Nothing tests which class a table belongs to, `spend_daily`, or `model_call_ids`

- **Text:** "each monthly partition whose whole range ends before `now` minus
  **its class's** days"; "`spend_daily` rows by `day`"; "`model_call_ids` …
  must be cleaned too". Step 1 names tests for none of the three, and
  `model_call_ids` isn't in the Interfaces at all.
- **Evidence:** `PARTITIONED` holds three tables of two classes
  (`crates/sekisho-store/src/audit/partitions.rs`): `audit_events` is
  Security, `tool_calls` and `model_calls` are Usage
  (`migrations/0026_audit.sql:4-7`, `0027_model_calls.sql:3-12`). A charge
  counts once only because of the ID (`src/model_calls.rs:150-165`).
- **If built as written:** using 90 days for `audit_events` deletes a year of
  security records with every named test green; `spend_daily` or the IDs can be
  forgotten, or an ID removed too early and a repeated report charged again,
  which is the plan's own first Review Focus item.
- **Change:** add an interface bullet for `model_call_ids` (which IDs, in what
  order after the partition, in batches), and the tests:
  - `each_class_keeps_its_own_days`: the same old months in all three
    partitioned tables; only the usage ones go, the security ones go once they
    are old enough too, and changing one setting moves only its tables;
  - `daily_totals_go_by_their_day`: rows one day either side of the limit; the
    totals of a day whose `model_calls` partition is gone are still there;
  - `an_id_goes_only_after_its_call`: after a run, IDs of dropped months are
    gone, those of kept months stay, and `record_model_call` again for a kept
    one answers `new: false` and charges nothing.

### 5. The retention boundary isn't tested, and the clock isn't chosen

- **Text:** "whose **whole range** ends before `now` minus its class's days,
  plus one month of margin"; `retention_drops_only_whole_old_months` ("a
  partition with one row inside the window survives");
  `shortening_retention_waits_for_the_margin`.
- **Wrong:**
  - With the margin, a partition holding a row inside the window is more than
    a month from being dropped. So that test passes for an implementation
    that looks at rows instead of the range, or is a month off.
    Only the last month dropped and the first kept, side by side, prove the
    rule.
  - "One month" isn't defined for the 29th to 31st. `time` has no month
    arithmetic, and `Date::from_calendar_date` fails for 31 February, so a
    hand-written version can panic on some days of the year only.
  - The migrated test store already has partitions for the real current month
    and two ahead (`ensure_partitions_is_idempotent_and_safe_at_once`,
    `crates/sekisho-store/tests/audit.rs`). With a `now` in the future, such as
    the 2031 the file uses, those are old too: the list of what was dropped
    then depends on the day the suite runs. With `now_utc()`, "N days ago"
    crosses month edges on some days.
  - `apply_retention` writes a record at `now`, and there is no default
    partition: the test must make the month of `now` first, or the record
    fails after the partitions are gone.
- **Change:** give the rule as a formula and one worked example, and say how a
  test makes old months: `Store::ensure_partition_for(at)`
  (`partitions.rs:49`), with rows inserted by SQL as in
  `audit_rows_refuse_update_and_delete`, and a **fixed `now` in the past**, for
  example 2025-03-31 12:00 UTC, so today's partitions are always newer. Tests:
  the last month dropped and the first kept, one second before and at the
  moment the rule turns; `now` on 29, 30 and 31 of a month and on 29 February;
  and `shortening_retention_waits_for_the_margin` states its dates.
- **For the owner:** with the margin, "90 days" keeps a record for up to about
  152 days (90, a month of margin, and the month it is in), 365 for up to
  about 427, and 30 for up to about 92. D351 says 90 and 365. "At least 90
  days" is true; someone who has to promise deletion needs the larger figure.
  The research expected 90–120 (`plan-6-audit-ach-obot.md`, section 7, "document
  at least N days"). Keep the margin knowing this, or drop it.

### 6. No test for a run that fails, waits or meets a hold

- **Text:** "`DETACH PARTITION … CONCURRENTLY` then `DROP`";
  "never while the legal hold is on"; Step 1 has only `legal_hold_stops_
  every_drop` and `two_replicas_apply_retention_once`.
- **Evidence and consequences:** `DETACH … CONCURRENTLY` can't run in a
  transaction, so a run isn't atomic.
  - Stopped while it waits, the partition stays in "detach pending"
    (`pg_inherits.inhdetachpending`): PostgreSQL refuses to detach another of
    that table's partitions concurrently until `… FINALIZE`, so a single
    restart can end retention for that table.
  - Stopped between detach and drop, the table is no longer a partition, so a
    next run that lists partitions never finds it: records past their time stay
    for ever and unseen. `ensure_partition` also takes any table of that name
    for a partition (`partitions.rs:61-65`, `:108-113`), so a late record for
    that month would then always fail.
  - Stopped after the drop and before the record, a deletion has no record,
    against D360.
  - A long read (a `pg_dump`) makes the detach wait for as long as it lasts,
    and the monthly upkeep's `ATTACH` waits behind it.
  - A hold turned on between two partitions must stop the rest.
  - A stored setting that can't be read must delete nothing (fail closed, as
    `session_lifetime_hours_in` does in `install.rs`).
- **Change:** say what each case does, and add tests, all possible with plain
  SQL:
  - `a_run_cut_short_is_finished_by_the_next`: (a) detach a partition by SQL,
    then run; (b) hold a reader's transaction open, start the detach on
    another connection, `pg_terminate_backend` it, end the reader, then run. In
    both, the table is gone and is named in a record;
  - `a_hold_turned_on_during_a_run_stops_it`: an open transaction that has
    read `tool_calls` makes the run wait there; turn the hold on, commit the
    reader; no further partition goes. The `PUT` itself must not wait for the
    run;
  - `a_long_read_delays_retention_and_no_record`: while the run waits, a record
    can be written, and the run gives up after its time limit without an
    unfinished detach;
  - `an_unreadable_setting_deletes_nothing`;
  - `a_second_run_does_nothing_and_records_nothing`. The text doesn't say
    whether a run that drops nothing writes `audit.retention_applied`; by
    D378's rule it shouldn't, or every install gets a row a day.

### 7. The daily loop and other replicas are not tested

- **Text:** "the retention loop, daily, with a PostgreSQL advisory lock";
  "`ChangeKind::AuditSettings`, so every replica applies a new level". The
  loop has no name or first-tick rule, and no test touches either behaviour.
- **Evidence:** Task 11 has both, `start_session_ends(store, every)` "first
  tick at once" with `sessions_past_their_end_are_ended_by_themselves`
  (`crates/sekisho-server/tests/people.rs:1817`).
  `start_partition_upkeep` beside it skips its first tick
  (`crates/sekisho-server/src/app.rs:375-392`): copied, a server restarted
  every day would never delete anything. `ChangeKind::ALL` is a list of 12 that
  a new kind must join (`notify.rs:45`), or `parse` drops the announcement
  silently and the level changes on one replica only.
- **Missing too:** which wins, `SEKISHO_LOG` or the stored level, and what a
  restarted replica logs at. Built either way, the named tests pass.
- **Change:** name the loop, `start_retention(store, every)`, first tick at
  once, a failure logged and tried again. State the order (proposed: the
  stored level wins once an admin sets one; `SEKISHO_LOG` applies until the
  database is read and where none is set). Tests in
  `sekisho-server/tests/api.rs` or a file of their own:
  `old_records_go_by_themselves` (the loop at 50 ms, a partition of 2024, and
  again after a failed tick); `another_replica_takes_the_new_level` (two
  `AppState`s on one store, each with its own handle; also after the
  listener's connection is killed, as in
  `listener_reports_everything_after_reconnect`,
  `providers_models.rs:643`); `a_restarted_replica_has_the_stored_level`.

### 8. The API, the records and the coverage tables have no tests or files

- **Text:** Files list no `api/mod.rs`, `api/audited.rs`,
  `audit/change.rs`, `tests/audit_coverage.rs`, `tests/api.rs` or
  `tests/admin_changes.rs`; Step 1 has only "a setting outside its bounds is
  refused".
- **Evidence:** the new `PUT` fails
  `every_route_that_changes_something_says_what_it_records` until it is in
  `AUDITED`; the three change events leave `ELSEWHERE`
  (`crates/sekisho-server/src/api/audited.rs:413-416`), where
  `audit.retention_applied` becomes `Writer::By(…)`; `12..=17` in
  `audit_coverage.rs:138` becomes `13..=17`. With `Pending(12)` left in place
  every coverage test stays green and says a built event is still to come.
- **Change:** add the files, and the tests:
  - `api.rs`, `admins_read_and_replace_the_audit_settings`, on the pattern of
    `admins_read_and_replace_the_sign_in_settings` (`api.rs:1676`): the
    defaults; both ends of each bound taken and one past each refused, 422
    naming the field; traces above usage, also when only usage is lowered; an
    unknown or missing field 400; 403 for a person and 401 for nobody, on both
    methods; whether what `GET` answered can be `PUT` back, `since` included;
  - `admin_changes.rs`, `audit_settings_are_recorded`: one `PUT` that changes
    all three writes three records in one transaction, one that changes
    nothing writes none, `before` holds the defaults the first time, turning
    the hold on without a reason is 422 and records nothing, turning it off is
    recorded with who and the reason it had; `since` is set by the server and
    doesn't move when the hold is sent again.

### 9. A page that says the opposite isn't listed, and nobody is told when data starts to go

- **Text:** Docs: `docs/running.md`, `docs/audit.md`, `docs/api.md`.
- **Evidence, sentences that become false:**
  - `docs/budgets-and-spend.md:205-206`: "Sekisho doesn't delete them". **The
    page isn't in the list.** `:243-247` needs the daily totals' 400 days.
  - `docs/audit.md:11-12`: "Sekisho doesn't delete them"; `:14-19` needs
    "but it drops whole months once they are old enough"; `:332` ("each refusal
    is also a line in the server's log at `info`") is untrue at `warn`; the
    line goes, the record stays.
  - `docs/audit.md:21-33`: rows for the four events.
  - `docs/audit.md:277-284`: a quarantine from long ago is copied into the
    audit and then goes with its month, perhaps on the first run
    (`backfill.rs` writes at the original times; the plan says so at its line
    1743). The entry's `quarantine_history` stays.
  - `docs/running.md:154-155`: "there is no setting for the level yet";
    `:83-106` needs `SEKISHO_LOG`, and whether `migrate`, `admin-link` and
    `gateway-agent`, which share `init_logs`, read it too.
  - `docs/people-and-sign-in.md:362-397` (Offboarding) says nothing of the
    records: they stay, and go with their class (D351; the research marks
    documenting this a "must").
- **Missing for an admin:** deletion is on by default. After the upgrade,
  usage records start to go about four to five months after they were written,
  security records after a year and one to two months, except old quarantines, which can go
  at once. How long a record is really kept (finding 5); that a deletion can't
  be undone; to raise the setting or turn the hold on *before* that, and that
  neither brings back what is gone.
- **If built as written:** a public page promises that model calls are never
  deleted while Sekisho deletes them.
- **Change:** list `docs/budgets-and-spend.md`, `docs/people-and-sign-in.md`
  and `docs/README.md`, the sentences above, and a paragraph "What is
  deleted, and when" in `docs/audit.md` with a table (class, tables, default,
  range, longest real age), linked from the upgrade note in
  `docs/running.md:14`.

## Minor

### 10. Three named tests can pass for the wrong reason

- `offboarding_keeps_the_persons_records`: offboarding has no code that
  touches these tables and a trigger refuses `DELETE`, so it passes before
  anything is built, against Step 2's "Expected: FAIL". Say that it is
  expected to pass at once (as Task 11 does for its Dex test), and let it hold
  rows in all three tables and `spend_daily`.
- `legal_hold_stops_every_drop` passes when nothing was old enough. Turn the
  hold off at the end and see the same data go; include `spend_daily` and the
  IDs.
- `two_replicas_apply_retention_once` passes without any lock if the runs
  happen one after the other. Hold the first in its detach with an open reader,
  then check that the second returns at once having done nothing, and that one
  record results.

### 11. "How to keep records longer by exporting them" describes Task 13

Export and reading are Task 13. The rule is that docs describe what works
today, "written from the code as built" (Global Constraints), and the pages say
there is no way to read records yet. In Task 12 write: raise the setting, turn
the hold on, or keep a database backup. Move the sentence on exports to
Task 13's docs.

### 12. `traces_days` is a setting for something that doesn't exist yet

Traces are Task 16. `GET`/`PUT` would carry a figure that does nothing, and
the text doesn't say what the docs tell about it. Either add the field in
Task 16, which already changes this loop, or have `docs/audit.md` and
`docs/api.md` say that it has no effect yet. If it stays, Task 16's tests own
the drop, and Task 12's only the bounds.

### 13. No e2e test is named, and the honest list isn't updated

Retention can't be proven end to end within the API's bounds, and the loop and
store tests cover it. The level can: the stack has a second replica
(`sekisho-short`) and `compose_output(["logs", …])` is already used
(`crates/sekisho-e2e/tests/audit.rs`, `a_key_in_the_query_is_not_logged`).
Add to e2e `audit` `a_new_log_level_reaches_every_replica`: `PUT` `warn`, a
refusal leaves its record but no `audit` line, and the level is put back even
when an assertion fails, because later suites read `info` and `debug` lines.
Then `docs/README.md:63-71` (what isn't proven end to end) names retention,
the hold, and the level where no e2e covers it. Task 17's list
(plan, "The design's tests for 9.11") has neither.

### 14. What a legal hold doesn't cover, backups, and the database role

The docs item says only "legal hold". An admin needs to know:
- it covers the audit tables, model calls and daily totals (and traces, from
  Task 16), for the whole install, not one person;
- it doesn't stop what Sekisho removes elsewhere: ended sessions after 7 days
  (`purge_sign_in_records`), an offboarded person's connected accounts, or
  what an admin deletes;
- it doesn't cover the server's log, Dex's or the gateway's;
- a backup keeps records past their time, and restoring one brings them back
  until the next run;
- detaching and dropping need `serve`'s database role to own the tables,
  so `migrate` and `serve` must use the same role. Task 13 leaves the
  ownership note to plan 8, but this task is the first to delete.

### 15. Step 4 is narrower than what changes

"Run the tests" should name the suites, as Task 11 does: `sekisho-store`,
`-server`, `-hooks`, `-mcp`, `-cli` (`AppState::new` changes) and `-testkit`,
then e2e `hosts`, `mcp`, `a2a` (finding 3) and `audit` once.

## Checked and fine

- `every_audit_column_has_a_field_name` and the append-only tests aren't
  affected: `DETACH` and `DROP` fire no trigger.
- `EVENTS` already holds the four names (`crates/sekisho-core/src/audit.rs`),
  and `every_event_is_named_by_some_code` will hold them to the code.
- `testkit`'s `CHANGES` needs no `"audit."`: it would hide `audit.started`
  and `audit.records_lost` from tests that look for them.
- `sekisho_hooks` cache and `changes_config` use `matches!`, so a new
  `ChangeKind` reloads nothing there by mistake.
