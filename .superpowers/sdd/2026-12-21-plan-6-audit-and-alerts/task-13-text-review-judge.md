# Task 13's text: the judge

Judged 2026-12-26 against `bdb7104` and the uncommitted D380 lines. Nothing is
built yet. The reviews: **R1** correctness, **R2** plan and decisions, **R3**
tests and docs. Code, design and decisions were read; the SQL claims were
tried on one throwaway `postgres:18` container with the real migration 0026,
since removed. No cargo command was run.

**56 findings: 35 upheld, 16 upheld with a different fix, 5 downgraded, 0
rejected outright.** Merged they are 27 points: **0 Critical, 14 Important,
13 Minor.** Parts of some fixes are rejected; they are listed after the table.

## 1. Verdicts

U = upheld, F = upheld with a different fix, D = downgraded.

| # | Point | Findings | Severity | Decision and evidence |
|---|---|---|---|---|
| 1 | A pull loses rows whose transaction commits late | R1-I1 F | Important | True: `recorded_at` is `clock_timestamp()` at the INSERT (`0026_audit.sql`), and `record_once` waits for budget locks between its INSERT and its commit (`model_calls.rs:146-172`), up to `lock_timeout` 30 s. The fix is narrower than the oldest transaction in the database: only transactions that hold a write lock on an audit table count. See "The watermark" below |
| 2 | "2 hours back" loses rows | R1-I2 U, R2-1 F, R3-I3 U | Important | True: a call's report can come 24 h after its start (`ratelimit.rs:121`), and the copied quarantines have their original times (`audit/backfill.rs`). The bound goes. R2's 48 h is rejected: it still loses the copied quarantines, and the bound buys nothing. `(recorded_at, id)` is indexed on each partition; my generic plan for a page is a merge over those indexes, 0.6 ms on 300,000 rows |
| 3 | `from`, `to`, defaults and the end of a pull | R1-I3 F, R2-6 F, R3-I1 U, R3-I2 U | Important | Pull and export bound `recorded_at`, a browse `occurred_at` (R1 over R2: by `occurred_at`, two adjoining exports both miss a late row). The browse's window is fixed on the first page and kept in the cursor. A pull always answers a cursor. `from` and `to` stay out of the hash and in the cursor, so a SIEM can keep only the cursor |
| 4 | An export may hold a connection while the client reads | R1-I4 F | Important | True: one pool of 20 for the API, hooks and sign-in (`lib.rs:90-130`). Keyset pages, and a semaphore like `charges` around each read. No cap on exports, no 429: once a stalled client holds no connection there is nothing for them to protect |
| 5 | How an export ends badly | R1-I5 F, R2-9 U, R3-I7 U | Important | True: after a 200, a body that just ends looks whole. It ends in an error instead. A record at the start as well (R1) is rejected as an extra; the killed replica is a documented limit, as it already is for MCP calls. Shutdown: `axum::serve`'s graceful end has no limit (`main.rs:1118`), and `flush` can run before an export's record is submitted (`main.rs:1151-1172`); both are in the text |
| 6 | The CLI | R1-I6 F, R2-11 U, R3-I8 U | Important | No decision asks for browsing in a terminal; the web UI does it (9.12, plan 7). Cut to the export. `server.rs` can't carry one: 30 s for the whole exchange, 64 MiB in memory |
| 7 | Filters: which exist, for what, and errors | R1-I7 U, R1-M7 U, R2-2 U, R2-3 U, R2-7 F, R3-I9 U | Important | `model_calls` has no outcome, reason, target or credential kind (`0027_model_calls.sql:41-90`). 9.11 asks for the filters "coding tool" and "server", which the text lacks. One table of filters now; 400 against 422 follows Task 12's rule |
| 8 | The fields of an answer and an export | R2-4 U, R2-5 U, R3-I12 U | Important | True: `input_tokens` leaves out the cache (`0027`), and `cost_*` is in micro-USD under a name that says USD (`semconv.rs`). The answer and the export use the same names and values |
| 9 | `audit.viewed` | R2-8 U, R1-M2 F, R1-M3 U, R3-M2 U | Important | True: `collapses()` refuses any success (`core/src/audit.rs:382-386`), and `Key` has no filter. The key gets the record's `details` text, not a hash: one field, no second notion of a filter. D359 is amended |
| 10 | `calls/{request_id}` | R2-10 D, R1-M5 U | Minor | A gap, not a fault. Shape, children, 404 and the record are set |
| 11 | A filter on a hidden field confirms its value | R1-M4 U, R2-13 U | Minor | True for `credential`. Such a filter matches only rows where the person is the actor or `on_behalf_of` |
| 12 | Getting around the forced scope | R3-I10 U, R2-15 F | Important | The tests are taken. R2's "or any agent's" ID is rejected: it needs a lookup that tells which IDs are agents, and `on_behalf_of=<me>` already answers the question |
| 13 | Which credentials | R2-14 U, R3-I11 D | Minor | `require_user` already answers 401 to every key and to agent and MCP tokens. A sentence and a test |
| 14 | `csv_cells_are_guarded` proves nothing | R3-I4 U | Important | A key's name is inside `details` (`keys.rs:277-279`), so that cell starts with `{` |
| 15 | The guard breaks numbers | R1-M6 F, R2-17 U | Minor | By the cell's text, not the column's type: `error_type` is text and holds `-32602` |
| 16 | The paging test passes with a broken cursor | R3-I5 U | Important | True: with every time equal, a cursor of the ID alone passes |
| 17 | The 5 s makes tests slow or empty | R3-I6 U | Important | True: triggers refuse to backdate a row. The delay is a parameter of the store |
| 18 | Files and the coverage table | R2-16 U, R3-M1 U, R1-M8 F | Minor | `AUDITED` holds changing routes only. `invalid_cursor` needs a variant; a 429 doesn't, since there is none |
| 19 | Docs that become false | R3-I13 U | Important | Each sentence found where R3 says |
| 20 | The e2e test has no content | R3-I14 D | Minor | The spec is taken, trimmed to one test |
| 21 | The SIEM: docs, and a credential that lasts | R3-I15 D, R1-M9 U, R2-12 D | Minor | Content for the docs is taken. The credential is the owner's question 1; design 157 puts streaming to a SIEM in release 3, so this blocks nothing |
| 22 | People aren't told that an admin read their records | R2-18 U | Minor | Written into D381 and the docs; the owner's question 2 |
| 23 | Names and addresses in exports | R2-19 U | Minor | One sentence, no option |
| 24 | The two indexes | R1-M1 F, R3-M5 F | Minor | `where target_id is not null` serves every kind. With `where details->>'key_id' is not null`, `=` implies the predicate, so no query must repeat it: a generic plan used both indexes. No `EXPLAIN` test |
| 25 | The 31 days, `format`, the export's own record | R3-M3 F | Minor | Taken, but too long a range is 422: the value has the right type |
| 26 | OCSF | R3-M4 F | Minor | About ten rows, called a guide. A test that parses the docs is rejected as an extra |
| 27 | A key's "whole history" | R3-M6 U | Minor | Taken |

