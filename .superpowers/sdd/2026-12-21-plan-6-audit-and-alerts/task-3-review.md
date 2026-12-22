# Plan 6 Task 3 review (uncommitted, HEAD 1c36540)

Verified in WSL2: `cargo fmt --check` clean, `cargo clippy --workspace --all-targets --locked -D warnings` clean, `cargo test -p sekisho-store --test audit` 9/9. The IDE diagnostics are stale: `QUEUE_CAPACITY` is used at `main.rs:910`, and every `HooksState` site compiles. `Cargo.lock` is unchanged and `uuid/v4` adds nothing new (getrandom is already locked). The migration matches the brief: columns, CHECKs, PK, `uuidv7()`, `clock_timestamp()`, six indexes, no FKs, no default partition, and a row trigger on each parent that PostgreSQL clones to later partitions (tested). `ensure_partitions` builds UTC months and serialises with an advisory xact lock, and the test runs 4 callers truly concurrently. `semconv` matches exactly. Interface names and signatures match, except `submit_call`, which is deferred to Task 7 and is acceptable.

## Critical
None.

## Important
1. **A long User-Agent can abort an admin change.** `with_context` (`sekisho-core/src/audit.rs:291`) copies `AuditContext.user_agent` without cutting it, and `AuditEvent.user_agent` is `pub`. A UA over 256 characters breaks the CHECK (`0026:56`):
   - In `record()`, this aborts the caller's transaction (Tasks 8, 9), which breaks D358's "no request fails for audit".
   - In the writer, the record is classed permanent and dropped. That's counted, but it's an easy way to keep a refusal off the record.
   - Fix: cut to `USER_AGENT_MAX` in `insert_rows` (`store/src/audit/mod.rs:91`), the one place every row passes, or in `with_context` too.
2. **A retry can write duplicate rows.** Ids come from the DB default (the test asserts this at `tests/audit.rs:164`). The 10 s attempt timeout (`writer.rs:440`) can drop an insert that the server still commits. That can happen when the insert waits behind `CREATE TABLE … PARTITION OF`, whose ACCESS EXCLUSIVE lock may wait up to the 30 s `lock_timeout`. A duplicated collapsed row doubles its `count`, and a duplicated `audit.records_lost` inflates the loss sum. Smallest fix: give `Held` a `Uuid::now_v7()` id (uuid `v7` feature), bind it, and append `on conflict (occurred_at, id) do nothing`. `record()` should then return the bound id, not `ids[0]`.
3. **The stop can now outrun Kubernetes' grace, and the docs are false.** The audit flush runs after `try_join!` for up to 10 s (`main.rs:1146`), not inside the drain the brief names. `docs/running.md:64` ("at most the grace plus about 8 seconds: 28 seconds… inside Kubernetes' default 30-second") is no longer true when the database is slow, and SIGKILL would land mid-flush. Fix: bound the flush to about 1–2 s, or update running.md in this commit (rule 2).

## Minor
1. **TRUNCATE gets through.** Row triggers don't fire on it, and neither the design nor the migration mentions the gap. Either add a `BEFORE TRUNCATE … FOR EACH STATEMENT` trigger (per partition in `ensure_partition`, because a TRUNCATE straight on a partition doesn't fire the parent's statement trigger), or note the gap in the migration comment. No code truncates today.
2. **A quiet replica may never report a loss.** After `Wrote::GaveUp`, `report_due` stays `None` (`writer.rs:293`). With no further records, `audit.records_lost` isn't written until the next submit. Set `report_due` on GaveUp.
3. **Some losses go uncounted.** At the stop, `audit_task.abort()` (`main.rs:1156`) discards held groups and ready rows that aren't in `lost()`, so the warning undercounts. If the task panics, its loss reads as "queue full" and is never reported, because the `JoinHandle` isn't watched.
4. **Collapse groups are capped in number, not in size.** The cap is 10,000 groups (`writer.rs:72`), but each key and held event carries `credential.id`, `request_id` and `details` with no length limit, so memory is bounded only by header sizes. Cut `credential.id` (for example to 128) in `with_credential`. Past the cap, every refusal becomes its own row: an attacker rotating IPv6 addresses fills the queue, and legitimate records are dropped (counted).
5. **Retries stack up after an outage.** After one transient give-up, each remaining chunk in `write_ready` waits another 30 s (`writer.rs:383`). A `release_all` of many groups during an outage can stall for minutes. Drop the rest of the round at once once the database is known to be down.
6. **`semconv::own` leaks memory if callers pass arbitrary strings.** It leaks one string for each distinct input (`semconv.rs:73`). Task 13 must never pass a client-supplied column name to it.
7. **Task 10's backfill needs past months.** It inserts quarantine history at its original times, which falls in months with no partition. Task 10 needs an `ensure_partition_for(month)`; note it in the ledger.
8. **Partition creation stalls inserts briefly.** `CREATE TABLE … PARTITION OF` takes ACCESS EXCLUSIVE on the parent and stalls all audit inserts while it waits, once a month per table. `CREATE TABLE … (LIKE …)` followed by `ATTACH PARTITION` takes only SHARE UPDATE EXCLUSIVE.
9. **`serve` now needs DDL rights.** It must own the audit tables to make partitions. That's fine with today's single `SEKISHO_DATABASE_URL`, but worth stating when roles are documented. Making `migrate()` also call `ensure_partitions` is right.

## Checked, no finding
- EVENTS and REASONS against Tasks 5, 8, 9, 10, 11, 12, 13. `key_limits.refused` and `delegated_token.issued` are today's log names, and the plan maps them to `access.refused`/`key_limits` and `token.delegated_issued`. `wrong_person` fits Task 8. The alert types are rightly left out.
- `Credential` is a public id only, and `details` is capped at 4 KiB of text against the 8 KiB CHECK.
- No delete paths reach the audit tables.
- The tests are deterministic: the TCP proxy replaces `docker pause`, and each test gets its own database. No docs are false apart from Important 3.
