# Task 13's text: correctness and security

Reviewed: the plan's Task 13 (lines 2416-2513) and D361 (line 129; design
9.11, line 2958 on) against the code at `bdb7104`. Read only, plus
experiments on one throwaway `postgres:18` container (migrations 0026 and
0027's tables, 1.19 M `audit_events` rows over 12 months; removed since).

**Critical 0, Important 7, Minor 9.** One Minor (M9) may want the owner's
word. I1 and I2 amend D361, which is our call.

## Important

### I1. A pull skips rows for ever: 5 s doesn't cover an open transaction

**Text:** "`order=recorded` serves rows with `recorded_at < now() - 5 s`".

**Wrong:** `recorded_at` is `clock_timestamp()` at the INSERT, not the commit
(`0026_audit.sql:38,102`, `0027_model_calls.sql:46`), and the transaction
goes on afterwards. `record_once` inserts the model call, then waits for the
budgets' row locks in `charge()`, then commits
(`crates/sekisho-store/src/model_calls.rs:146-172`). Each lock may be waited
on for 30 s (`crates/sekisho-store/src/lib.rs:110-113`). Admin changes write
their record inside the change's transaction too (D358), some before the rest
of the work.

**Reproduced:** row LATE was inserted (recorded 22:09:34.457) in a
transaction that then waited on a locked row; NEXT was recorded at
22:09:35.196 and committed. More than 5 s later, pull 1 returned only NEXT.
After LATE committed, pull 2 from NEXT's cursor returned nothing. LATE is
never served.

**Effect:** a SIEM or an export silently lacks records, mostly under load on
a busy budget. The archive people are told to keep instead of longer
retention has holes.

**Change:** "`order=recorded` serves rows recorded before a watermark:
the earlier of `now() - 5 s` and the oldest `xact_start` in
`pg_stat_activity` among this database's transactions with a `backend_xid`.
It is read in a statement of its own, before the page's query. (Every replica
must use the same database role, or one that may read `pg_stat_activity`.)"
In the experiment this watermark was 8.4 s back and would have held NEXT until
LATE was visible. A long transaction delays the pull and never loses a row.
Add the test `a_row_committed_late_is_not_skipped` (the experiment above).
Amend D361 and design 9.11.

### I2. The 2-hour bound loses late rows and saves nothing

**Text:** "searches `occurred_at >= cursor time - 2 h` (pruning; the writer's
30 s and a one-hour stream fit in it)".

**Wrong:** rows are recorded much more than 2 h after `occurred_at`:
- a report left to another replica is charged by this one after up to 24 h
  (`FALLBACK_MAX`, `crates/sekisho-hooks/src/ratelimit.rs:121,511-522`), with
  the request's start as `occurred_at`;
- a model stream has no time limit: `STALLED` (1 h) counts only a stream that
  changes nothing (`tally.rs:48-52`);
- Task 10's backfill writes quarantine history at its own, old times
  (`crates/sekisho-store/src/audit/backfill.rs`).

**Measured:** a 1,000-row page took 0.296 ms without the bound and 0.301 ms
with it. Partitions are monthly and each has a `(recorded_at, id)` index, so
an unpruned partition costs one index probe.

**Effect:** those rows are never pulled or exported, silently.

**Change:** delete the bound; "`order=recorded` searches every partition by
its `(recorded_at, id)` index". Make `a_late_row_is_pulled` use a row 20
hours old, not 20 minutes. Amend D361 and design 9.11.

### I3. `from` and `to` aren't defined for the recorded order or an export

**Text:** "`from`, `to` (RFC 3339; default the last 24 h browsing, required
for export)"; "streamed in `recorded` order".

**Missing:** whether they mean `occurred_at` or `recorded_at` there; what the
default is for `order=recorded`; whether `filter_sha256` covers the default;
what `next_cursor` is on a short or empty page.

**Effect if built literally:**
- the 24 h default on a pull drops whatever a SIEM missed while it was down
  for longer than a day, with no error;
- hashing a default that moves with the clock makes the second page
  `invalid_cursor`;
- a null `next_cursor` on the last page leaves a puller nowhere to resume;
- by `occurred_at`, an export of a finished month misses rows recorded later,
  and the next month's export doesn't have them either.

**Change:** "In the recorded order, exports included, `from` and `to` bound
`recorded_at`; in the browsing order, `occurred_at`. `from` is included, `to`
is not. The recorded order has no default `to`, and needs `from` or a cursor.
The browsing default is fixed on the first page and carried in the cursor.
`filter_sha256` covers the parameters as the client gave them. In the recorded
order `next_cursor` is always returned; on an empty page it is the cursor
given (or one at `from`). An export whose `to` is past the watermark (I1) is
400, so that adjoining exports leave no gap."

### I4. An export must not hold a database connection while the client reads

**Text:** "at most 31 days per request; streamed in `recorded` order".