### Parts of fixes that are rejected

- R1-I1: the oldest transaction of the database as the watermark. A forgotten
  `psql`, a `pg_dump` or another application would stop every pull.
- R1-I4: 4 exports a replica, one a person, 429 with `Retry-After`.
- R1-I5: `audit.exported` at the start too.
- R2-1: 48 h instead of 2 h.
- R2-6: bounds by `occurred_at` for an export.
- R2-7: 400 for a value of the right type that is out of bounds (422, as in
  Task 12).
- R2-15: any agent's ID in `actor`.
- R3-I8 and R2-11's second option: a full browsing CLI.
- R3-M4: a test that reads `docs/audit.md`.
- R3-M5's index check stays; R1-M1's `EXPLAIN` test doesn't.

### The watermark, as tried

The statement in the text below ran against the real `audit_events`:

| Case | Result |
|---|---|
| A row inserted, its transaction open 12 s, another row committed after it | The watermark stayed 2 ms before the first row's `recorded_at`; after the commit both were in order below it. The 5 s rule alone would have passed the first row |
| An open `repeatable read` transaction that had read `audit_events` and written another table | Not counted |
| A writer in another database, on a table of the same name | Not counted |
| A writer of another role, asked by a role that isn't a superuser | `pg_locks` shows the lock; `xact_start` is hidden, so the watermark is `-infinity`: an empty page, nothing skipped |
| A prepared transaction (no process) | The same, until it is resolved |

Why it is right: a writer holds `RowExclusiveLock` on the parent table from
before its INSERT until after its rows are visible; its transaction started no
later than any `recorded_at` it wrote; and one that takes the lock after the
statement records later than the statement. No privilege is needed. Sekisho's
own writers can't hold it back for long: 60 s idle, 30 s for a lock
(`CONNECTION_LIMITS`).

## 2. The replacement for Task 13

It replaces the plan's lines 2416-2510, up to the `---` before Task 14.

````markdown
### Task 13: Reading and exporting audit (D360, D361, D375, D377, D381)

**Text reviewed before building (2026-12-26):** three Opus reviewers and a
judge (`task-13-text-review-judge.md` in the ledger folder): 14 Important and
13 Minor points upheld and applied below. The choices they settled are our
calls: D359 and D361 amended, D381 new.

**Found in the code (2026-12-26):**
- `recorded_at` is the time of the INSERT, not of the commit. A model call's
  row waits for its budgets' locks before it commits (`record_once`), so a row
  can become visible after rows recorded later: "older than 5 s" isn't enough.
- A row can be recorded a day after it happened (`FALLBACK_MAX`), and the
  copied quarantines months after.
- The pool (20) serves the API, the hooks and sign-in.
- `AuditEvent::collapses()` refuses every success, and the writer's `Key` has
  no filter.
- `model_calls.input_tokens` leaves out cached tokens, OpenTelemetry's
  `gen_ai.usage.input_tokens` includes them; costs are in micro-USD.
- `semconv::own` leaks one string per distinct name: give it only the fixed
  column names, never a client's.
- `axum::serve`'s graceful end waits for open bodies without a limit.
- The CLI's `Server` allows 30 s for a whole exchange and reads it into memory.

**Files:**
- Create: `crates/sekisho-store/migrations/0030_audit_by_target.sql`,
  `crates/sekisho-store/src/audit/query.rs`,
  `crates/sekisho-server/src/api/audit.rs` (parameters, scope, cursor, answer),
  `crates/sekisho-server/src/api/audit_export.rs` (NDJSON, CSV, the body),
  `crates/sekisho-cli/src/commands/audit.rs`
