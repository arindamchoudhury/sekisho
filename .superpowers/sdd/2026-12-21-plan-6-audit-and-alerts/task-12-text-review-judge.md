# Task 12, text review: the judge's verdict

2026-12-26, against `1511b30`. R1 = correctness, R2 = plan, R3 = tests and
docs. Every upheld point was read again in the code, the design or the
dependency's source. Checked by running (all removed afterwards):

- **`postgres:18`** with the real `0026` and `0027` and partitions made as
  `partitions.rs` makes them. `DROP TABLE <partition>` in a transaction with an
  insert into the same parent commits (13 ms for 200,000 rows). The append-only
  triggers don't fire. It takes ACCESS EXCLUSIVE on the parent: with a reader
  of *another* month open, the drop failed after its 1 s `lock_timeout` with
  `55P03`, the partition stayed attached (`inhdetachpending` false), and an
  insert sent meanwhile waited 0.65 s and got through. A drop beside an
  uncommitted `create … like` + `attach` waited and worked, without a deadlock.
  `lock_timeout` also ends a wait for `pg_advisory_xact_lock` (`55P03`).
- **`model_call_ids`** with 8,000,000 rows (1.2 GB, no index on
  `occurred_at`): finding nothing due 0.4 s; deleting 2.4 million rows in one
  statement 1.4 s.
- **`tracing-subscriber` 0.3.23**: `reload::Layer<Targets, Registry>` as the
  whole subscriber's filter, six reloads. `with_target("sekisho", …)` matches
  every `sekisho_*` target, other crates' `debug` stays out, and
  `sekisho_hooks::context` stays at `debug` at every level.

**17 upheld (0 Critical, 11 Important, 6 Minor), 14 rejected, 0 questions for
the owner.** All choices below are our call; D351 and D354 stay as decided.
The whole corrected task is at the end; the K points say what changed and why.

## Upheld

### K1 (Important). A saved log level could lift a legal hold (R1 3, R2 I1)

All settings routes replace their whole body, so a body read before another
admin turned the hold on turns it off again. **Three resources**, each a whole
`PUT` like the others, not one with partial sections: `/api/v1/log-level`,
`/api/v1/audit-retention`, `/api/v1/legal-hold`. It is the API's own pattern,
and it gives each route one event in `AUDITED`. `since` is the server's and is
refused in a `PUT` (400, unknown field).

### K2 (Important). `DETACH … CONCURRENTLY` can't be recorded with its drop, and breaks when interrupted (R1 1, R2 I8, R3 6)

**`DROP TABLE` in one short transaction per partition**, with its
`audit.retention_applied` record, under `set local lock_timeout = '1s'`. No
detach, so no pending detach, no orphan table, no `FINALIZE`. A table in use
is left for the next run. Inserts wait at most that second.

### K3 (Important). A hold turned on during a run doesn't stop it, and what it stops isn't said (R1 2, R2 I2, R3 6)

Each deleting transaction takes `lock_settings` first and reads the hold and
the days under it; turning the hold on takes the same lock. So once the `PUT`
has answered, no record goes. That also makes a lock for the run unnecessary.
**Scope:** the hold stops everything retention deletes: partitions,
`spend_daily`, and traces from Task 16. D351's sentence is about the three
classes of records, and the text already leaves `purge_sign_in_records` alone:
those are used-up sessions, links and codes whose events are in the audit.
`model_call_ids` isn't cleaned while the hold is on either.

### K4 (Important). Nothing cleans `model_call_ids` (R1 4, R2 I5, R3 4)

**Rule:** delete the IDs whose `occurred_at` is before the first day of the
oldest `model_calls` partition still attached. **Why a repeat can't be charged
again:** the ID and the row are written in one transaction with the same
`occurred_at`, the request's start. After the ID is taken, what can still come
is a retry within half a second, an estimate up to `STALLED` (1 h) after the
stream's last change, and a report another replica keeps for at most
`FALLBACK_MAX` (24 h) before it charges (`left_to_us` answers `true` when
overdue, and only the ID then stops a second charge). The smallest usage
setting is 30 days, so an ID is at least 30 days old when it goes. The rule
reads the catalog, not what this run did: a table in use keeps its IDs, and a
run that broke off is made good by the next. One statement, after the
partitions, without the settings lock (an ID is no record; the statement checks
the hold itself). **No index and no migration**: measured above.

