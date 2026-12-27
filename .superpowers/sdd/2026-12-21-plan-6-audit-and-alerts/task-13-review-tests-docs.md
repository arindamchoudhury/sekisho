# Task 13 review: the tests and the docs

Read only: no build, no test and no e2e run was made for this review. Findings
about timing and the e2e test come from reading, not from a failure seen.

**0 Critical, 2 Important, 14 Minor.**

## Important

### I1. The cache-write field isn't OpenTelemetry's name, though the docs say it is

- Where: `crates/sekisho-core/src/semconv.rs:46`; `docs/audit.md:639-640` and
  `:665`; goldens `crates/sekisho-server/tests/audit_api.rs:1270`, `:1376`;
  `crates/sekisho-core/tests/audit.rs:131`.
- Sekisho exports `gen_ai.usage.cache_write.input_tokens`. OpenTelemetry has
  `gen_ai.usage.cache_creation.input_tokens`: its attribute registry lists
  that one and no `cache_write` (read today), and agentgateway v1.8.1's source
  uses it 7 times and never `cache_write`.
- So "Where OpenTelemetry has a name for one, it is that" is false for this
  field, and a tool that reads OpenTelemetry's names misses cache writes, part
  of a spend figure.
- The mapping is from Task 3 and the plan spells it this way (plan 6, line
  474), so the builder followed it. But this task is the first to show the
  name to anyone, and later a rename needs a new `schema_version`.
- Fix: rename it in `semconv.rs`, the two tests and `docs/audit.md`, and
  correct the plan's line.
- I read the registry's current page, not the pinned GenAI 0.1.0 release.

### I2. The SIEM loop goes quietly blind when its person stops being an admin

- Where: `docs/audit.md:685-697` (the loop) and `:703-705`.
- The docs say only that it "stops when that session ends". Losing the admin
  mark or the admin group ends no session (`users.rs`, `change_user`: only
  disabling does). A cursor isn't bound to who asked: `audit_api.rs:852-857`
  uses an admin's cursor as a non-admin and gets 200 with that person's records
  only.
- So the loop goes on with 200s, moves its cursor past everyone else's
  records and stores only its own person's. Nothing reports it, and the
  records are missed unless someone resets the cursor. The same happens from
  the start if a non-admin runs it.
- Fix: say so in the bullet, and have the loop stop unless `/api/v1/me` says
  the person is an admin, before each page is asked for.

## Minor: docs

### D1. Two of the OCSF classes are deprecated in the version named

`docs/audit.md:715-728`. The table is "for OCSF 1.10 … the classes that fit".
schema.ocsf.io (default 1.10.0) marks Account Change (3001) and User Access
Management (3005) as deprecated since 1.9.0, in favour of User Management
(3007). The brief's table asked for them. Fix: 3007 for both rows, or say they
are deprecated. 3002, 3003, 3004 and 6003 are right.

### D2. The OCSF field table doesn't fit model calls

`docs/audit.md:730-736`. `status_id` comes from `sekisho.outcome` and `message`
from `sekisho.event`. A model call has neither (`MODEL_CALL_COLUMNS`), only
`sekisho.status`; no call has an event or `client.address`. Fix: one sentence
saying so.

### D3. The loop ends on a short outage and hides lasting errors

`docs/audit.md:687-697`. `while token=$(sekisho token)` ends on any failure,
so a Sekisho restart while the hourly token is being refreshed ends it, not
only the session's end. And `curl -sf` prints nothing, so a 400
`invalid_cursor` repeats every 60 s for good, unseen. Fix: stop only when
`sekisho token` exits with 4, and use `curl -sSf`.

### D4. "Checking a file" finds only exports of the last 24 hours

`docs/audit.md:751-756`. The request has no `from`, so for a file kept for
months, which is what the section before recommends, it prints nothing. Fix:
add `&from=` and say it is about when the export was made.

### D5. "Once for each month" doesn't say the months are UTC

`docs/audit.md:738-745`. Deletion goes by UTC months. With local offsets, a
31-day month in which summer time ends is 31 days and an hour, which the
31-day limit refuses. Fix: "for each month (UTC)".

### D6. Lists elsewhere that weren't updated

- `docs/README.md:106`, the CLI row: lists the commands without
  `sekisho audit export`.
- `docs/api.md:78`: `bad_request` is only about the body, but a bad, repeated
  or unknown audit parameter gives it too.
- `docs/api.md`, the 503 row: only "can't be reached", but an export whose end
  is still being written gives it too.

### D7. A sentence that is hard to read

