# Task 12 review: tests and docs

Read only; no test suite was run. "Would pass" below is reasoned from the
code, not observed. Counts: 0 Critical, 2 Important, 8 Minor.

The code is right in both Important findings: what is missing is a test for a
rule whose loss would do harm.

## Important

### T1. No test notices if the days aren't read again in the deleting transaction

- **Where:** `crates/sekisho-store/src/audit/retention.rs:169-173`
  (`let days = days_of(&days); if !is_due(month, days, now) ...`) and
  `delete_totals`, which also uses the days `deleting()` read.
- **What:** the brief (retention, step 2) asks for "read the hold and the days
  again (... no longer due: skip)". Tests cover the hold half only.
- **Evidence:** if `drop_month` and `delete_totals` used the days read at the
  start of the run, every test in `tests/retention.rs` would still pass. Each
  sets the days before its run and none changes them during one;
  `an_unreadable_setting_deletes_nothing` fails at the first read. The report's
  table of rules broken on purpose doesn't have this one. The harm would be
  permanent: an admin raises the days, gets 200, and the run under way still
  drops the month.
- **Fix:** a test like `a_hold_turned_on_during_a_run_stops_the_rest`: with the
  run waiting at `audit_events`, start `set_audit_retention` with
  `usage_days: 730, spend_days: 3650`, wait until it waits for the settings
  lock, release. Expect `held: false`, only `audit_events_y2024m02` dropped,
  and the usage months and the daily total still there.

### T2. No test notices if the one-second lock limit goes

- **Where:** `retention.rs:29,148` (`LOCK_WAIT`);
  `crates/sekisho-store/tests/retention.rs:552`
  (`a_table_in_use_is_left_for_the_next_run`).
- **What:** the limit keeps an hourly look during a `pg_dump` from holding
  every insert into the table up. The test doesn't measure how long the insert
  waited.
- **Evidence:** every pool connection already has `lock_timeout = 30s`
  (`crates/sekisho-store/src/lib.rs:110-112`). Without `LOCK_WAIT` the drop
  gives up after 30 s with the same `55P03`. The insert began to wait later, so
  it gets through, `busy` is `["tool_calls"]`, and the test passes 30 s later.
- **Fix:** time the insert in that test and assert that it took under 10 s:
  far above 1 s, so it is steady on a slow machine, and far below 30 s.

## Minor

### T3. The hold race test depends on one second

- **Where:** `crates/sekisho-store/tests/retention.rs:488-524`.
- **What:** from the moment the drop waits, its lock limit runs. Within that
  second the test must poll `pg_locks`, spawn the hold (which may open a new
  connection), poll again and roll the reader back; and it does so twice.
- **Evidence:** if it takes longer, the drop ends with `55P03`, the hold is
  saved, and the report is `held: true, dropped: [], busy: ["audit_events"]`,
  so the assertion on `dropped` fails. The report names this risk. It can only
  fail wrongly, not pass wrongly.
- **Fix:** no lock wait in the run at all. Instead of the reader, add a
  `before insert` row trigger on `audit_events`, for
  `new.event = 'audit.retention_applied'`, that loops on `pg_sleep(0.005)`
  until `pg_locks` has an advisory lock not granted, for at most 10 s.
  The run then stands inside its transaction, holding the settings lock, for
  exactly as long as the hold needs to queue; `lock_timeout` doesn't count
  sleep. The same trigger serves T1's test.

### T4. The log test misses three rules

- **Where:** `crates/sekisho-server/tests/log.rs:42-50,83`;
  `crates/sekisho-server/src/log.rs:41-51,85,96`.
- **What and evidence:**
  - `say()` has no line at `error`, and `AT_ERROR` is all `false`. If `error`
    meant `LevelFilter::OFF`, the test would pass and an admin's `error` would
    hide every failure.
  - Sekisho's own lines are all `sekisho_server`. If the prefix `sekisho`
    became `sekisho_server`, the test would pass, while the hooks', store's and
    MCP crates' `debug` lines never show.
  - `init` is tested with a bad value only. Nothing checks that unset and
    blank mean `info`, or that a good value is the one used.
- **Fix:** add `error!` lines for `sekisho_server` and `rmcp::service`, both
  shown at every level, and a `debug!` line with target `sekisho_hooks::authz`.
  Move the reading of the variable out of `init` into a function that returns
  the level, and test it with `None`, `""`, `" "`, `"debug"` and `"inof"`.

### T5. The testkit's list of changes lacks the three new ones

