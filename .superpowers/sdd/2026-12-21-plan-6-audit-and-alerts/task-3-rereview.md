# Plan 6 Task 3 re-review (fix round 1, uncommitted, HEAD 1c36540)

Verified in WSL2: `cargo test -p sekisho-store --test audit` 17/17 (10.7 s); `cargo fmt --check` and `cargo clippy -D warnings` clean for store and core. HEAD has no `0026` (latest is `0025`), and no commit on any ref touches it, so editing it in place is safe.

## Critical
None.

## Important
None. All three are fixed:
- **I1:** `cut` (`core/src/audit.rs:175`) slices at a `char_indices` boundary and counts characters, as PostgreSQL's `length()` does. It is applied in `with_context`, `with_user_agent` and again in `insert_rows` (`store/src/audit/mod.rs:128`). The test uses the 2-byte `é` through all three paths.
- **I2:** the id is made by the client and bound, with `on conflict (occurred_at, id) do nothing`. That target is the partitioned PK, which PostgreSQL 11+ accepts. `occurred_at` is fixed when the event is built: `Held` binds the event's own time, and a group leaves `groups` before it is written, so a row can't change between tries. `record` returns the bound id.
- **I3:** the flush is inside `drained` (`main.rs:1118-1140`), bounded by `budget_ends = grace + 1 s + CHARGE_WAIT (7 s)`. `drain.run` uses at most the same amount, so the claim "grace + 8 s" holds. `running.md:61-67` matches.

## Minor
1. **The loss report can still be counted twice** (`writer.rs:571-587`). A report that timed out but committed is resent under the same id only while the counts stay the same. During an outage `queue_full` keeps rising, so the next try builds a new row that covers the old delta again. Fix: retry the pending report unchanged until it is confirmed, set `reported` to *its* counts, then report the rest in a new row.
2. **Doc nit** (`writer.rs:103-104`): `AbortOnDrop` says the task ends when the handle is "dropped". Dropping a tokio `JoinHandle` detaches it; only `abort()` ends the task.
3. **Cosmetic:** stray `\'` escapes in `partitions.rs:71,76,79` (valid Rust, but the comments show the backslashes), and migration line 18 isn't reflowed.

## Checked, no finding
- **M1:** the statement trigger works with the shared plpgsql function. It is on both parents, and each partition gets it before it is attached. TRUNCATE of several tables is tested.
- **M2:** `report_due` is armed on GaveUp, and `next_wake` includes it.
- **M3:** the watcher logs a panic, and a `Closed` send counts as `write_failed`. `main.rs:1166` logs what `abort` drops.
- **M4:** the setters cut values, `Key::of` cuts again, and the saturation warning is written at most once a minute.
- **M5:** the `healthy` flag skips the rest of the round.
- **M7:** `ensure_partition_for` is tested for idempotence, and it shares the lock.
- **M8:** create, trigger and attach run in one transaction under the advisory lock, so a failed attach rolls back and leaves no orphan table. The re-check reads `pg_class` under the lock. ATTACH adds any parent index the table lacks and clones the row triggers (delete on the attached partition is tested).
- No lock-order cycle: the advisory lock comes first, then the new table, then SHARE UPDATE EXCLUSIVE on the parent, which inserts don't conflict with. No `std::sync::Mutex` is held across an await; `semconv` is sync. Groups, the queue and the report are all bounded.