`docs/README.md:70-76`. In one long "not proven" list, "reading and exporting
the records beyond this: an admin and a person reading …" can be read as not
proven at all. Fix: start with what is proven, in a sentence of its own.

## Minor: tests

### T1. `sixty` inserts in ID order within each group

`crates/sekisho-store/tests/audit_query.rs:210-211`. `(n * 7) % 6 == n` for
0 to 5, so "none inserts in order" is false. A pull that dropped `id` from its
order could still pass by heap order. Fix: `(n * 5) % 6`.

### T2. A `target` filter that ignores the kind would pass

`crates/sekisho-server/tests/audit_api.rs:205-300`. No row has `target_id`
`srv:1` with another kind. Fix: add one with `target_kind: "agent"`.

### T3. `a_cursor_belongs_to_its_query` has a 3 s margin and a 3.5 s sleep

`audit_api.rs:601-615`. `edge` lies 3 s inside the window. If its insert and
the first request take longer on a loaded machine, the test fails. Fix: compare
the `from` and `to` inside the two cursors instead of sleeping.

### T4. One 2 s stall limit covers every kind of cut

`audit_api.rs:1677-1766`. The session case can wait up to 3 s for the cache
while its reader is idle, and the others make several requests. Past 2 s they
end as `stalled`, not `not_allowed`, `error` or `stopped`. Fix: the short limit
only in an app for the stalled case.

### T5. `an_export_waits_for_what_is_being_written` can meet the audit writer

`audit_api.rs:485-506`. The first export queues its own `audit.exported`. If
the writer is inserting it when the last request runs, its transaction began
before `later` and the expected 200 is a 503. Narrow. Fix: flush the writer
before taking `later`.

### T6. Host and database clocks are mixed

`audit_query.rs:341`, `:401`, `:445`, `:495`, `:557`, `:666`. `started` is the
host's clock, while the watermark and `recorded_at` use the database's. If
Docker's VM is behind the host, rows fall before `started` and the tests fail.
Fix: `store.database_time()`, as `audit_api.rs` does.

### T7. Gaps in who may read

- `audit_api.rs:665`, `only_signed_in_people_read`: the delegated and the MCP
  endpoint's token are never shown to be valid where they belong, and a broken
  one also gets 401. Fix: use each once where it works.
- The 403 for naming someone else is tested on `/events` only, so `/calls`
  could lose it unseen. Fix: add `/calls` to the loop at `:858-870`.

## The e2e test, by reading

`the_audit_is_read_and_exported` (`crates/sekisho-e2e/tests/audit.rs:271-478`)
never ran. I followed each step through the helpers, the Compose file and the
mock, and found nothing that must fail:

- The mock takes any name at `/mcp/{name}` without sign-in, and its `echo`
  answers with the text. The gateway shows it as `audited_echo`, and the record
  has `echo`, as `one_record_per_tool_call_across_the_two_hops` already checks.
- A revoked key gets 403 on the model route, as `refusals_are_recorded` checks.
  The 90 s wait covers the 60 s of collapsing, and the 6 s sleep covers `to`.
- The CLI's sign-in in `tools-desk` is the one `tool_mcp.rs` uses.
- Names are unique, so it can run twice on one stack. The secrets it looks for
  are long enough not to match by chance.

One possible race, not counted as a finding: `assert_eq!(hers, calls)` (`:358`)
fails if a model call let through just before the revocation is recorded
between the two reads.

## Checked and found right

- Every test Step 1 names is there. "Isn't there" checks first find the row as
  an admin. Each store test starts its own container, so `create role` and the
  lock queries don't clash.
- `a_person_sees_what_an_admin_did` seeds its `account.disconnected` row, as
  the builder says. Real ones are covered in `connections.rs` and
  `account_events.rs`.
- Each row of Step 5's table has its change in the docs, and the stale comments
  in the e2e crate are gone.
- The routes, parameters, filter table, 24 h window, 31 days, 5 s, 30 s, 1,000
  records, hidden fields, `audit.viewed` and `audit.exported` details and the
  `ended` words match the code. So do the field table, but for I1, and the
  CLI's options, output and exit codes.
- The SIEM loop by hand: the cursor needs no URL encoding, it is kept only
  after the page is stored, and an empty page leads to the sleep.
- A script found no broken relative link or anchor in `docs/` and `README.md`.
  A search found no plan, task or decision number and no private path there.

## Verdict

**Approve once I1 and I2 are fixed.** Both are small. I1 should be settled
before the first release of these names, and since the plan spells it the same
way, the plan changes too. The Minor ones can go in the same round. The e2e
test still has to run.
