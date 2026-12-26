# Task 12 review: the judge

2026-12-26, the uncommitted tree on `1511b30`. Read: the three reviews, the
brief, the report, the code, D351 and D354. No Sekisho suite was run. J1, J3
and J6 rest on SQL tried on a throwaway `postgres:18` (removed); the Rust below
was not compiled.

**Verdict: approve once fixed. Upheld: 0 Critical, 1 Important, 9 Minor.
Rejected: 2 (C1, T5). No defect found in what gets deleted: J1 to J3 and J7
are missing or fragile tests, J4 is a log line, the rest are docs sentences. I
found nothing the three missed.**

## Upheld

### J1 (Important; T1). No test notices if the days aren't read again before each deletion

Tried to disprove: `each_class_...` changes the days only between runs, and no
other test changes them during one. With `drop_month` or `delete_totals` using
the days from the start of the run, everything passes. An admin who raises the
days gets 200 and the run under way still drops the month, for good. The code
is right today; Important only because the loss is final and the brief names
the rule.

**Fix**, in `crates/sekisho-store/tests/retention.rs`. J3 uses the same helper.

Replace `until_waiting` with:

```rust
/// Waits until some session has or waits for a lock that `which` describes.
async fn until(store: &Store, which: &str) {
    let started = Instant::now();
    let sql = format!("select count(*) from pg_locks where {which}");
    while one(store, &sql).await == 0 {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no lock: {which}"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

async fn until_waiting(store: &Store, which: &str) {
    until(store, &format!("not granted and {which}")).await;
}

/// A run during which `change`, which changes a setting, is asked for while
/// the first month of `audit_events` is being deleted. The record of that
/// deletion waits, inside its transaction, until the change waits for the
/// settings' lock, so the change comes next however slow the machine is.
async fn run_with(store: &Store, change: impl Future<Output = ()>) -> RetentionReport {
    run(
        store,
        "create function wait_for_the_change() returns trigger language plpgsql as $$ \
         begin \
             for i in 1..6000 loop \
                 if exists (select from pg_locks \
                            where locktype = 'advisory' and not granted) then \
                     return new; \
                 end if; \
                 perform pg_sleep(0.005); \
             end loop; \
             raise 'nothing waits for the lock of the settings'; \
         end $$; \
         create trigger wait_for_the_change before insert on audit_events for each row \
         when (new.event = 'audit.retention_applied' and new.target_name = 'audit_events') \
         execute function wait_for_the_change()",
    )
    .await;
    let (report, ()) = tokio::join!(store.apply_retention(APRIL), async {
        until(store, "granted and locktype = 'advisory'").await;
        change.await;
    });
    report.unwrap()
}
```

Add the test:

```rust
/// The days are read again before each deletion, for a month and for the
/// daily totals.
#[tokio::test]
async fn days_raised_during_a_run_count_at_once() {
    let (store, _) = common::store().await;
    everything_due(&store).await;
    let longer = Retention {
        usage_days: 730,
        spend_days: 3650,
        ..DEFAULTS
    };
    let report = run_with(&store, async {
        store
            .set_audit_retention(&longer, APRIL, &system())
            .await
            .unwrap();
    })
    .await;
    assert!(!report.held);
    assert_eq!(report.dropped, ["audit_events_y2024m02"]);
    for table in ["tool_calls", "model_calls"] {
        assert_eq!(left(&store, table).await, ["2024-02", "2025-04"]);
    }
    assert_eq!(totals(&store).await, ["2024-02-25"]);
}
```

**Must fail when:** (a) `drop_month` uses the days `apply_retention` read at
its start; (b) alone, `delete_totals` does.

Tried on PostgreSQL 18: the trigger is cloned to the partitions and fires after
the `DROP TABLE` in the same transaction; it waited 3.3 s under
`lock_timeout = '1s'` without an error; the queued session got the advisory
lock before the run's next transaction, which then saw its row.

### J2 (Minor; T2). No test notices if the one-second lock limit goes

True: the pool's own `lock_timeout` is 30 s (`crates/sekisho-store/src/lib.rs`),
so without `LOCK_WAIT` the drop gives up with the same `55P03` and
`a_table_in_use_is_left_for_the_next_run` passes 30 s later. Minor: the code is
right, and nothing would be lost, only held up.

**Fix**, in that test, in place of the bare `add_tool_call` line:

```rust
    // Behind the drop, which gives up within a second. Without a limit of its
    // own it would wait for the connection's 30.
    let asked = Instant::now();
    add_tool_call(&store, end_of("2025-04")).await;
    let waited = asked.elapsed();
    assert!(waited < Duration::from_secs(10), "waited {waited:?}");
```

