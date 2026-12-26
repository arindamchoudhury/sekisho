# Task 12, review of the text: correctness

Read at `1511b30`. SQL was tried on a throwaway `postgres:18` (removed), and
`tracing-subscriber` 0.3.23 in a scratch crate. Sekisho's tests weren't run.

**Counts:** Critical 0, Important 7, Minor 5.

What holds: the three tables are partitioned by UTC month on `occurred_at`,
without a default partition or foreign keys; the triggers and privileges don't
block a drop; `spend_daily` isn't read by any code today, and budgets use the
table `spend` (`crates/sekisho-store/src/budgets.rs:448`, `520`), so deleting old
days can't change a budget. The four `audit.*` event names exist already
(`crates/sekisho-core/src/audit.rs:453-456`).

## Important

### 1. `DETACH PARTITION … CONCURRENTLY` then `DROP` can't be atomic with its record, and an interruption stops retention for that table

**Text:** "for each partitioned table, `DETACH PARTITION … CONCURRENTLY` then
`DROP` each monthly partition … records `audit.retention_applied` with the
partitions dropped".

**Evidence** (postgres:18, a table built as in `0026` and `partitions.rs`):

- In a transaction: `ERROR: ALTER TABLE ... DETACH CONCURRENTLY cannot run
  inside a transaction block`. So it can't share one with the drop, the record
  or a transaction-level lock.
- It waits for every transaction that holds a lock on the *parent*, also one
  that only wrote another month (waited 5.2 s for such a writer).
- Every pool connection has `lock_timeout = 30s`
  (`crates/sekisho-store/src/lib.rs:124-127`), and that ends the wait too. With
  3 s and an open reader: `canceling statement due to lock timeout`, and the
  partition stays with `inhdetachpending = t`. An export (Task 13) or `pg_dump`
  that runs for more than 30 s does this.
- After that, the rows are invisible through the parent, and the next
  concurrent detach of *any* partition of the table fails: `partition "ev_m1"
  already pending detach … Use … FINALIZE`. The text has no `FINALIZE` step.
- A crash between detach and drop leaves an ordinary table. It is no longer in
  `pg_inherits`, so a run that lists partitions doesn't find it: its records
  are kept for good, unseen, with nothing recorded. `partition_exists` goes by
  name (`partitions.rs:113-118`), so `ensure_partition_for` takes the month as
  made and an insert for it fails.
- A crash between the drop and the record leaves an unrecorded deletion.

**Change:** replace it with one short transaction per partition:

1. `set local lock_timeout = '1s'`;
2. take the settings lock and read the hold and the days (finding 2), then
   `PARTITION_LOCK`;
3. look the partition up in `pg_inherits`; nothing to do if it is gone;
4. `drop table <partition>` (no detach is needed first);
5. `record` the `audit.retention_applied` event;
6. commit.

This was tried: the drop and an insert into the same table commit together,
without a detach. On a lock timeout everything rolls back, and the partition is tried
again a few times and then at the next run. `DROP TABLE` takes ACCESS EXCLUSIVE
on the parent, and inserts queue behind it while it waits (an insert waited
until the drop gave up). So the short timeout is needed: with the pool's 30 s, the
audit writer could reach its own 30 s limit and drop records
(`writer.rs`, `retry_for`), and charges would wait as long. Tests: a reader
that holds the table leaves the partition attached and unrecorded, and the next
run drops it; an insert during the wait gets through.

### 2. A legal hold turned on during a run doesn't stop it

**Text:** "never while the legal hold is on", "a PostgreSQL advisory lock so one
replica runs it".

**What is wrong.** The lock only keeps two *runs* apart. A run that read "off"
goes on dropping after an admin's `PUT` has answered 200 with the hold on, and
its own record then follows the hold's. The same goes for a retention made longer
during the run. With a concurrent detach this can't be closed, since no
transaction-level lock can be held across it. A session-level lock on a pooled
connection has its own trouble: it stays on the connection when that goes back
to the pool, and a transaction left open elsewhere to hold it is ended by
`idle_in_transaction_session_timeout = 60s` (`lib.rs:124-127`).

**Change:** say that the settings' `PUT` and each deleting transaction (each
partition, the `spend_daily` rows, `model_call_ids`, later Task 16's
`drop_chunks`) take `lock_settings` (`install.rs:26`) and that the deletion reads
the hold and the days under it. Then once turning the hold on has answered,
nothing more goes. This also makes the separate run lock unnecessary. Also say
that a hold or a number of days that can't be read or is out of bounds deletes
nothing, as `session_lifetime_hours_in` treats its value. Test: hold the
settings lock with a transaction that turns the hold on, start a run, commit,
and nothing is dropped.

### 3. A `PUT` of the whole document can turn the legal hold off by accident