- Modify: `crates/sekisho-core/src/audit.rs` (`collapses`),
  `crates/sekisho-store/src/audit/mod.rs` (the module),
  `crates/sekisho-store/src/audit/writer.rs` (`Key`),
  `crates/sekisho-store/src/lib.rs` (exports, the reads' semaphore,
  `with_audit_delay`),
  `crates/sekisho-server/src/api/mod.rs` (three routes under `require_user`,
  `ApiError::InvalidCursor`, the module's comment: these answers use the field
  names of `semconv`), `crates/sekisho-server/src/api/audited.rs` (in
  `ELSEWHERE`, `audit.viewed` becomes `Writer::By("an admin's read of the
  audit")` and `audit.exported` `Writer::By("an export of the audit")`; the
  routes change nothing, so `AUDITED` doesn't list them),
  `crates/sekisho-server/src/app.rs` and `src/main.rs` (exports at a stop; the
  CLI's arguments), `crates/sekisho-cli/src/server.rs` (a download to a file),
  `crates/sekisho-cli/src/commands.rs`
- Test: `crates/sekisho-store/tests/audit_query.rs`,
  `crates/sekisho-server/tests/audit_api.rs`,
  `crates/sekisho-server/tests/audit_coverage.rs` (the pending range becomes
  `14..=17`), `crates/sekisho-cli/tests/audit.rs`, unit tests beside the cursor
  and CSV code, e2e `audit`
- Docs: Step 5's table

**No new crate:** CSV is a few lines of RFC 4180.

**Interfaces: the routes.** For signed-in people (`require_user`): an
environment key, an agent's key, a delegated token and an MCP endpoint's token
get its 401.

| Route | Answers |
|---|---|
| `GET /api/v1/audit/events` | `{"records": [...], "next_cursor": …}` from `audit_events` |
| `GET /api/v1/audit/calls` | the same from `model_calls` and `tool_calls` |
| `GET /api/v1/audit/calls/{request_id}` | `{"calls": [...], "events": [...]}` |

Parameters besides the filters:

| Parameter | Meaning |
|---|---|
| `order` | `occurred` (default): browsing, newest first by `(occurred_at, id)`. `recorded`: a pull, oldest first by `(recorded_at, id)` |
| `from`, `to` | RFC 3339 with an offset; `from` included, `to` not. They bound `occurred_at` in a browse, `recorded_at` in a pull and an export |
| `limit` | 1–1,000, default 100 |
| `cursor` | The `next_cursor` of the page before |
| `format` | `ndjson` or `csv`: an export. It wins over `Accept`, where `application/x-ndjson` and `text/csv` ask for the same; any other `Accept` is JSON |

- **A browse** covers the last 24 h: with only `to`, the 24 h before it; with
  only `from`, until now. The window is fixed on the first page and kept in
  the cursor. It isn't widened by a `key` or `request_id` filter. `next_cursor`
  is null at the end (read `limit + 1` rows to know).
- **A pull** needs `from` or a cursor. `to` with it is 400. It serves rows
  below the watermark, and always answers a cursor: on an empty page the one
  it was given, or on the first page one at `from`.
- **`/calls` without `kind`** reads both tables with the same bounds and
  `limit + 1`, and merges them by the order's time and `id`.

**Interfaces: filters.** Exact and case-sensitive unless it says otherwise; all
given must match. `—` is 400 for that kind.

| Filter | Events | MCP and agent calls | Model calls |
|---|---|---|---|
| `actor`, `on_behalf_of` (a UUID) | yes | yes | yes |
| `environment`: a UUID is its ID, anything else its name as recorded | yes | yes | yes |
| `credential`: the ID of the credential used | `credential_id` | `credential_id` | `key_id`; a UUID (a session or a token) is 400, since model calls don't record it |
| `request_id` | yes | yes | yes |
| `coding_tool`: a `ToolName`, such as `claude-code` | yes | yes | yes |
| `event`: a name of `EVENTS`, or a prefix of one that ends in `.` (`key.`) | yes | — | — |
| `reason`: one of `REASONS` | yes | — | — |
| `key`: the environment key a change is about, `details->>'key_id'` | yes | — | — |
| `outcome`: `success`, `failure`, `unknown` | yes | yes | — |
| `target`: `<kind>:<id>`, split at the first colon. `mcp_server:<id>` is 9.11's "server" | yes | yes | — |
| `tool`: the MCP tool called | — | `kind=mcp` only | — |
| `model` | — | — | yes |
| `kind`: `model`, `mcp`, `agent` | — | chooses the table | chooses the table |

Without `kind`, `/calls` takes only the filters every kind has; for another
the 400 says which `kind` to add.

**Interfaces: errors**, by Task 12's rule:
- 400 `bad_request`, naming the parameter: one the route doesn't know, one
  given twice, empty, over 256 bytes or with a control character, one that
  doesn't go with the kind, order or format, a required one that is missing,
  and one of the wrong type (a time, UUID, whole number or `<kind>:<id>` that
  isn't one; `target=person:` needs a UUID).
- 422 `validation`, naming the field: a `limit` out of bounds; an unknown
  `order`, `format`, `kind`, `event`, `reason`, `outcome` or `coding_tool`;
  `to` not after `from`; an export over 31 days or whose `to` isn't yet 5 s
  past.
- 400 `invalid_cursor`: malformed, or of another route, order or filter, or
  with a `from` or `to` that isn't the cursor's own.

**Interfaces: the cursor.** Base64url without padding of the JSON `{v: 1,
route, order, at, id, from, to, filter}`. `at`, `from` and `to` are whole
microseconds since 1970 (`to` is null in a pull). `filter` is the hex SHA-256
of the filters as given, sorted by name, one `name=value` a line; `limit`,
`cursor`, `from` and `to` aren't in it. So a client may send only its filters
and the cursor. A pull starts at `(from, nil UUID)`. It isn't signed: it only
says where to go on, and the caller's scope is applied to every request.

**Interfaces: the watermark.** A statement of its own, run before the page's
query and on the same connection, outside a transaction:

```sql
with clock as materialized (select clock_timestamp() as now),
writers as (
  select coalesce(a.xact_start, '-infinity') as since
  from pg_locks l left join pg_stat_activity a on a.pid = l.pid
  where l.locktype = 'relation' and l.granted and l.mode = 'RowExclusiveLock'
    and l.database = (select oid from pg_database where datname = current_database())
    and l.relation in ('audit_events'::regclass, 'tool_calls'::regclass, 'model_calls'::regclass))
select least(clock.now - $1, (select min(since) from writers)) from clock
```

- A pull serves `recorded_at < watermark`. `$1` is 5 s: a margin for clock
  steps. `Store::with_audit_delay` sets it for tests, like
  `with_own_addresses`; it is no setting.
- Why it holds: a writer has that lock until its rows are visible, its
  transaction began before anything it recorded, and a writer that comes after
  the statement records later than it.
- It fails closed. A writer whose start can't be read (another role's, a
  prepared transaction) gives `-infinity`: an empty page, nothing skipped, and
  a `warn` once a minute at most. Readers, other tables' writers, `pg_dump`
  and other databases never hold it back. No privilege is needed.

**Interfaces: exports.** `/events` or `/calls` with a format.
- `from` and `to` are required, at most 31 days (31 × 24 h) apart. `order`,
  `cursor` or `limit` with an export is 400. The order is the pull's.
- If the watermark hasn't passed `to`: 422 when `to` isn't 5 s past, else 503
  `unavailable`, "records from before `to` are still being written; try
  again". So exports that adjoin have no gap and no overlap.
- **Reading:** keyset pages of 1,000, the pull's query. Every audit read (page,
  request, export) takes a permit of `Store.audit_reads`, a quarter of the pool
  and at least 1, like `charges`, for as long as its query runs. No connection,
  transaction or permit is held while waiting for the client. A month that
  retention deletes meanwhile is left out.
- **Sending:** a task reads, hashes and gives chunks to the body through a
  channel of one. After the last row it waits until the last chunk was taken,
  then sends an explicit end. **The body yields an error if the channel closes
  without that end,** so a cut export never looks whole.
- **Between pages** the caller is looked up again: a session that ended, a
  person disabled, or an export read as an admin by someone no longer one, ends
  it.
- **It ends early,** in an error, with `ended`: `client_gone`; `stalled` (the
  client took nothing for 30 s); `stopped` (`state.stopped()`); `not_allowed`;
  `error` (the database; also a log line).
- **The record:** one `audit.exported`, also for a person's own export, through
  the writer from a drop guard in the task. `success` when whole, else
  `failure`. `details`: `route`, `kind`, `format`, `filter` (as given, `from`
  and `to` too), `rows`, `bytes`, `sha256` (hex, of the bytes handed to the
  connection), `complete`, and `ended` when not complete. No `audit.viewed`.
- **At a stop** `main.rs` waits, at most 1 s, for the export tasks to end
  before it flushes the audit, so their records are kept; and the admin
  listener's graceful end is given up when the drain's budget is over, so a
  client that reads nothing can't hold the stop.
- `Content-Disposition: attachment; filename="sekisho-audit-events.csv"` (or
  `-calls`, `.ndjson`). No records: 200, no NDJSON lines or the CSV header
  alone, `rows` 0.

**Interfaces: fields.** The answer and both exports hold the same names and
values.
- Each column of the table under `semconv::field_name(column)`; on calls also
  `sekisho.kind` (`model`, `mcp`, `agent`). `sekisho.schema_version` is
  `SCHEMA_VERSION`, as the names are made now; raising it later must say what
  becomes of older rows.
- `gen_ai.usage.input_tokens` is input plus cache reads plus cache writes (a
  missing count is 0 in the sum); the two cache counts keep their own fields.
- `sekisho.cost.<part>_usd` is `MicroUsd::to_usd_string`, a string: 1,234,567
  is `"1.234567"`. Never a float.
- Times are RFC 3339 UTC with six decimals; `definition_sha256` lowercase hex;
  an address without its mask.
- JSON leaves out nulls. A CSV cell is empty for null, and compact JSON for
  `before`, `after`, `details` and `labels`.
- CSV: UTF-8 without a BOM, CRLF, quoted by RFC 4180, a header with every
  column of the route in a fixed order, the same whatever the `kind` or
  whoever asks.
- **Formula guard:** a cell that starts with `=`, `+`, `-`, `@`, tab, CR or LF
  gets a leading `'`, unless it is only an optional `-` and digits
  (`jsonrpc_code`, and `error_type`, which is text). NDJSON is never changed.
- An export holds what the record holds, names and addresses included.

**Interfaces: who reads what.**
- **An admin** reads everything.
- **Anyone else** reads rows where they are the actor or the `on_behalf_of`,
  and events that target them (`person`, D375, D377). The condition is added on
  the server to every query, whatever the cursor or filter says. `actor`,
  `on_behalf_of` and `target=person:` take only their own ID; any other,
  a person's, an agent's or nobody's, is the same 403 (`ApiError::Denied`),
  which the middleware records (`access.refused`, `forbidden`): don't record
  it twice.
- **Where they are only the target,** `client_address`, `user_agent`,
  `credential_kind`, `credential_id`, `tool_name`, `tool_version`,
  `tool_session`, `request_id` and `trace_id` are left out (D376), in the
  answer and both exports. The filters `credential`, `request_id` and
  `coding_tool`, and the request route, then match only rows where they are the
  actor or the `on_behalf_of`: a match would confirm what is left out.
- Managing an agent doesn't show its records.
- **`audit.viewed`:** each admin's read answered 200, an empty one too, writes
  one through the writer, unless its filter has the admin's own ID as `actor`,
  `on_behalf_of` or `target`. `calls/{request_id}` always does. `details`:
  `route`, `kind`, `order` and `filter` (as given, with `from` and `to`, without
  `cursor` and `limit`), or `route` and `request_id`. No target: people aren't
  told (D381).
- **It collapses** (D359 amended): the one success that does.
  `collapses()` allows it, and `Key` gets `details`, the record's text, for
  `audit.viewed` alone. So the pages of one filter within 60 s are one row with
  a `count`, and another filter another row.

**Interfaces: `calls/{request_id}`.** `calls`: rows of both tables whose
`request_id` or `parent_request_id` (D373) it is; `events`: those with that
`request_id`; each oldest first, at most 1,000, each under the caller's scope,
found through the request indexes of all partitions. With nothing the caller
may read: 404, the same for an ID that doesn't exist.

**Interfaces: migration `0030`,** on the partitioned table, so on every
partition:

```sql
create index audit_events_target on audit_events (target_id, occurred_at, id)
  where target_id is not null;
create index audit_events_changed_key on audit_events ((details->>'key_id'), occurred_at, id)
  where details->>'key_id' is not null;
```

An `=` implies both predicates, so the queries don't repeat them (tried with
generic plans); the key filter must be written `details->>'key_id' = $1`.