**Wrong:** the obvious build (a sqlx row stream into the body) holds one
connection, and its lock on the table, for as long as the client takes. The
pool has 20 connections shared by the API, the hooks and sign-in
(`lib.rs:90-103`), and `extAuthz` needs one per request (`lib.rs:125-128`).
Charges already have a cap for this reason (`lib.rs:117-119`). Any signed-in
person may export.

**Effect:** one person with 20 slow downloads stops every model and tool call
and sign-in. A long export also keeps `drop_month` from its lock (1 s
`lock_timeout`, `audit/retention.rs:28-29`), so expired months stay.

**Change:** "An export reads keyset pages of 1,000 with the same query as the
recorded order. It returns the connection between pages and never holds one
while it waits for the client. At most 4 exports run at once per replica and
one per person; more is 429 with `Retry-After`. A client that takes nothing
for 30 s ends the export. Between pages the caller's session, and admin
standing where the export needs it, are checked again." Test: more stalled
exports than the pool has connections, and the API still answers.
(The numbers are our call.)

### I5. How an export ends badly isn't said, and shutdown can hang on it

**Text:** "when the stream ends, one `audit.exported` record with the filter,
row count and the SHA-256 of the bytes sent (`complete: false` when the client
went away)".

**Missing:**
- *A database error mid-stream.* The status is already 200. If the body just
  ends, the client has a short file that looks whole.
- *Shutdown.* Axum's graceful stop waits for open bodies without limit; the
  audit flush runs in the drain, and records after it are discarded
  (`crates/sekisho-server/src/main.rs:1200-1212`). A slow export holds the
  stop, and its record is lost.
- *A crash.* No trace of an export that already sent rows.
- *A month dropped during the export.* The remaining pages leave its rows out.

**Change:** "On an error, a stop (`state.stopped()`), a stall or an ended
session, the body ends with an error, so the transfer is visibly broken
(never a clean end), and the record has `complete: false` with a reason. The
hash and byte count are of what was handed to the connection. A record is
written when the export starts too (`audit.exported`, `details.phase:
started`), and nothing is sent if it can't be written. Retention isn't held
up: a month dropped meanwhile is left out." Add a test for the error case and
one for the stop.

### I6. The CLI's HTTP client can't carry an export

**Text:** Files, Modify: only `api/mod.rs` and `writer.rs`; "`--export
ndjson|csv --from --to -o <file>`".

**Wrong:** every CLI request has a 30 s deadline for the whole exchange
(`crates/sekisho-cli/src/server.rs:24,276`), a 64 MiB limit, holds the body in
memory and always sends `Accept: application/json` (219-290).

**Effect:** `sekisho audit --export` fails on any export worth making.

**Change:** add `crates/sekisho-cli/src/server.rs` to Modify: "a streaming
download: the 30 s limit applies to connecting and to each wait for data, not
to the whole; no size limit; written to a temporary file beside `-o`, mode
0600 on Unix, and renamed only when the body ended cleanly; otherwise an error
and a non-zero exit". Test: a body cut short leaves no `-o` file.

### I7. Half the filters don't exist in every table, and nothing says what then

**Text:** one filter list for both routes, only `target` and `key` marked
"events only".

**Evidence** (migrations 0026-0028):

| Filter | `audit_events` | `tool_calls` | `model_calls` |
|---|---|---|---|
| `event`, `reason` | yes | no | no |
| `outcome` | yes | yes | no (`status`) |
| `credential` | yes | yes | only `key_id`, NULL for a signed-in person |
| `model` | no | no | yes |
| `tool` | `tool_name`: the coding tool | `tool_name`, and `mcp_tool` | `tool_name` |

`tool` has two readings: the coding tool or the MCP tool.

**Effect:** a filter that is ignored returns or exports more than was asked
for, and the record says it was filtered. A NUL byte in a filter reaches
PostgreSQL as "invalid byte sequence for encoding UTF8: 0x00", a 500; written
to `audit.viewed`'s jsonb (`\u0000`) it is refused and the writer drops the row
as permanent (`audit/writer.rs:699-719`). A filter that makes `details` larger
than 4,096 bytes is replaced by `details_dropped` (`audit/mod.rs:39`), so a
long filter hides what was read.

**Change:** put a table like the above in the text, with `tool` split into
`tool` (the coding tool) and `mcp_tool` (`kind=mcp|agent`). "A parameter that
is unknown, repeated, empty, longer than 256 bytes, has a control character,
or doesn't apply to the route and `kind` is 400 `bad_request`, never ignored.
With no `kind`, only filters every kind has are allowed." The whole filter
then has to fit in `details`: test it at its longest.

## Minor

### M1. The two new indexes are used only if the query repeats their condition

**Text:** "where `target_kind = 'person'`"; "where `details ? 'key_id'`".
Measured with a generic plan: `target_kind = $1` scans every partition
(57.7 ms against 0.5 ms with the literal); the key filter without
`details ? 'key_id'` read past 99,851 rows (17.6 ms against 0.16 ms). `target`
of any other kind has no index at all (58.6 ms), and it grows with the table.
**Change:** make the first index `(target_id, occurred_at, id) where target_id
is not null`, which serves every kind and the forced scope; say that the `key`
query repeats `details ? 'key_id'`; check both with `EXPLAIN` in a test.

### M2. `audit.viewed` can't collapse with the files listed

**Text:** "`audit.viewed` collapses like refusals, keyed by admin and filter"
(Modify: `writer.rs`). `collapses()` refuses any success, and the list of
names is beside it (`crates/sekisho-core/src/audit.rs:382-386,434-443`). The
writer's `Key` has no filter (`writer.rs:300-334`). **Effect:** one row per
page read, or a build that changes a rule the text doesn't mention.
**Change:** add `sekisho-core/src/audit.rs` to Modify; "the key adds
`filter_sha256`, the route and the order, without the cursor or `limit`". Say
that a UI sending a new `from` on each refresh gets a row each time, and that
a crash loses up to a minute of these rows, as with refusals.

### M3. "Another person's records" isn't defined

**Text:** "each read of another person's records writes `audit.viewed`". An
unfiltered list, an environment's records and `calls/{request_id}` name no
person. **Change:** "every admin read that isn't restricted to rows that are
the admin's own (the scope anyone else gets) writes it, whatever it returned;
for `calls/{request_id}` the ID is in `details`. An export writes
`audit.exported` instead."

### M4. A filter on a hidden field tells what the field holds

**Text:** the fields left out when the person is only the target, together
with the `credential`, `request_id` and `tool` filters. If the filter runs on
the stored row, a match confirms the hidden value. Only the credential (a
session's UUID, hard to guess) is ever set on such rows today:
`refusals.rs:58` leaves `request_id` empty. **Change:** "for anyone but an
admin, a filter on a left-out field matches only rows where they are the actor
or `on_behalf_of`." The same rule must hold for the events in
`calls/{request_id}`.

### M5. `calls/{request_id}`: what a stranger's ID answers

**Text:** "returns that request's call and events under the same rule".
**Change:** "404 alike for an unknown ID and for one with no row the caller
may read". Also say whether calls made under it (`parent_request_id`, 0028)
are included, each under the caller's own scope.

### M6. The CSV guard breaks numbers, and money needs exact text

**Text:** "a cell starting `=`, `+`, `-`, `@`, tab or CR gets a leading `'`".
Applied to every cell, a negative number (`jsonrpc_code` -32601) becomes text.
Costs are integer micro-USD and leave as `sekisho.cost.<part>_usd`
(`semconv.rs`). **Change:** "the guard applies to text columns, never to
numeric ones. Costs are written as exact decimals from the integer, never
through a float. The hash is of the bytes after the guard."

