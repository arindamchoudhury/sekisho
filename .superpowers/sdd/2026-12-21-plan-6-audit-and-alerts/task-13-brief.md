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

---