**Must fail when:** `sqlx::query(LOCK_WAIT)` is removed from `deleting`.

### J3 (Minor; T3). The hold's race test depends on one second

True, and it can only fail wrongly. The reviewer's trigger is the right cure,
with one correction: on a very slow machine the run's *next* deletions can
themselves give up on the settings lock (1 s) while the hold is being saved.
Then `held` may be false and `busy` isn't empty, with nothing deleted. So
`held` alone must not be asserted.

**Fix:** in `a_hold_turned_on_during_a_run_stops_the_rest`, replace everything
from `let reading = reader(...)` to the assertion on `report.held`, that one
included, with:

```rust
        let report = run_with(&store, async {
            let hold = store.set_legal_hold(Some("case 12"), APRIL, &system());
            assert!(hold.await.unwrap().is_some());
        })
        .await;
        // `busy` only if saving the hold took over a second.
        assert!(
            report.held || !report.busy.is_empty(),
            "{usage_days}: {report:?}"
        );
```

The assertions after it stay: what was dropped, both usage tables, the totals
and the IDs.

**Must fail when:** (a) the hold isn't read in `deleting`; (b) `lock_settings`
is removed from `deleting` (the helper finds no advisory lock).

### J4 (Minor; P1). A run that fails partway doesn't log what it deleted

True. The brief says each run logs at `info` what it removed;
`apply_retention` returns the error without the report. The audit has the
records, so Minor.

**Fix:** log where it commits. `tracing` is already a dependency of
`sekisho-store`.

- `crates/sekisho-store/src/audit/retention.rs`, `drop_month`, after
  `tx.commit().await?;`:
  `tracing::info!(table, month, days, "deleted a month of old records");`
- `delete_totals`, after its `tx.commit().await?;`:
  `tracing::info!(%before, days, rows, "deleted old daily totals");`
- `crates/sekisho-server/src/app.rs`, `apply_retention`: replace the whole
  `if !report.dropped.is_empty() || ...` block with

  ```rust
  if report.ids > 0 {
      tracing::info!(ids = report.ids, "deleted the request IDs of old model calls");
  }
  ```

`RetentionReport` and the `warn` line stay. No test: the store's tests can't
read the log without a new dependency, and the report stays asserted.

### J5 (Minor; D1). SOC 2 sets no 12 months

True: PCI DSS 10.5.1 does; for SOC 2 the project's own research
(`plan-6-standards.md:275`) says only "12-month audit periods common". The
brief asked for the sentence, but an admin may show it to an auditor.

**Fix**, `docs/audit.md`: "PCI DSS asks for 12 months of security records, and
a SOC 2 audit often covers 12 months. The default keeps that long; a shorter
`security_days` doesn't." In design 9.11, the last sentence of D351's decided
part becomes "PCI DSS 10.5.1 asks for 12 months of security records; SOC 2
audits often cover 12 months." That is the reason given, not the decision.

### J6 (Minor; D4). What a waiting deletion holds up isn't said

True, and "at most a second" would be wrong: the limit is for each lock. With
one reader on the parent and one on the partition an insert waited 1.57 s; two
seconds is the limit.

**Fix**, `docs/audit.md`, after "Deleting a month needs its table for a
moment.": "While it waits for the table, for two seconds at most, new records
of that table wait too."

### J7 (Minor; T4). The log test misses three rules

All three hold. If `error` hid everything, if the prefix covered
`sekisho_server` alone, or if an unset variable meant another level, no test
would fail.

**Fix:**

- `crates/sekisho-server/tests/log.rs`: add at the end of `say()`

  ```rust
  tracing::debug!(target: "sekisho_hooks::authz", "another crate at debug");
  tracing::error!(target: "sekisho_server", "ours at error");
  tracing::error!(target: "rmcp::service", "theirs at error");
  ```

  and the three texts, in that order, at the end of the list in `shown()`. The
  arrays become `[bool; 10]`, with these three at the end: `AT_ERROR` seven
  `false`, then `false, true, true`; `AT_WARN` the same three; `AT_DEBUG`
  `true, true, true`.
