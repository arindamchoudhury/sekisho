# Task 12 review: plan and decisions

2026-12-26, the uncommitted tree on `1511b30`. Read: the brief, the global
constraints, the builder's report, both packages, the code itself, design 9.11
and section 14 (D351, D354, D358, D360, D378), and Tasks 13 and 16 in the
plan. Read only: no test was run, so the builder's test results are taken as
reported.

**0 Critical, 0 Important, 1 Minor. Nothing needs the owner's decision.**

## Findings

### P1 (Minor). A run that fails partway doesn't log what it had deleted

- **Where:** `crates/sekisho-store/src/audit/retention.rs:88` (`attached(..)?`),
  `:103` and `:115` (`return Err(error)`), `:118` (`delete_ids().await?`);
  `crates/sekisho-server/src/app.rs`, `apply_retention`
  (`store.apply_retention(now).await?` before the `info` line).
- **What is wrong:** the brief says of each run: "It logs at `info` what it
  removed, at `warn` the tables that were in use, and an error as an error".
  Each month is committed on its own, but the report that lists them is
  dropped with any later error. The log then has only "deleting old records
  failed", and not the tables in use either.
- **Evidence:** `report.dropped` is a local of `apply_retention`, and all four
  exits above return `Err` without it. The builder says so in "Choices the
  brief didn't settle": "What had gone by then is in the audit, not in the log
  line." The brief did settle that the removal is logged. The builder's own
  test `a_partition_with_another_name_ends_the_run` is such a run:
  `audit_events` loses 2024-02 and the call answers an error.
- **Who is hurt:** an operator who reads "deleting old records failed" and
  takes it that nothing went, while whole months did, for good. The records
  of it are right (`audit.retention_applied` commits with each drop), but
  nothing can read them before Task 13 except SQL.
- **Fix:** log each deletion where it commits (`drop_month`,
  `delete_totals`), or have the error path carry the report. The interface
  `Result<RetentionReport>` can stay as it is with the first.

## Checked and as asked

- **Files:** every file named is created or changed, and no other. `Cargo.toml`,
  `Cargo.lock`, the migrations, `ChangeKind`, `AppState::new` and `docs/cli.md`
  are unchanged. No CR characters in the new files looked at.
- **Log level:** the four words, the error's name and text, standard error and
  exit code 1 for all four commands; the reload filter over the whole
  subscriber; `sekisho` and `audit` at the level, the rest at the quieter of
  it and `info`, the hook's `debug` line always with `e2e`; a reload only for
  a change; at once and then every 10 s, started right after
  `Store::connect`; a failed read keeps the level and logs an error.
- **Settings:** names, JSON, defaults, all six bounds, the comment at the 30,
  errors for what can't be read or is out of bounds; `lock_settings`, compare,
  write and record in one transaction; the same value writes and records
  nothing; `since` kept with a new reason.
- **`apply_retention`:** the order of the four steps, the due rule, one
  transaction a month in the brief's order (lock limit, settings lock, hold
  and days again, still attached, drop, record, commit), `busy` and on to the
  next table, `spend_daily` by date, the IDs last with their own look at the
  hold, nothing deleted with no partition attached.
- **Loop:** hourly, first after an hour, the database's time, beside
  `start_partition_upkeep`.
- **API:** three resources, admins only, 400 and 422 as listed, `since` in a
  `PUT` 400, `PUT` answers what `GET` does. `AUDITED`, `ELSEWHERE` and
  `13..=17` as asked.
- **Records:** the three states, the defaults in the first `before`, the
  reason in `before` when a hold ends; `audit.retention_applied` with both
  forms of `details`.
- **Tests:** each test of Step 1 is there with the cases listed; the extra
  ones fit.
- **Docs:** every point of Step 5 is there.
- **Decisions:** D351 and D354 with their "How" of 2026-12-26, D358 (whole
  partitions only, the record in the change's transaction), D360 and D378 hold.
- **The builder's other choices** contradict neither the brief nor a decision:
  `"reason": null` with `on: false`, a `SEKISHO_LOG` that isn't UTF-8 or has
  spaces refused, a name that gives no month, `since` as RFC 3339, the reason
  left out of the log, the wording of 90 and 400 days.
- **Task 13:** no conflict.
- **Task 16:** no conflict. `deleting()` and `record_applied()` are what its
  trace step needs. Note for it: `Retention` is now both the API's body and
  the stored JSON. Its "a stored value from before has none, which reads as
  30" and "a missing field is 400" need two shapes, as `StoredHold` and
  `LegalHold` are.

## Still open in Step 4

e2e `hosts` and `audit` haven't run; the report leaves them to the
orchestrator. They are due before the commit.