### M7. The shape and order when `kind` is left out

**Text:** "`kind=model|mcp|agent`; model calls from `model_calls`, the others
from `tool_calls`". **Change:** "without `kind`, each table is read with the
same bound and limit and the two are merged by the order's key and `id`. Every
record says its kind. CSV has a fixed header, the union of the columns, empty
where a kind has none." The cursor's time keeps microseconds (as an integer):
truncated to milliseconds it repeats or skips rows.

### M8. `invalid_cursor` has no error to carry it

**Text:** "400 `invalid_cursor`". `ApiError::BadRequest` always answers
`bad_request` (`crates/sekisho-server/src/api/mod.rs:344`). **Change:** name
the new variant in the `api/mod.rs` line of Modify. Do the same for I4's 429.

### M9. A SIEM has no credential that lasts (may want the owner's word)

**Text:** "pulling into a SIEM with `order=recorded`". The admin API takes
only a person's session token (`require_user`,
`crates/sekisho-server/src/auth.rs`); keys are refused, and since Task 11 a
session ends for good after 7 days by default. **Effect:** an unattended pull
stops every week until an admin signs in again. **Change:** say so in
`docs/audit.md` as a known limit, with cron plus an admin's sign-in as today's
way. **For the owner:** is that enough for release 1, or is a read-only audit
credential wanted (a task of its own)?

## What holds

- Number 0030 is free. Both indexes can be made on the partitioned parent and
  a partition made later gets them (tried with `partitions.rs`'s LIKE and
  ATTACH). The build blocks writers meanwhile and can't be `CONCURRENTLY`
  there; that is fine while these tables are new and unreleased.
- Ties: `id` is unique, so `(time, id)` paging neither skips nor repeats in
  the browsing order. Row comparison alone doesn't prune partitions; adding
  `occurred_at <= cursor` does (39 buffers against 7), a nicety.
- The forced scope as one OR uses the three indexes (BitmapOr): 4.6 ms over a
  year, 0.5 ms for a person with no rows. No UNION is needed.
- An unsigned cursor is safe as long as the scope is added on every request
  from the caller, never read from the cursor.
- A 403 is already recorded by the middleware (`auth.rs:53-58`); don't record
  it twice.
- Users are never deleted and IDs are UUIDs, so a scope can't pass to someone
  else.