- `crates/sekisho-server/src/log.rs`: move the `match` out of `init`, unchanged,
  into `fn level_of(variable: Option<&str>) -> Result<LogLevel, ConfigError>`
  ("The level `SEKISHO_LOG` names: `info` when it is unset or blank."); `init`
  starts with `subscriber(level_of(variable)?, std::io::stdout)`. At the end:

  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;

      #[test]
      fn the_variable_names_the_level() {
          for unset in [None, Some(""), Some(" ")] {
              assert_eq!(level_of(unset).unwrap(), LogLevel::Info, "{unset:?}");
          }
          assert_eq!(level_of(Some("debug")).unwrap(), LogLevel::Debug);
          assert!(level_of(Some("inof")).is_err());
      }
  }
  ```

**Must fail when:** (a) `filter` maps `Error` to `LevelFilter::OFF`; (b) the
target `"sekisho"` becomes `"sekisho_server"`; (c) `_ => LogLevel::Info`
becomes `LogLevel::Warn`.

### J8 (Minor; D2). The end of an agent call doesn't always outlive the call

True with, for example, `security_days` 90 and `usage_days` 730, which the
bounds allow.

**Fix**, `docs/audit.md`: "The end of an agent call (`agent.call_ended`) is
kept as long as security records: by default, longer than the call's own
record."

### J9 (Minor; D3). A month goes by its end, not by its last record

True: `is_due` looks at the first moment of the next month, never at a record.
The table above the sentence is right.

**Fix**, `docs/audit.md`: "Records leave a whole month (UTC) at a time, once
the month ended as many days ago as you set; daily totals leave by the day."

### J10 (Minor; D5). `shutting down` isn't logged at every level any more

True: it is `tracing::info!` (`main.rs:1358`), and the level can now be `warn`.
The two testing pages that look for it run at the default level and stay right.

**Fix**, `docs/running.md:47-48`: "... or Ctrl-C, and logs `shutting down` at
[`info`](#logs):"

## Rejected

### C1. A record made by a host whose clock is behind goes within the hour

The mechanism is as described: `occurred_at` is the host's clock,
`record_model_call` makes the old partition, and `is_due` compares it with the
database's time. It isn't a defect to fix here:

- **The guard doesn't save the records.** With the 2-day margin the same month
  goes two days later: a record's age is still counted from `occurred_at`. It
  would only give someone two days to notice and turn on the hold. The one
  thing it does fix is the second charge, below.
- **The full margin (`now - days` on `recorded_at`) contradicts what was
  settled:** the brief and `docs/audit.md` have quarantines copied from before
  leave with their own month, and D351 says there is "no further margin".
- **Such a clock breaks more, sooner, and no guard here helps.** `charge` takes
  the budget window from the same clock, so those calls are charged to a window
  months ago and every limit of today is unenforced. Tokens that replica signs
  are expired for everyone else, and expired keys work on it. Deleting a row
  that says it is five months old is the least of it.
- **The second charge** needs, besides that clock, another replica still
  holding a report of the same request more than an hour later, or across the
  hourly run. The first charge went to the wrong window anyway.
- **It isn't a way to erase evidence:** whoever sets a Sekisho host's clock has
  its database credentials.
- **The cost isn't small:** every row of the store's retention tests is
  recorded today with `now` in 2025, so nearly all of them would have to write
  `recorded_at` too.

The comment at `database_time` names the one direction it guards against and is
right as it stands.

### T5. The testkit's list of changes lacks the three new ones

By the reviewer's own account no test is affected. A test that sets one of
these up and then reads `rows_but_changes` would fail loudly, with an extra row
it names, and the line is added then. Not needed now.

## Before the commit

Run the four deliberate breaks of J1 and J3, J2's and J7's three, each alone;
then store and server tests, clippy and fmt in WSL2, and e2e `hosts` and
`audit` once each (Step 4, still open).

## Questions for the owner

None.

## Fix round 1

2026-12-26. Read: `task-12-fix-round-1.diff` (its hashes are those of the
seven files in the tree), "Fix round 1" in the report, D351 in design 9.11. No
suite was run; the breaks and the WSL2 run are the builder's.

**Verdict: approve. J1 to J10 are fixed as written, and nothing is left to
fix.**

- **J1 to J3:** as given. The builder's breaks failed the right tests for the
  right reasons, J2's at 29.99 s, the connection's own limit.
- **J3's difference** (awaiting the hold in the `let`): the same meaning. My
  text didn't compile.
- **J4:** both lines come after the commit, so they never report a deletion
  that was rolled back. Nothing reads the old line "deleted old records".
- **J7's difference** (`level_of`'s arms return the `Result`): the same
  meaning; same error, same default.
- **J5, J6, J8, J9, J10:** the sentences are as given, D351's reason in the
  design too.
- **Broken or added:** nothing. No file outside the seven and the design was
  touched for the fixes, and there are no CR characters.

Still due before the commit: e2e `hosts` and `audit`, once each (Step 4).