**Text:** "`GET /api/v1/audit-settings` and `PUT` (admin only): `{ log_level,
retention: {…}, legal_hold: { on, reason, since } }`".

**What is wrong.** Three unrelated settings share one replaced document with no
version check. Admin A reads it, B turns the hold on, A saves `log_level:
"debug"` with `on: false` from the earlier read. The hold is off, and the next
run drops what it protected, for good. The newest setting has one field, so its
pattern (`api/sign_in_settings.rs`) doesn't show the problem. `since` is
also in the body: a client could backdate it, and the text doesn't say whether it is
taken, ignored or refused.

**Change:** a section left out of the `PUT` stays as it is (or use `PATCH`, or
three routes), each section is compared, written and recorded on its own under
the settings lock, and a section that is unchanged isn't written or recorded.
`since` is the server's, answered and never taken. Bounds that link
two values (`traces_days` at most `usage_days`) are checked on the result.
Test: changing the log level alone leaves a hold that was turned on in between.

### 4. `model_call_ids` is only in the note: no rule, interface, order or test

**Text:** "`model_call_ids` … must be cleaned too. Remove an ID only once its
`model_calls` row is gone and no late or repeated report can still come";
`apply_retention` then lists only the partitioned tables and `spend_daily`.

**What is wrong.** A builder who follows **Interfaces** leaves the table growing
by a row per model call for ever; one who follows the note must invent the
rule, and a wrong one charges twice, since the ID is all that stops a repeat
(`model_calls.rs:162-182`) and `call_state` answers `Lost`, "charge it", for an
unknown ID of a replica that is gone (`replicas.rs:87-91`).

**A safe rule.** What can still come after an ID was taken: a retry within
half a second (`CHARGE_RETRIES`), an estimate up to an hour after the stream
stalls (`STALLED`), and a report another replica keeps for at most 24 hours
(`FALLBACK_MAX`, `crates/sekisho-hooks/src/ratelimit.rs`). An ID and its row are
written in one transaction with the same `occurred_at`, so they belong to the
same month. Hence: delete the IDs whose `occurred_at` is before the first day
of the **oldest `model_calls` partition that still exists**. That is at least
30 days old, the smallest `usage_days`, against 24 hours. It is worked out from
the catalog on each run, so a crash after the drop is put right by the next.
Don't delete in the drop's own transaction, which holds ACCESS EXCLUSIVE on
`model_calls` and so stops charges.

**The index:** none is needed, so no migration. With 3 million rows, finding
that nothing is due took 0.07 s and a batch of 10,000 0.7 s, both by a
sequential scan; deleting 1.02 million at once took 0.6 s (that one with an
index). One statement per run is simpler than batches here: batches without an
index scan the table each time. If the builder adds an index anyway, it takes
migration 0030, which the Global Constraints give to Task 13.

**Change:** put the rule, the order (after the partitions) and the hold into
**Interfaces**, the smallest `usage_days` as something that must stay well above
`FALLBACK_MAX`, and tests: an ID whose row is still there stays and its repeat
isn't charged; an ID older than the oldest partition goes; a failed partition
drop keeps its IDs.

### 5. "no level logs a token or body" is false as soon as the level reaches the dependencies

**Text:** "what each level logs, and that no level logs a token or body"; "an
`EnvFilter` from `SEKISHO_LOG`"; the Global Constraint that no prompt, answer or
tool argument is ever written to a log line.

**Evidence.** `EnvFilter::new("debug")` applies to every crate. `serve` runs
Sekisho's MCP server on `rmcp` 3.10.0
(`crates/sekisho-mcp/src/services.rs:255`), which logs at `debug`:

- `tracing::debug!(%id, ?request, "received request")` (`rmcp`
  `src/service.rs:1588`): `CallToolRequestParams` derives `Debug` with its
  `arguments` (`src/model.rs:4409-4421`), which for an agent's tool is the
  message to the agent, a prompt;
- `tracing::debug!(%id, ?result, "response message")` (`service.rs:1641`): the
  agent's answer.

At `trace` it logs every event too (`service.rs:1488`), and axum logs why it
refused a body, with serde's text, which can quote a value from it
(`axum-core` `src/macros.rs`, target `axum::rejection`). `h2` leaves header
values and data out of its frames' `Debug`, and `sqlx` logs SQL without the
bound values, so those two are only noisy: one line per frame and per query.

**What would go wrong.** An admin who sets `debug` from the API writes people's
prompts and answers to every replica's log, against D357 and against the docs
this task adds.

**Change:** the level applies to Sekisho's own targets (those that start with
`sekisho`, and `audit`, which its own lines use: `a2a.rs:210`,
`authz.rs:544`, `585`); every other crate stays at `info` or the chosen
level, whichever logs less. Test: at the most detailed level, an agent tool's call leaves
neither its arguments nor its answer in the log.

### 6. "an invalid filter is refused" doesn't catch a typo, which turns the log off

**Text:** "`LogHandle::set(&self, filter: &str) -> Result<(), LogError>` (an
invalid filter is refused, the old one kept)"; "an invalid filter is refused".

**Evidence.** `EnvFilter::try_new("wran")` is `Ok`, read as `wran=trace`: the
crate `wran` at `trace` and nothing from any other. After reloading with it, an
`error!` printed nothing. `""` is `Ok` too, with the level `OFF`, and so is
`"off"`. `Targets` parses `"wran"` the same way.

**What would go wrong.** One mistyped setting silences every replica, errors
included, and the API answers 200.

**Change:** `log_level` and `SEKISHO_LOG` take one of `error`, `warn`, `info`,
`debug` (`trace` if wanted), and nothing else: 422 from the API, and `serve`
refuses to start on a bad variable, as it does for its others. With finding 5
no filter language is needed. The `Targets` filter in use today
(`main.rs:857`) can be put in `reload`, so the `env-filter` feature and its new
crates, and the `Cargo.toml` and lock changes, can go from the task.
If the owner wants filters per crate, that is a decision that contradicts
finding 5.

### 7. How a stored level reaches the replicas, and which of the two wins, isn't said

**Text:** "`SEKISHO_LOG` (default `info`)"; "`ChangeKind::AuditSettings`, so
every replica applies a new level".

**What is missing.**

- **Start.** `run_service` starts the log before `serve` connects to the store
  (`main.rs:869-875`, `906-915`), so the stored level must be read later. The
  text has no such step: after a restart a replica would log at `SEKISHO_LOG`
  while the API shows the stored level, and replicas would differ.
- **Precedence.** With `SEKISHO_LOG=debug` and `warn` stored, either could win,
  and `GET` has no answer for an install where nobody has set a level.
- **Who listens.** Notifications go to two loops today, the publisher
  (`app.rs:517`) and the auth cache (`cache.rs:1059`); each ignores kinds it
  doesn't know. A third `Store::listen` holds one more pool connection for good
  (`notify.rs`, "The stream holds one of the pool's connections"), of a pool that
  may be as small as 1 to begin with (`config.rs:180`).
- **A failed read.** If reading the setting fails when the notification comes,
  that replica keeps the old level until the next change. The publisher and the
  cache both have a timer for this.
- **The e2e build** adds `LOG_TARGET` at `debug` (`main.rs:858-859`), which e2e
  tests read. A `set` that replaces the filter would take it away.
- **A filter for the whole subscriber.** The comment at `main.rs:860-862` says a
  filter on the output layer lost lines. `reload` can wrap either kind.

**Change:** `serve` subscribes, then reads the stored level and applies it, again
on `AuditSettings` and on a timer. A stored level wins over `SEKISHO_LOG`, which
counts until the store is read and where none is stored; `log_level` is `null`
until set, and `null` in a `PUT` goes back to the variable. Say that `migrate`,
`admin-link` and `gateway-agent` go by `SEKISHO_LOG` alone. The handle reloads
the whole subscriber's filter and always adds the e2e target. (Our call,
in keeping with D354; the owner may want to confirm the precedence.)

## Minor

### 8. "plus one month of margin" can be read two ways, and gives a shortened retention no protection

**Text:** "whose **whole range** ends before `now` minus its class's days, plus
one month of margin"; `shortening_retention_waits_for_the_margin`.

`end < now - days + 1 month` drops a month too early, and
`end + 1 month < now - days` a month late. Only the second can be meant: the
first breaks Review Focus 3. With it, a usage record set to 90 days is kept for
up to about 152 (its month, the days, the margin). Whole months already keep
every record at least its days, so the margin adds a month of data and no
safety. It doesn't make a shortening wait either: it is counted from a record's
age, not from the change, so going from 730 days to 30 drops nearly two years of
partitions at the next run. D351 and the design have no margin.

**Change:** drop the margin: "a partition goes when the first instant of the next
month, UTC, is at or before `now - days`", up to about 121 days for 90. Rename the
test to say that a partition still partly inside the shorter window
stays. If a shortening should be able to be taken back, that needs a stored time
of the change and a wait from it, which is the owner's choice. Either way
`docs/audit.md` gives the longest time a record is kept. Say also that
`spend_daily` goes by day, `day < (now - days)` in UTC, with no margin.

### 9. The time comes from each replica's own clock

`apply_retention(now)` gets the host's time if it is called like
`ensure_partitions` (`app.rs:384`). One replica whose clock is a few years ahead
drops everything, and nothing brings it back. `replicas.rs` uses the database's
clock for a smaller risk. Say that the loop passes the database's time
(`clock_timestamp()`), and that `now` is a parameter for tests.

### 10. "daily" leaves the first run open

`start_partition_upkeep` skips its first tick, since the start has done that
work (`app.rs:379-380`). A retention loop copied from it never runs on an
install that restarts more often than once a day. Say: at start, then every 24 hours,
in a task of its own, with a failure logged and tried again within an hour.

### 11. A run that removes nothing should record nothing

"records `audit.retention_applied`" on each run gives every replica a row a day,
each with an empty list. Say: one record per transaction that removed
something, with the partition, or the days and number of rows for
`spend_daily`. Without this `two_replicas_apply_retention_once` can't
count records either.

### 12. The finding about `main.rs` is out of date

`main.rs:850-852` and `with_max_level(Level::INFO)` are gone. It is now
`init_logs`, `main.rs:854-867`, with `Targets` and the e2e target, called from
`run_service` (`main.rs:870`). The **Files** list should name that function as
what `log::init` replaces.