**Interfaces: the CLI.** `sekisho audit export events|calls --from <time>
--to <time> [--format ndjson|csv] -o <file>`, all but `--format` (`ndjson`)
required. No browsing: that is the web UI's (plan 7).
- `Server` gets a download that streams to a file: 30 s to connect and 30 s
  without a byte, no limit on the whole time or size. An error answer is read
  as today.
- It writes a temporary file beside `-o` (0600 on Unix) and renames it only
  after a clean end. A cut export exits 1, leaves no file, and doesn't touch
  one that was there.
- It prints the file's path, its bytes and its SHA-256, computed from what it
  wrote, on stdout.

- [ ] **Step 1: Write the failing tests.** Every "is left out" or "isn't
  there" first finds the row as an admin.

  Core and store (`audit_query.rs`):
  - `only_a_view_collapses_on_success`: `audit.viewed` does, no other success;
    in the store, with a short `collapse_window`, two reads in it are one row
    with `count` 2, a third after it another; another filter, another row;
  - `paging_never_skips_or_repeats`: 60 rows in pages of 7, both orders:
    groups of equal times, times 1 µs apart, IDs not in the order of the times,
    both sides of a month's end; rows inserted between pages never repeat one,
    and the pull has them later;
  - `calls_merge_both_tables`: equal and interleaved times, a page's end
    between the tables, each `kind` alone;
  - `a_late_row_is_pulled`: `occurred_at` 25 h old, and one two months old;
  - `a_row_that_commits_late_is_not_skipped`: an open transaction with an
    inserted row; a later row commits; the pull gives neither; after the commit
    it gives both, once. Also with the row held in `record_once` on a budget's
    lock;
  - `only_writers_of_the_audit_hold_a_pull_back`: an open transaction that read
    the audit and wrote another table doesn't; another role's writer, read by a
    role that isn't a superuser, gives an empty page and the same cursor;
  - `the_delay_holds_new_rows_back`: with 5 s the row isn't served and the
    cursor doesn't pass it; with zero it is;
  - `a_deleted_month_is_left_out`: a range over it answers the rest;
  - `a_new_month_has_both_indexes`;
  - `the_key_filter_finds_a_keys_whole_history`: created, changed,
    suspended, resumed and revoked, for a person's and an agent's key; not a refused call made
    with it.

  Server (`audit_api.rs`), with the delay at zero:
  - `each_filter_selects_and_only_where_it_exists`: each row of the table above
    against a row that matches and one that doesn't, and each `—` as 400;
  - `bad_parameters_are_refused`: each case of the errors list; exactly 31 days
    is 200 and a second more 422;
  - `a_cursor_belongs_to_its_query`: another filter, order, route, `from`, or a
    broken one: 400 `invalid_cursor`; without `from` and with another `limit`:
    200; the default window doesn't move between pages;
  - `an_empty_pull_gives_its_cursor_back`, on the first page too;
  - `only_signed_in_people_read`: 401 on the three routes for no token, a
    person's key, an agent's key, an MCP endpoint's token, a delegated token;
  - `a_person_sees_only_their_records`: `actor`, `on_behalf_of` and
    `target=person:` of another person, an agent and nobody are the same 403,
    recorded once as `access.refused`; their own ID, in upper case too, is 200;
    another's `credential`, `key`, `environment` give none of their rows; an
    admin's cursor for the same filter gives only the person's own rows;
    `calls/{request_id}` of another and of nobody are the same 404; both
    exports the same; an admin whose mark is removed is a person at the next
    request; the calls their agent made for them are there, those of an agent
    they only manage aren't;
  - `a_person_sees_what_an_admin_did`: `session.ended`,
    `account.disconnected`, a key suspended and revoked, a group joined and
    left: with the admin's name, without the nine fields, in the answer and
    both exports; another member of the group sees none; whole for an admin;
  - `a_hidden_field_cannot_be_guessed`: `credential`, `request_id`,
    `coding_tool` and the request route with the admin's values don't find that
    row;
  - `an_admin_read_is_recorded`: unfiltered, by person, by environment, empty,
    and by request: one each, with `details` and no target; the next page none
    more; the admin's own ID none; two admins two;
  - `a_request_has_its_calls_and_events`: a model call; an MCP call and the
    agent call it made; a refused request, with events only;
  - `fields_are_opentelemetrys`: one golden record per table and format: input
    100, reads 20, writes 5 are 125, and 100 without cache counts; the cost, the
    hash, the address and the times as above; the CSV header; no name twice;
  - `csv_cells_are_guarded`: `user_agent`, `mcp_tool` and a client's name
    starting with each of the seven; `-32601` in `jsonrpc_code` and
    `error_type` unchanged; `-1+1` guarded; a comma, a quote and a line break
    read back whole; the NDJSON unchanged;
  - `the_export_hash_matches_the_bytes`, in both formats and over more than one
    page: one record, `complete`, with rows and bytes; no `audit.viewed`; no
    records: the header alone;
  - `a_cut_export_never_looks_whole`: the client goes away; the database fails
    after the first page; a stop; the session ends; the client stalls (a short
    limit): the reader gets an error where there still is one, and each leaves
    one `audit.exported` with `complete: false` and its `ended`;
  - `stalled_exports_leave_the_pool_free`: more of them than connections, and
    `/api/v1/me` still answers;
  - `the_longest_filter_fits_its_record`: no `details_dropped`.

  CLI (`audit.rs`, against the real server): both formats, the file's SHA-256
  is the record's; a download that takes longer than the idle limit in all, but
  never stops for that long, is whole (a short limit in the test); a cut one exits 1, leaves no file, and leaves
  an older file as it was; signed out exits 4.

  E2e `audit`, one test, `the_audit_is_read_and_exported`, through the admin
  listener and the CLI only: Ada makes a key, one model call and one MCP call
  with it; an admin revokes it; a refused call. The admin reads `events?key=`
  (created, revoked), `calls?actor=<Ada>` (both), and `calls/{request_id}`
  with the ID the gateway answered. Ada reads the same, the revocation without
  the nine fields, and gets 403 for `actor=<the admin>`. The admin pulls to the
  end; Ada makes a second key; the next pulls (at most 15 s) give that record
  once and nothing seen before. The CLI exports both formats: `complete`, the
  same SHA-256. Nothing read holds the key's secret, a session token or the
  provider's key. The suite's older tests keep reading the database.
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement**, store first, then the routes, the export, the
  CLI.