- **Where:** `crates/sekisho-testkit/src/audit.rs:103-133`.
- **What:** `CHANGES` says it holds the events that record a change "to ... a
  setting", and `rows_but_changes` promises to leave out "what a test sets up".
  `audit.log_level_changed`, `audit.retention_changed` and
  `audit.legal_hold_changed` aren't in it. A test that sets one up would get
  its row as if a call had made it. No test does so today.
- **Fix:** add the three full names. Not the prefix `audit.`, which would also
  hide `audit.started`, `audit.records_lost` and `audit.retention_applied`.

### D1. SOC 2 doesn't ask for 12 months

- **Where:** `docs/audit.md:549`: "PCI DSS and SOC 2 expect 12 months for
  security records, which the default keeps. A shorter `security_days`
  doesn't."
- **Evidence:** PCI DSS 10.5.1 sets 12 months. SOC 2's criteria set no period;
  the project's own research says only that 12-month audit periods are common.
  An admin may cite this line to an auditor.
- **Fix:** "PCI DSS asks for 12 months of security records, and a SOC 2 audit
  often covers 12 months. The default keeps that long; a shorter
  `security_days` doesn't."

### D2. The end of an agent call doesn't always outlive the call

- **Where:** `docs/audit.md:551-552`: "is kept as long as security records, so
  it outlives the call's own record."
- **Evidence:** the bounds allow `security_days` 90 with `usage_days` 730
  (`install.rs`, `Retention::errors`; the API test saves 90/30/90 and
  3650/730/3650, each field on its own). Then the end goes first.
- **Fix:** "The end of an agent call (`agent.call_ended`) is kept as long as
  security records, not as long as the call's own record. By default it
  outlives it."

### D3. A month goes by its end, not by its last record

- **Where:** `docs/audit.md:539-540`: "Records leave a whole month (UTC) at a
  time, once the month's last record is old enough".
- **Evidence:** `is_due` compares the first moment of the next month with
  `now - days`; no record is looked at. A month whose last record is from the
  3rd stays until its end is old enough, up to four weeks later than the
  sentence says.
- **Fix:** "Records leave a whole month (UTC) at a time, once the end of the
  month is as many days ago as you set; daily totals leave by the day."

### D4. What a waiting deletion holds up isn't said

- **Where:** `docs/audit.md:553-555`: "Deleting a month needs its table for a
  moment. A long read of the table, such as a `pg_dump`, puts the deletion off
  to a later hour".
- **Evidence:** the drop waits up to 1 s for ACCESS EXCLUSIVE, and inserts
  into the table queue behind it (`retention.rs:5-8`; the builder's report says
  so under Concerns). During a long dump that comes back every hour, for each
  table with a month due. An operator who sees the pause finds nothing about
  it.
- **Fix:** after the first sentence add: "While it waits for the table, at
  most a second, new records of that table wait too."

### D5. `shutting down` isn't logged at every level any more

- **Where:** `docs/running.md:47-48`: "stops on SIGTERM ... or Ctrl-C, and logs
  `shutting down`".
- **Evidence:** the line is `tracing::info!` (`main.rs:1358`). Until this
  change `info` was always on; at `warn` and `error` it no longer shows, and
  someone who looks for it would think the stop was a kill.
- **Fix:** "and logs `shutting down` at [`info`](#logs)".

## Checked, nothing to report

- Every test the brief names is there. Both classes' boundary falls on the
  same second (2025-04-01 00:00), with a second before it; the class per table,
  the hold in both kinds of transaction (`usage_days` 90 and 730), IDs, `busy`,
  the records, broken settings and the first tick are each asserted.
- Each test has a PostgreSQL container of its own, so `pg_locks` and the
  advisory lock aren't shared between parallel tests. `now` in 2025 keeps the
  store tests off today's partitions, and the server and offboarding tests are
  safe at the end of a month, since two months ahead are made.
- `audited.rs`, `EVENTS` and `audit_coverage.rs` agree; `13..=17` is right.
- Defaults, bounds, 10 s, one hour, statuses and bodies in the docs match the
  code. The upgrade note says what is deleted, when it first happens and how to
  stop it. The backfilled quarantines aren't copied again after they are
  deleted, as the page implies.
- `debug` lines in `crates/*/src` hold no token, prompt, argument or answer.
- Every link and heading anchor in `docs/` and `README.md` resolves. Nothing
  still says that there is no log setting or that records are never deleted.
  No private note, plan or task is named.
