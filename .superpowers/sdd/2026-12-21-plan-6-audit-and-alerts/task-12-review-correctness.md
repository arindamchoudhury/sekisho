# Task 12 review: correctness and security

Reviewed: the uncommitted tree on top of `1511b30`, read in the code itself.
PostgreSQL behaviour was tried on a throwaway `postgres:18` (removed) with the
real 0026 and 0027 (0028 failed there: it also alters `agent_tool_grants`,
which I hadn't made; nothing below depends on it). No Sekisho suite was run.

**0 Critical, 0 Important, 1 Minor.**

## Findings

### C1 (Minor). A record made by a host whose clock is behind goes within the hour, however new it is

`crates/sekisho-store/src/audit/retention.rs:171` (`is_due`, `:230`) and
`:219`; the promise is at `:66-67`.

**What is wrong.** `now` is the database's time, but the month compared with it
comes from `occurred_at`, which is the Sekisho host's clock
(`sekisho-hooks/src/ratelimit.rs:701`, `mcp_guard.rs:783`, every
`AuditEvent`). The database clock guards against a host that is ahead, not
against one that is behind. Nothing looks at `recorded_at`, which the database
stamps itself (`default clock_timestamp()`, 0026 and 0027) and which says how
old a row really is.

**Evidence, by reading (not run).**
- `record_model_call` makes the partition of a past month itself
  (`model_calls.rs:132-134`), so such a call isn't refused for want of one.
- `drop_month` checks the days, the hold and that the partition is attached,
  then drops it.
- `delete_ids` runs in the same pass and takes the IDs before the oldest month
  still attached, so those calls' IDs go too. `install.rs:352-355` says an ID
  must outlive `FALLBACK_MAX` (24 h); here it lives at most about an hour.

**Failure scenario.** A replica's VM is resumed from a snapshot five months
old and its time isn't synced yet; the database runs elsewhere, with the right
time. Environment keys still work. Its calls of the next minutes are stored as
of five months ago, in a partition made for them. The next hourly run, on any
replica, finds that month older than 90 days and drops it: calls a few minutes
old are gone for good. Their IDs go in the same run, so a report of one of
them that another replica still holds is charged a second time.
For `audit_events` it takes a clock 365 days behind (90 at the lowest setting).

**Likelihood.** Low: the clock must be behind by more than the class's days
plus the rest of that month. Hence Minor, although the loss is final.

**Fix.** In `drop_month`, after the drop's other checks and under the same
lock, leave the month when it holds a row that was written lately:
`select exists (select from <partition> where recorded_at > $1)` with `$1` =
`now - days` (or a shorter fixed margin, such as 2 days, which is enough for
the IDs). Each partition has an index that begins with `recorded_at`, so it is
one index probe. With the full `now - days`, backfilled quarantines would stay
their days from the backfill, against `docs/audit.md`; the 2-day margin keeps
that sentence true. If it isn't fixed, the comment at `:66-67` should say
which direction it covers.

## Checked, and found right

**Which partition can go**
- `is_due` is inclusive at 00:00 UTC of the next month and does no month
  arithmetic. With at least 30 days (bounds checked on write and on every
  read), the month of `now` and later ones can't be due.
- `partition_month` accepts only what `partition_name` makes again, so nothing
  that needs quoting reaches the DDL. The one odd name that survives the round
  trip, a negative year (`..._y-2024m01`), is a syntax error in `drop table`,
  not another table. The month is read from the name, not from the bounds;
  only Sekisho makes these partitions.
- `is_attached` also requires the partition to be in the parent's schema,
  which is the one the unqualified `drop table` resolves to.
- A database clock that jumps far ahead is caught by accident: the record of
  the drop needs a partition for that `now`. Tried: `no partition of relation
  "audit_events" found for row`, and the drop rolled back with it. A jump of
  up to about two months isn't caught.

**The hold and the days**
- Both are read after `lock_settings`, in statements of their own, so under
  READ COMMITTED they see what the holder of the lock committed. Tried: after
  waiting for the lock, the hold row is visible.
- All writers of the three settings take the same lock. The hold is on while
  its row is there; an unreadable row or unreadable days is an error before
  any deletion.
- The ID deletion reads the hold in its own statement (tried: a hold keeps all
  IDs). A hold saved while it runs may still lose IDs, not records: documented
  in the code, and the API's promise is about records.

**Locks**
- `lock_settings` is the first lock of every transaction that takes it
  (`install.rs`, `oauth_clients.rs:110`, `registries.rs:76,116`), so nobody
  waits for it while holding a lock on an audit table. No cycle found with the
  writer, the charges or the partition upkeep.
- Dropping a partition locks only it, its indexes and TOAST, and its parent
  (seen in `pg_locks`); there are no foreign keys, so no other table.
- `set local` ends with the transaction, and the connection's own 30 s comes
  back. A dropped transaction is rolled back before the pool reuses the
  connection.
- `55P03` rolls back that one transaction, names the table in `busy` and goes
  on. A deadlock or any other error ends the run and is logged.
- The one second is for each lock, as the comment at `:27` says: with a reader
  of the partition alone, the parent stayed locked for that second (tried:
  1,001 ms, then `55P03`).

**Charging**
- The ID and the call's row are written in one transaction with the same
  `occurred_at`, and IDs go by the partitions attached now, after the drops.
  Apart from C1, an ID is at least 30 days old when it goes, against 24 h for
  the latest report.
- Nothing but the inserts reads `model_calls` or `spend_daily`; budgets keep
  their own windows, so no budget changes.

**The log**
- I read every `debug!` line in Sekisho's crates, among them `audit`,
  `request refused` (the path without its query) and the discovery error. None
  holds a token, a prompt, an argument or an answer. `jti` and session IDs
  can't be used as credentials.
- `rmcp` logs whole notifications at `info`, but Sekisho's MCP server runs
  without sessions and drops clients' notifications before that code.
- `reload` releases its lock before it rebuilds the callsites and also resets
  the `log` crate's maximum (`tracing-subscriber` 0.3.23, `reload.rs`), so
  going from `error` back to `info` loses no library's lines. It reloads only
  on a change.
- The hook's always-on `debug` line depends only on the `e2e` feature. A
  `SEKISHO_LOG` that isn't UTF-8 becomes a word with U+FFFD and is refused;
  blank is `info`.

**The API**
- All six handlers are in the `admin` router, behind `require_admin`
  (`api/mod.rs:283`). `since` and unknown fields are refused, and a missing
  `log_level` isn't taken for `null`.
- No panic found in the new code for any value the bounds let through.

**Known, not a finding:** a stored value that can't be read can't be replaced
through its `PUT` either (the builder says so). It fails safe: nothing is
deleted, and an error is logged every hour.