- [ ] **Step 4: Run** `cargo test --workspace`, clippy and fmt, and e2e
  `audit` once, in WSL2. PASS.
- [ ] **Step 5: Docs.**

  | Where | What |
  |---|---|
  | `docs/audit.md`, the top | "There is no command, API or page to read them yet" goes; link the new section |
  | `docs/audit.md`, new "Reading and exporting" | The routes, filters, orders and cursor; who reads what, the fields left out, that a request naming anyone else is 403, and that people aren't told when an admin reads their records; `audit.viewed`, `audit.exported` and their `details` |
  | the same, "Into a SIEM" | A loop with `order=recorded`: keep the cursor only once the page is stored, drop repeats by `sekisho.id`. Records come 5 s late, refusals and `audit.viewed` up to a minute, a call whose answer was cut up to a day. A long transaction that writes to the audit delays a pull but loses nothing. Each poll leaves an `audit.viewed` a minute, which the next one returns. **It runs as a signed-in admin (`sekisho token`) and stops when that session ends, after 7 days by default** |
  | the same, "Keeping records longer" | One export per route and month, a day or more after its end and before retention deletes it, or the legal hold; months are by when a record was written |
  | the same, "Checking a file" | `sha256sum` against `event=audit.exported`. It proves the file is what Sekisho sent; saving a CSV from a spreadsheet changes it. A `serve` that is killed during an export leaves no record of it |
  | the same, fields | Each column's exported name, `schema_version`, input with the cache, costs in USD; import a CSV as text, the leading `'` isn't in the record, NDJSON is exact; an export holds names and addresses, so keep it accordingly |
  | the same, OCSF 1.10 | A guide of about ten rows by event prefix (`auth.` Authentication 3002, `session.` Authorize Session 3003, `account.`, `local_account.` and `user.` Account Change 3001, grants and access User Access Management 3005, other admin changes Entity Management 3004, calls and refusals API Activity 6003) and five fields (time, actor, source address, status, message). Not an OCSF export |
  | `docs/audit.md`, "An event that isn't a refusal is never merged", "Identical refusals are one record" | `audit.viewed` is the exception, by filter |
  | `docs/audit.md`, "A long read of the table" | An export reads in short pages and doesn't put a deletion off |
  | `docs/budgets-and-spend.md`, the model-call records | They can be read; the exported input count includes the cache |
  | `docs/api.md` | The routes under who may call what, `invalid_cursor`, their field names as the exception to snake_case, paging |
  | `docs/cli.md` | `sekisho audit export` |
  | `docs/people-and-sign-in.md` | What a person can read about themselves |
  | `docs/agents.md` | Managing an agent doesn't show its records |
  | `docs/mcp.md` | Its paragraph on the call records links to reading them |
  | `docs/README.md`, `README.md` | "no way to read them yet" goes; what e2e now proves; release 3's row says audit is *pushed* to a SIEM |
  | Comments | `crates/sekisho-e2e/tests/audit.rs` and `audit_rows` in its `lib.rs`: "Nothing reads them through the API yet" |

  When roles are documented (plan 8), say that `serve` must own the audit
  tables, because it creates the partitions.
- [ ] **Step 6: Commit.** Ask, unless the owner's word is in the ledger, then
  commit `feat(audit): read, page and export audit records (D360, D361,
  D381)`.
````

## 3. Exact edits elsewhere

No edit touches a D380 line. Each old text was checked to occur once in its
file.

### 3.1 The plan (`.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`)

**E1, the decisions table, D359.** Old:

```text
for `account.*`, the target too, D376) within 60 s on one replica collapse into one row with a count, first and last time |
```

New:

```text
for `account.*`, the target too, D376) within 60 s on one replica collapse into one row with a count, first and last time. `audit.viewed` is the one success that does too, keyed by its filter (2026-12-26) |
```

**E2, D361, the whole row.** Old:

```text
| D361 | `GET /api/v1/audit/events` and `/api/v1/audit/calls` page by an opaque cursor bound to its filter, default 100 and at most 1,000 a page, in two orders: browsing, newest first by `(occurred_at, id)`; and pulling (`order=recorded`, for a SIEM), oldest first by `(recorded_at, id)`, serving only rows recorded more than 5 s ago and searching `occurred_at` from 2 hours before the cursor so partitions are pruned. Rows can be written late (the writer retries for 30 s, a stream lasts up to an hour), so a pull by `occurred_at` would skip them; the same routes stream NDJSON or CSV exports of at most 31 days, cells starting `=`, `+`, `-`, `@`, tab or CR prefixed with `'`. People read only their own records, those that target them included (D375) |
```

New:

```text
| D361 | `GET /api/v1/audit/events` and `/api/v1/audit/calls` page by an opaque cursor bound to its filter, default 100 and at most 1,000 a page, in two orders: browsing, newest first by `(occurred_at, id)`; and pulling (`order=recorded`, for a SIEM), oldest first by `(recorded_at, id)`, serving only rows recorded more than 5 s ago and before any transaction still writing to the audit began, so a late commit isn't skipped (amended 2026-12-26, which also drops a search limit of 2 hours: a row can be written a day late). `from` and `to` bound `recorded_at` in a pull and an export; the same routes stream NDJSON or CSV exports of at most 31 days, cells starting `=`, `+`, `-`, `@`, tab, CR or LF prefixed with `'` unless they are a whole number. People read only their own records, those that target them included (D375) |
```