### K5 (Important). At `debug`, `rmcp` logs prompts, tool arguments and answers (R1 5, R3 1, part of R2 I7)

True: `rmcp-3.10.0/src/service.rs:1588` and `:1641` log the request and the
result with `Debug`, and `ask_<agent>` runs through it
(`sekisho-mcp/src/services.rs:255`). It breaks a Global Constraint. **The level
applies to targets that start with `sekisho` and to `audit`; every other crate
stays at `info`, or at the level when that is quieter.** I read each `debug!`
line of Sekisho's own (there is no `trace!`): none holds a token, a prompt, an
argument or an answer.

### K6 (Important). A mistyped filter silences every replica and answers 200 (R1 6, R2 I7, R3 2)

True: a bare word that is no level is a target name. **The setting and
`SEKISHO_LOG` are one word: `error`, `warn`, `info` or `debug`.** Anything else
is 422 on `log_level`, and for the variable the command doesn't start and names
it. No `trace` (nothing of Sekisho's logs at it), no `off`, no per-crate
filters. So `Targets`, already in use, is enough: **no `env-filter` feature, no
`Cargo.toml` or `Cargo.lock` change, no `pin-versions.sh`.**

### K7 (Important). Which level wins, and how a replica gets it, isn't said (R1 7, R2 I6, R3 7)

**A stored level wins on every replica; `SEKISHO_LOG` counts until the
database was read, and while none is stored. `null` clears it.** **Each
replica reads the stored level at start and then every 10 seconds**, instead of
a `ChangeKind`: one small read, no third `LISTEN` connection, no change to
`AppState::new` or to the publisher (which drains notifications it doesn't
want), and a restart, a missed notification and a failed read are covered by
the same line. D354 asks for a setting at run time, not for an instant one.

### K8 (Important). "Plus one month of margin" (R1 8, R2 I3, R3 5)

No decision has it. It keeps usage records up to 151 days where D351 says 90,
can be read as dropping a month too early, and protects nothing when an admin
shortens the setting. **Dropped.** Rule: the partition of month M goes when
`first day of the month after M, 00:00 UTC <= now - days`. No month arithmetic.
Example, usage at 90 days: January 2025 ends on 1 February and goes at
2025-05-02 00:00 UTC. A record is kept at least its days and at most 31 days
more. `spend_daily`: rows whose `day` is before the UTC date of `now - days`
(the same rule for one day).

### K9 (Important). A minimum equal to the default means two classes can't be lowered (R2 I4)

D351 says "each settable"; the text let security and spend only go up. The
research proposed lower minimums (`plan-6-standards.md`, section 6), and with
365 days nobody can keep names and addresses for a year or less. **Security
90–3,650 days, usage 30–730, spend 90–3,650**; defaults as decided. The docs
name the 12 months PCI DSS and SOC 2 expect. The 30 is also K4's lower bound.

### K10 (Important). The named tests miss the classes and the boundary, or can't be written (R3 3, 4, 5, 6, 8, 10)

The three class days, the exact moment a month goes, `spend_daily`, the IDs, a
busy table and a hold set mid-run had no test; `log::init` sets the process's
only subscriber and writes to standard output, so it can't be tested as
described; `legal_hold_stops_every_drop` could pass with nothing due. The test
list below replaces Step 1. `now` in the store's tests is fixed in 2025, so
the partitions that `migrate` makes today are always newer.

### K11 (Important). Pages that would promise "Sekisho doesn't delete them" (R3 9, 14; R2 M3, M6, M8)

True for `docs/audit.md:12` and `docs/budgets-and-spend.md:205-206`; the
second page wasn't listed. Also upheld: `docs/audit.md:332` (the `audit` lines
stop at `warn`, the records don't), `docs/running.md:154`, offboarding, and
what the hold doesn't cover. An agent call's end (`agent.call_ended`) is in
`audit_events`, so it is kept as long as security records: accepted and
documented; moving it isn't worth a table. Exact sentences below.

### K12 (Minor). When the loop runs, and by which clock (R1 9, 10; R2 M4, M7; R3 7)

**Hourly, the first run an hour after `serve` starts.** Copying
`start_partition_upkeep` with a day would never delete on an install that
restarts daily; hourly makes that moot, serves as the retry, and costs one
catalog read. The first hour lets an admin turn the hold on after restoring an
old backup. The time is the database's, since a host clock years ahead would
delete everything for good. A setting that can't be read deletes nothing.

### K13 (Minor). What the records hold (R1 11, R2 M1)

As below: nothing for the same value (D378), one `audit.retention_applied` per
transaction that removed something, none for a run that removed nothing.

### K14 (Minor). Files, coverage tables and the stale finding (R1 12, R2 M2, M8, R3 8, 15)

`main.rs:850-852` with `with_max_level` is gone; it is `init_logs`,
`main.rs:854-867`, with `Targets` and the e2e build's debug target.

### K15 (Minor). `traces_days` has no effect before Task 16 (R2 M5, R3 12)

The field moves to Task 16 (text below).

### K16 (Minor). "Keep records longer by exporting them" describes Task 13 (R2 M3, R3 11)

Moved to Task 13's docs (text below).

### K17 (Minor). The choices aren't in the design (R2 I4's last part)

Text for 9.11, section 14 and `decisions.tsv` below.

## Rejected

- **A new `ChangeKind`, a listener and a timer for the level** (R1 7, R3 7;
  the text itself): K7's 10-second read does all three jobs.
- **A third version of one route with optional sections or `PATCH`** (R1 3,
  R2 I1's alternative): three routes follow the pattern there is.
- **Finishing pending detaches, looking for detached tables by name, and tests
  that detach or kill a session** (R2 I8, R3 6): without a detach neither state
  can arise.
- **An index on `model_call_ids`, migration 0030 and moving Tasks 13, 14, 16
  up** (R2 I5): not needed at 8 million rows.
- **Deleting IDs in batches** (R2 I5, R3 4): without an index each batch reads
  past the rows the last ones left; one statement is faster and simpler.
- **`PARTITION_LOCK` in the drop** (R1 1, step 2): ordinary table locks already
  order a drop and an attach (tried).
- **Several tries within a run** (R1 1): the next hour is the retry, and each
  try holds writers up for a second.
- **A delay of 7 days, or an alert, before a shorter setting acts** (R2 I3,
  I4): only a "should" of the research; D351 has no delay, ACH and Obot have
  none, and the change is recorded with who made it. It acts at the next run,
  and the docs say so.
- **Asking the owner about the margin and the bounds** (R2 I3, I4, R3 5): K8
  and K9 carry out D351 as worded.
- **Always keeping the `audit` lines at `info`** (R2 M8's alternative): then
  `warn` wouldn't mean `warn`. The records are the system of record.
- **A `trace` level, or `target=level` in the variable** (R1 6, R2 I7, R3 2).
- **A real `ask_<agent>` call at the most detailed level** (R1 5, R3 1): the
  filter decides by target, so a line with `rmcp`'s target proves it; the
  repository's flow tests at `TRACE` stay.
- **A new e2e test for the level, and e2e `mcp` and `a2a`** (R3 3, 13):
  changing the shared stack's level endangers later suites. One suite that
  reads the hook's debug line (`hosts`) proves the filter. `docs/README.md`
  says what isn't proven end to end.
- **`"audit."` in testkit's `CHANGES`** (R2 M2): it would hide `audit.started`
  and `audit.records_lost` from the tests that look for them (R3 is right).

## Questions for the owner

None. Three of our calls the owner may want to hear: the margin month is gone
(K8), security and spend records can be lowered to 90 days (K9), and a shorter
setting acts within the hour, without a waiting time.

---

## The corrected Task 12

Replaces everything from "### Task 12" to the line before "### Task 13".

````markdown
### Task 12: The log level, retention and legal hold (D351, D354, D360)

**Text reviewed before building (2026-12-26):** three Opus reviewers and a
judge (`task-12-text-review-judge.md` in the ledger folder): 11 Important and
6 Minor points upheld and applied below. The choices they settled are our
calls, part of D351 and D354.

**Found in the code (2026-12-26):**
- `init_logs` (`crates/sekisho-server/src/main.rs:854-867`) logs at `info`
  through `Targets`, as the whole subscriber's filter (a per-layer one lost
  lines in the e2e stack). The e2e build also keeps
  `sekisho_hooks::context` at `debug`, which three e2e suites read.
- `rmcp`, on which Sekisho's own MCP server runs, logs whole requests and
  results at `debug`: prompts, tool arguments and answers.
- `model_call_ids` (one row per model call) is what makes a repeat count once.
  After an ID is taken, a report can still come for at most 24 hours
  (`FALLBACK_MAX`).
- `DETACH … CONCURRENTLY` can't run in a transaction, so not with its record.
  `DROP TABLE` of a partition can, and takes ACCESS EXCLUSIVE on the parent.

**Files:**
- Create: `crates/sekisho-server/src/log.rs`,
  `crates/sekisho-store/src/audit/retention.rs`,
  `crates/sekisho-server/src/api/audit_settings.rs`
- Modify: `crates/sekisho-server/src/lib.rs` (`pub mod log`),
  `crates/sekisho-server/src/main.rs` (`log::init` instead of `init_logs`;
  `serve` starts the two loops), `crates/sekisho-server/src/app.rs`
  (`start_log_level`, `start_retention`), `crates/sekisho-server/src/api/mod.rs`
  (three routes), `crates/sekisho-server/src/api/audited.rs` (the three `PUT`s
  in `AUDITED` with one event each; their three `Writer::Pending(12)` lines
  go; `audit.retention_applied` becomes `Writer::By("retention, every
  hour")`), `crates/sekisho-store/src/install.rs` (the settings; the doc
  comment of `SETTINGS_LOCK` names them), `crates/sekisho-store/src/lib.rs`
  (exports), `crates/sekisho-store/src/audit/mod.rs` (the module),
  `crates/sekisho-store/src/audit/change.rs` (three record types),
  `crates/sekisho-store/src/audit/partitions.rs` (`partition_month`, the
  inverse of `partition_name`; the module comment on how one is dropped)
- Test: `crates/sekisho-store/tests/retention.rs` (new),
  `crates/sekisho-server/tests/log.rs` (new),
  `crates/sekisho-store/tests/admin_changes.rs`,
  `crates/sekisho-store/tests/offboarding.rs`,
  `crates/sekisho-server/tests/api.rs`,
  `crates/sekisho-server/tests/audit_coverage.rs` (`12..=17` becomes
  `13..=17`)
- Docs: `docs/audit.md`, `docs/running.md`, `docs/budgets-and-spend.md`,
  `docs/people-and-sign-in.md`, `docs/api.md`, `docs/README.md`
- Not changed: `Cargo.toml`, `Cargo.lock`, migrations, `ChangeKind`,
  `AppState::new`, `docs/cli.md` (there is no `sekisho` command for these).

**Interfaces: the log level**
- `sekisho_store::LogLevel { Error, Warn, Info, Debug }` with `as_str` and
  `parse(&str) -> Option<Self>` (exactly `error`, `warn`, `info`, `debug`).
- `log::init(variable: Option<&str>) -> Result<LogHandle, ConfigError>`:
  the value of `SEKISHO_LOG`; unset or blank is `info`; anything else that
  isn't a level is `ConfigError::Invalid { name: "SEKISHO_LOG", reason: "use
  error, warn, info or debug" }`. `run_service` prints that error to standard
  error (no log exists yet) and exits with `FAILURE`. It holds for `serve`,
  `migrate`, `admin-link` and `gateway-agent`.
- `log::subscriber(level: LogLevel, writer) -> (impl Subscriber, LogHandle)`
  builds `registry().with(reload).with(fmt::layer().with_writer(writer))`,
  where `reload` wraps the `Targets`; `init` installs it on standard output.
- The `Targets` for a level: `sekisho` (a prefix, so every `sekisho_*` crate)
  and `audit` at the level; everything else at the level or `info`, whichever
  logs less; with the `e2e` feature also `sekisho_hooks::context::LOG_TARGET`
  at `debug`, always.
- `LogHandle::apply(&self, stored: Option<LogLevel>)` sets the stored level,
  or the variable's when there is none. It reloads only when the level
  differs from the one in use.
- `app::start_log_level(store, handle, every) -> JoinHandle<()>`: reads the
  stored level and applies it, at once and then `every`
  (`LOG_LEVEL_EVERY` = 10 s). A failed read keeps the level in use and is
  logged as an error. `serve` starts it right after `Store::connect`.
- `Store::log_level() -> Result<Option<LogLevel>>`,
  `Store::set_log_level(Option<LogLevel>, now, &AuditContext) -> Result<()>`:
  `install_settings` row `log_level`; `None` deletes the row. A stored value
  that isn't a level is an error (`bad_column`).

**Interfaces: retention and the hold**
- `Retention { security_days, usage_days, spend_days: i64 }`, one
  `install_settings` row `audit_retention` holding it as JSON. Without the row:
  365, 90, 400. Bounds: security 90–3,650, usage 30–730, spend 90–3,650. A
  stored value that can't be read or is out of bounds is an error. A comment
  at the 30 says that it must stay far above `FALLBACK_MAX` (24 h).
  `Store::audit_retention()`, `Store::set_audit_retention(&Retention, now,
  &AuditContext)`.
- `LegalHold { reason: String, since: OffsetDateTime }`, one row `legal_hold`
  as JSON: the hold is on while the row is there. A row that can't be read is
  an error. `Store::legal_hold() -> Result<Option<LegalHold>>`,
  `Store::set_legal_hold(reason: Option<&str>, now, &AuditContext) ->
  Result<Option<LegalHold>>`: `Some` turns it on with `since` = `now`, or,
  while it is on, changes the reason and keeps `since`; `None` turns it off.
- All three setters take `lock_settings`, compare, write and record in one
  transaction. The same value again writes and records nothing.
- `Store::database_time() -> Result<OffsetDateTime>`: `select
  clock_timestamp()`.
- `Store::apply_retention(&self, now: OffsetDateTime) ->
  Result<RetentionReport>`, with `RetentionReport { held: bool, dropped:
  Vec<String>, spend_rows: u64, ids: u64, busy: Vec<&'static str> }`. `now`
  is the database's time; tests choose it. In this order:
  1. Read the hold and the days. An error ends the run: nothing is deleted.
     With the hold on, return with `held`.
  2. For `audit_events` (security days), then `tool_calls`, then `model_calls`
     (usage days): list the attached partitions from `pg_inherits` and turn
     each name into its month (`partition_month`; a name it can't read ends
     the run with an error). A month is due when the first day of the next
     month, 00:00 UTC, is at or before `now - days`. For each due month,
     oldest first, one transaction:
     `set local lock_timeout = '1s'`; `lock_settings`; read the hold and the
     days again (hold on: roll back and return with `held`; no longer due:
     skip); check in `pg_class` and `pg_inherits` that it is still attached
     (another replica may have dropped it: skip); `drop table <partition>`;
     record `audit.retention_applied`; commit.
  3. `spend_daily`, one transaction with the same first three steps: `delete
     from spend_daily where day < $1`, `$1` being the UTC date of `now -
     spend_days`. Record it when a row went.
  4. `model_call_ids`, last, one statement: `delete from model_call_ids where
     occurred_at < $1 and not exists (select from install_settings where name
     = 'legal_hold')`, `$1` being the first day, 00:00 UTC, of the oldest
     `model_calls` partition attached now. None attached: delete nothing. Not
     recorded: an ID is no record, and its call's month was.
  A lock not had within the second (`55P03`) rolls that transaction back, adds
  the table to `busy` and goes on with the next table. Any other error ends
  the run.
- `app::start_retention(store, every) -> JoinHandle<()>`, `RETENTION_EVERY` =
  1 hour, in a task of its own, started by `serve` beside
  `start_partition_upkeep`. The first run comes one `every` after the start,
  so an admin who restored an old backup can turn the hold on first. Each run
  takes `database_time()`. It logs at `info` what it removed, at `warn` the
  tables that were in use, and an error as an error; the next hour tries
  again.
- `purge_sign_in_records` and `prune_a2a_ids` are unchanged and go on under a
  hold: used-up sessions, links, codes and IDs, whose events are in the audit.
- Offboarding never deletes audit, model-call or tool-call rows or daily
  totals (D351); names stay as copied.

**Interfaces: the API** (admins; 403 for others, 401 for nobody, on `GET` and
`PUT`). Each `PUT` replaces its own resource and answers what `GET` answers. An
unknown or missing field or a wrong type is 400; a value out of bounds is 422
naming the field.

| Route | Body |
|---|---|
| `/api/v1/log-level` | `{"log_level": "debug"}`, or `null` to go back to `SEKISHO_LOG`. The field must be there. `GET` answers the stored level, `null` when none is. Another word: 422 on `log_level` |
| `/api/v1/audit-retention` | `{"security_days": 365, "usage_days": 90, "spend_days": 400}`, all three required |
| `/api/v1/legal-hold` | `PUT` `{"on": true, "reason": "…"}` or `{"on": false}`. Answers `{"on", "reason", "since"}`, the last two `null` while it is off. `since` in a `PUT` is 400. 422 on `reason`: with `on: true` missing, blank, over 500 characters or with a control character (it is trimmed first); with `on: false` present |

**Records**, each with the target kind `setting` and a state before and after:

| Event | Target's name | State |
|---|---|---|
| `audit.log_level_changed` | `log_level` | `{log_level}`, `null` when none is stored |
| `audit.retention_changed` | `audit_retention` | the three days; `before` holds the defaults the first time |
| `audit.legal_hold_changed` | `legal_hold` | `{on, reason, since}`; when it is turned off, `before` has the reason it had |

`audit.retention_applied`: actor `system`, outcome `success`, target kind
`table` and the table's name; `details` is `{"month": "2025-01", "days": 90}`
for a partition and `{"before": "2024-02-26", "days": 400, "rows": 123}` for
`spend_daily`. A run that removed nothing records nothing.

- [ ] **Step 1: Write the failing tests.**
  `crates/sekisho-store/tests/retention.rs` (partitions through
  `ensure_partition_for`, that of `now` too, since the record goes there; rows
  by SQL; `now` fixed in 2025, so today's partitions are always newer):
  - `each_class_keeps_its_own_days_to_the_second`: months 2024-02, 2024-03,
    2024-11, 2024-12, 2025-01, 2025-03 and 2025-04 in all three tables, the
    defaults.
    At 2025-03-31 23:59:59 UTC, `audit_events` loses 2024-02 only, the two
    others lose 2024-02, 2024-03 and 2024-11. At 2025-04-01 00:00:00,
    `audit_events` loses 2024-03 and the two others 2024-12. One record each,
    with its month and days. Lowering `usage_days` to 30 then takes 2025-01
    from the two usage tables and nothing from `audit_events`.
  - `daily_totals_go_by_their_day`: 400 days, at 2025-04-01 00:00:00:
    2024-02-25 goes, 2024-02-26 stays; the total of a day whose `model_calls`
    month is gone is still there; one record with `rows`.
  - `an_id_goes_only_after_its_call`: calls made with `record_model_call` in a
    month that goes and in one that stays. The first's ID is gone, the
    second's stays and recording it again answers `new: false` and charges
    nothing. While a reader keeps `model_calls` in use, the month and its IDs
    stay.
  - `a_legal_hold_stops_every_deletion`: due months, days and IDs all stay,
    `held` is true and nothing is recorded; turned off, the same ones go.
  - `a_hold_turned_on_during_a_run_stops_the_rest`: an open transaction that
    read `audit_events` makes the run wait there; `set_legal_hold` starts
    waiting behind it (seen in `pg_locks`); when both are done, `tool_calls`
    and `spend_daily` have lost nothing and `held` is true.
  - `a_table_in_use_is_left_for_the_next_run`: a reader of `tool_calls` keeps
    its months, `busy` names it, it has no record, the other tables' months
    go, and an insert into `tool_calls` sent meanwhile gets through. Once the
    reader ends, the next run drops and records them.
  - `two_runs_at_once_drop_and_record_once`: two `apply_retention` at the same
    time, one record per month; a third removes and records nothing.
  - `an_unreadable_setting_deletes_nothing`: a broken `audit_retention`, days
    out of bounds, and a broken `legal_hold`: an error each, and everything is
    still there.
  `crates/sekisho-store/tests/offboarding.rs`:
  - `offboarding_keeps_the_persons_records`, in the three tables and
    `spend_daily`. It passes at once: nothing deletes them.
  `crates/sekisho-store/tests/admin_changes.rs`:
  - `the_log_level_retention_and_hold_are_recorded`: the states above, the
    defaults in the first `before`, nothing for the same value, a new reason
    keeps `since`, turning the hold off keeps its reason in `before`.
  `crates/sekisho-server/tests/api.rs`:
  - `admins_read_and_replace_the_log_level`, `…_the_audit_retention` and
    `…_the_legal_hold`, like
    `admins_read_and_replace_the_sign_in_settings`: the defaults; both ends of
    each bound taken and one past each refused; `inof`, `off`, `trace`, the
    empty string and `sekisho=debug` refused; 400, 401, 403 and 422 as above;
    a level saved after another admin turned the hold on leaves it on.
  - `old_records_go_by_themselves`: `start_retention` every 50 ms drops a
    month of 2024; with an hour, that month is still there after 200 ms.
  `crates/sekisho-server/tests/log.rs`, one test in a process of its own for
  the subscriber (a scoped one loses events while other tests run) and one
  that starts the program:
  - `the_level_follows_the_variable_then_the_setting`: `log::subscriber` at
    `warn` into a buffer, installed once, `start_log_level` every 50 ms.
    `info` is hidden; after `set_log_level(debug)` a `debug` line of
    `sekisho_server` shows and one with the target `rmcp::service` doesn't,
    while its `info` line does; after a broken stored value the level stays;
    after `None` it is `warn` again.
  - `a_bad_log_level_stops_the_start`: `SEKISHO_LOG=inof sekisho migrate`
    fails before it needs a database, and standard error names
    `SEKISHO_LOG`.
- [ ] **Step 2: Run** them. Expected: FAIL, except
  `offboarding_keeps_the_persons_records`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p sekisho-store -p sekisho-server`, clippy
  and fmt, then e2e `hosts` (it reads the hook's debug line) and `audit`, once
  each. PASS.
- [ ] **Step 5: Docs,** written from the code as built:
  - `docs/audit.md`:
    - the opening: "**There is no command, API or page to read them yet.**
      Sekisho [deletes them when they are old
      enough](#how-long-records-are-kept)." The paragraph on append-only
      tables ends: "The only way a record leaves is with its whole month."
    - a new section "How long records are kept", before "What isn't
      recorded": a table (kind, tables, default, bounds, longest a record
      stays: 31 days more than set for the monthly tables, a day more for
      `spend_daily`); `GET` and `PUT /api/v1/audit-retention`; "Records leave
      a whole month (UTC) at a time, once the month's last record is old
      enough"; Sekisho looks every hour, first an hour after it starts; "A
      shorter setting acts at the next look, and what is deleted can't be
      brought back. To keep more, raise the setting or turn on the legal hold
      before the records are due"; PCI DSS and SOC 2 expect 12 months for
      security records; the end of an agent call (`agent.call_ended`) is kept
      as long as security records, so it outlives the call's own record; a
      long read of a table, such as a `pg_dump`, puts its deletion off to a
      later hour; a database backup keeps records past their time; "`serve`
      drops tables that `migrate` made, so both must use the same database
      role".
    - "Legal hold" under it: `GET` and `PUT /api/v1/legal-hold`, with the
      bodies. "While it is on, Sekisho deletes no audit record, model, MCP or
      agent call or daily total, for the whole install. Once the request has
      answered, nothing more goes. It doesn't bring back what is gone. It
      doesn't cover ended sessions and used links, which are removed after a
      week and whose events are in the audit, what an admin deletes, or the
      logs of Sekisho, Dex and agentgateway. The reason is kept in the audit:
      put no personal data in it."
    - the four events in the tables of events, and "Quarantines from before":
      "Those older than the retention of security records are deleted again
      with their month; the entry's `quarantine_history` keeps them."
    - the sentence on log lines: "Each refusal is also a line in the server's
      log at `info`, … At the levels `warn` and `error` those lines stop; the
      records don't."
  - `docs/running.md`: `SEKISHO_LOG` in the settings table ("`error`, `warn`,
    `info` or `debug`; default `info`. Also read by `migrate`, `admin-link`
    and `gateway-agent`. A level that an admin set wins over it on every
    `serve`"); "Logs" instead of "there is no setting for the level yet":
    what each level adds, `PUT /api/v1/log-level`, that every replica takes it
    within 10 seconds and `null` goes back to the variable, that it doesn't
    reach the gateway agent, and "`debug` is for Sekisho's own lines: the
    libraries it uses stay at `info`, since theirs can hold prompts and
    answers. No level logs a token, a prompt, a tool's arguments or an
    answer"; in the upgrade note, that this version starts to delete old
    records, with the link.
  - `docs/budgets-and-spend.md`: "Sekisho doesn't delete them" becomes "and
    Sekisho deletes them after 90 days or more"; daily totals after 400; both
    link to the new section. Budgets don't change.
  - `docs/people-and-sign-in.md`, Offboarding: "Their audit records, calls and
    daily totals stay, with their name, until they are [old
    enough](audit.md#how-long-records-are-kept)."
  - `docs/api.md`: the three routes. `docs/README.md`: the audit row, and in
    the list of what isn't proven end to end, "a log level set by an admin,
    the deletion of old records and the legal hold (each proven inside
    Sekisho only)".
  Ask, then commit `feat(audit): the log level as a setting, retention by
  class and a legal hold (D351, D354, D360)`.

---
````

## Changes elsewhere in the plan

- **Task 13**, Docs, `docs/audit.md`: add "how to keep records longer than
  their setting by exporting them, from Task 12's 'How long records are
  kept'".
- **Task 16**, Modify, `app.rs`: "the trace retention in Task 12's loop"
  becomes "the trace retention as the last step of `apply_retention`". Add to
  its **Interfaces**: "`traces_days` joins `/api/v1/audit-retention` and its
  record: default 30, 1–90, and at most `usage_days` (422 on `traces_days`,
  also when only `usage_days` was lowered); a stored value from before has
  none, which reads as 30. `drop_chunks`
  runs only with traces on, in a transaction of its own like the others: 1 s
  `lock_timeout`, `lock_settings`, the hold and the days read under it, and
  one `audit.retention_applied` (target `trace_spans`, `details` `{before,
  days, chunks}`) when a chunk went." Its `older_than` is `now - traces_days`
  with the run's `now`.
- **Line 236-237 (Review Focus 3)**, the file table, the Global Constraints
  and the migration numbers stay as they are.

## The design and the decisions (K17)

Section 9.11, after the retention paragraph:

> **How (our call, 2026-12-26, D351):** security records can be set from 90
> to 3,650 days, usage records from 30 to 730, daily totals from 90 to 3,650.
> A month's records go together once the last of them is old enough, so one
> is kept up to 31 days longer; there is no further margin, and a shorter
> setting acts at the next hourly run. Each month is dropped in one
> transaction with its record, which takes the lock that changing a setting
> takes, so nothing more goes once turning on the hold has answered. A table
> in use is left for the next run, a setting that can't be read deletes
> nothing, and the time is the database's. The hold covers what retention
> deletes, for the whole install, not used-up sign-in state or what an admin
> deletes. A model call's ID, which keeps a repeat from being charged, goes
> only after its month, when no report can come any more. The end of an agent
> call is kept as a security record. Log level, retention and hold are three
> resources, so saving one can't undo another.

After M3's paragraph:

> **How (our call, 2026-12-26, D354):** the level is `error`, `warn`, `info`
> or `debug`, for Sekisho's own lines; the libraries' stay at `info` or
> quieter, since `rmcp`'s `debug` lines hold prompts and answers. A level an
> admin set wins over `SEKISHO_LOG` on every replica, which reads it every 10
> seconds; clearing it goes back to the variable.

Section 14, in "Plan 6's calls", before "plan 6 is split": "retention's
bounds, by whole months without a margin, each dropped with its record, and a
hold that covers what retention deletes (D351); a log level of four words for
Sekisho's own lines, where the admin's wins over the variable (D354);".
`decisions.tsv`, D351 and D354: append "; how it is built is our call
(2026-12-26)" to the text. No new decision number.

## Is the task complete?

Yes, with all points applied: names, bounds, statuses, records, order, SQL,
tests and sentences are settled, no migration or dependency is added, and
nothing waits for the owner.