**E2b, D381,** a new row right after D378's, the table's last:

```text
| D381 | Reading audit (our call, 2026-12-26): each filter exists only for the records that have its field, 400 otherwise; for anyone but an admin, naming any other ID as actor, `on_behalf_of` or target person is one and the same 403, and a filter on a field left out for them (D376) doesn't match those rows; an admin's read leaves one `audit.viewed` per filter and minute, which targets nobody, so people aren't told that an admin read their records: an investigation shouldn't warn its subject; an export holds names and addresses as the record does, leaves one `audit.exported` at its end, and never ends cleanly when cut; the CLI only exports, browsing is the web UI's |
```

**E3, Global Constraints.** Old:

```text
  (records by target, Task 13), 0031 (webhooks and alerts), 0032 (trace
```

New:

```text
  (records by target and by key, Task 13), 0031 (webhooks and alerts), 0032 (trace
```

**E4, Task 14 and Task 15:** no edit.

**E5, Task 16's trace route.** Old:

```text
- `GET /api/v1/audit/calls/{request_id}/trace` returns the request's
  spans under Task 13's reading rule; 404 when traces are off.
```

New:

```text
- `GET /api/v1/audit/calls/{request_id}/trace` returns the request's
  spans to whoever may read one of its calls or events on Task 13's
  `calls/{request_id}`, found as the actor or `on_behalf_of` unless they are
  an admin. 404 otherwise, the same for an ID that doesn't exist and when
  traces are off. An admin's read writes `audit.viewed` like that route's.
  Test: a stranger's request and nobody's are the same 404, and the admin's
  read is recorded.
```

**E6, Task 17, Step 1.** Old:

```text
    them (D377); an admin's export of 31 days
    is NDJSON and CSV with the right SHA-256 in `audit.exported`;
```

New:

```text
    them (D377); an admin's `sekisho audit export` of 31 days
    is NDJSON and CSV with the right SHA-256 in `audit.exported`; a pull
    kept at its cursor gets each later record once (Task 13's e2e test);
```

**E7, Independent review.** Old:

```text
and the design (9.1, 9.6, 9.11, 9.12, section 14's D349–D369 and
D371–D378), and
```

New:

```text
and the design (9.1, 9.6, 9.11, 9.12, section 14's D349–D369,
D371–D378 and D381), and
```

### 3.2 The plans index (`.private/superpowers/plans/README.md`, row 6)

Old:

```text
(D371–D378 added while building; D375,
```

New:

```text
(D371–D378 and D381, how audit is read, added while building; D375,
```

### 3.3 The design (`.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`)

**E8, 9.11, D359.** Old:

```text
    row for each; the row keeps the first refusal's full address. For
    `account.*` refusals the target is in the key too (D376).
```

New:

```text
    row for each; the row keeps the first refusal's full address. For
    `account.*` refusals the target is in the key too (D376). Since
    2026-12-26 an admin's reads (`audit.viewed`) collapse too, the one
    success that does, with the filter in the key: otherwise each page
    read would be a row.
```

**E9, 9.11, D361.** Old:

```text
  id)` for a SIEM's pull, serving only rows recorded more than 5 s ago
  (rows can be written late: the writer retries for 30 s, a stream lasts
  up to an hour). The same routes stream NDJSON or CSV exports of at most
  31 days, formula cells guarded. A person's query is limited to their own
  records server-side, those that target them included (D375, D377).
```

New:

```text
  id)` for a SIEM's pull, serving only rows recorded more than 5 s ago
  and before any transaction still writing to the audit began (amended
  2026-12-26): a row's time is when it was inserted, and it can commit
  after later ones, for example while it waits for a budget. An open
  transaction that doesn't write to the audit holds nothing back. A row can
  be written a day after it happened, so a pull and an export bound
  `recorded_at`, not `occurred_at`, and exports that adjoin have no gap. The
  same routes stream NDJSON or CSV exports of at most 31 days, formula cells
  guarded, whole numbers left as they are. A person's query is limited to
  their own records server-side, those that target them included (D375, D377).
  **Reading (our call, 2026-12-26, D381):** each filter exists only for the
  records that have its field; another is refused, never ignored. A person
  who names any other ID as the actor, the person behind an agent or the
  target gets the same 403 whether or not it exists. A filter on a field
  that is left out for them (D376) doesn't match those records, since a match
  would confirm it. An admin's reads leave one `audit.viewed` per filter and
  minute; it targets nobody, so people aren't told that an admin read their
  records: an investigation shouldn't warn its subject. An export holds names
  and addresses as the record does. It reads in short pages, so a slow client
  holds no database connection; one that is cut ends in an error, never
  cleanly, and its one `audit.exported` says so. A replica that is killed
  during an export leaves no record of it. The CLI only exports; browsing is
  the web UI's (9.12). A SIEM's pull runs as a signed-in admin, so it stops
  when that session ends (D353).
```

**E10, section 14, D359.** Old:

```text
  60 s per replica, only where the actor is the same too, so a row
  never names one person for another's refusals, an IPv6 address
  counting as its /64 (D359, amended 2026-12-22); the log of the log, with no hash chain or
  auditor role in release 1 (D360); a cursor API with a browse order and
  a `recorded_at` pull order, and NDJSON and CSV exports (D361); alert
```

New:

```text
  60 s per replica, only where the actor is the same too, so a row
  never names one person for another's refusals, an IPv6 address
  counting as its /64 (D359, amended 2026-12-22), and an admin's reads of
  one filter too (amended 2026-12-26); the log of the log, with no hash chain or
  auditor role in release 1 (D360); a cursor API with a browse order and
  a `recorded_at` pull order that waits for open writers of the audit, and
  NDJSON and CSV exports (D361, amended 2026-12-26); filters only where a
  record has the field, one 403 for any other person's ID, no filter on a
  hidden field, people not told that an admin read their records, one record
  per export, which never ends cleanly when cut, and a CLI that only exports
  (D381); alert
```

### 3.4 `.claude/skills/auditing-sekisho-docs/decisions.tsv` (columns split by tabs)

**E11, D359.** Old:

```text
collapse into one row with a count (our call, plan 6 2026-12-21; the actor added and IPv6 counted by /64, 2026-12-22)
```

New:

```text
collapse into one row with a count (our call, plan 6 2026-12-21; the actor added and IPv6 counted by /64, 2026-12-22; an admin's reads of one filter collapse too, 2026-12-26)
```

**E12, D361.** Old:

```text
oldest first by recorded_at for a pull, rows recorded more than 5 s ago; NDJSON and CSV exports of at most 31 days, formula cells guarded (our call, plan 6 2026-12-21)
```

New:

```text
oldest first by recorded_at for a pull, rows recorded more than 5 s ago and before any open transaction writing to the audit began; NDJSON and CSV exports of at most 31 days by recorded_at, formula cells guarded (our call, plan 6 2026-12-21; the open writers added and the 2-hour search limit dropped, 2026-12-26)
```

**E13, a new last line after D380's**, its four columns joined by single tabs:

| Column | Text |
|---|---|
| 1 | `D381` |
| 2 | `Reading audit: a filter exists only for records that have its field; any other person's or agent's ID is one and the same 403; no filter on a hidden field; people aren't told that an admin read their records; one record per export, which never ends cleanly when cut; the CLI only exports (our call, 2026-12-26)` |
| 3 | `D381\b` |
| 4 | `design plan6 plans` |

Then run the audit. Its count, and "D1–D380" in `CLAUDE.local.md`, become 381.

## 4. Questions for the owner

Neither holds the building up.

1. **What does a SIEM sign in with?** The API takes only a signed-in person, so
   an unattended pull runs with an admin's full rights and stops when that
   session ends: after 7 days by default, 30 at most (D353).
   - (a) Accept it for release 1 and say so in the docs. **Recommended:** the
     design puts streaming to a SIEM in release 3, and until then an admin can
     pull or export by hand.
   - (b) A credential that only reads audit, as a task of its own. It is a new
     kind of credential, and near the auditor role D360 left out of release 1.
2. **Should people be told that an admin read their records?** D375 (yours)
   lets people see what an admin did to them. The text doesn't extend it to
   reading.
   - (a) They aren't told, and the docs say so; other admins see the
     `audit.viewed`. **Recommended:** an investigation shouldn't warn its
     subject.
   - (b) An `audit.viewed` that names a person targets them, so they see it.
     It is a small change to this task, best decided before Step 5's docs.
