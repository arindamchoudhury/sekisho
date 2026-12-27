# Task 13, code review: correctness and security

Reviewed 2026-12-27 on the uncommitted tree over `bdb7104`. Read: the brief, the constraints, the builder's report,
the whole code diff, and the code around it (audit writer, partitions, migrations 0026-0030, `auth.rs`, `main.rs`'s
stop, sqlx 0.9.0's pool, hyper 1.12.0's HTTP/1 encoder and dispatcher, tempfile 3.27.0). SQL was tried on a throwaway
`postgres:18` (18.7) with every migration and 2,000,005 tool calls; it is removed. No cargo command was run, so the
findings that rest on Rust behaviour are from reading the sources, and say so.

**Counts: 0 Critical, 2 Important, 5 Minor.**

## Important

### I1. A reader who hangs up frees the permit while the query goes on, so readers can take the whole pool

`crates/sekisho-store/src/audit/query.rs:471-472` (the same at 492-495, 520-521, 535-536, 551-552); cancelled from
`crates/sekisho-server/src/api/audit_export.rs:191-196` and by hyper for the three routes.

**Scenario.** A signed-in person, not an admin, asks `calls?from=2020-01-01T00:00:00Z` and closes the connection after
100 ms, 20 times. hyper drops the handler; `_room` is dropped and the next request gets the permit at once. The query
isn't cancelled in PostgreSQL, and its connection isn't back in the pool until it ends. After 20 such requests every
connection of the pool (20) runs an abandoned read, and the hooks, sign-in and the API wait for one. No ill will is
needed: a client with a short timeout that tries again does the same.

**Evidence.**
- sqlx 0.9.0, `src/pool/connection.rs`: dropping a `PoolConnection` spawns `return_to_pool`, which awaits
  `raw.ping()`; `sqlx-postgres`' `ping` is `wait_until_ready`, which reads until the running query's `ReadyForQuery`.
  The connection counts against the pool meanwhile. Nothing sends a cancel request.
- hyper 1.12.0, `proto/h1/conn.rs:493` (`mid_message_detect_eof`): an EOF during a request ends the connection and
  drops the handler.
- `lib.rs`' `CONNECTION_LIMITS` has no `statement_timeout`; the server's default is 0, and
  `client_connection_check_interval` is 0.
- The queries can be slow for anyone. A browse has no longest window. For a person with 5 rows among 2,000,005 in one
  month, the default `limit` and a wide window, PostgreSQL chose a backward scan of the primary key and removed
  2,000,000 rows by the filter: **2.76 s** on the first run; the same for a person with no rows, run later, 0.67 s. It
  grows with the table.
- The brief: a permit is held "for as long as its query runs"; the semaphore is there so that the pool serves the
  hooks.

I did not reproduce the drained pool end to end, since that needs a build.

**Simplest fix.** Let the read outlive its caller: `acquire_owned()` the permit, and run the queries in a
`tokio::spawn` that owns permit and connection and that the method awaits. One helper covers all five. A test: a
transaction holds `ACCESS EXCLUSIVE` on `model_calls`, more reads than permits are started and aborted, and
`/api/v1/me` still answers.

A bound on one read's time (a `statement_timeout` on these statements) would be a second step: without it, five slow
reads by one person still hold up every other reader of the audit, though nothing else.

### I2. Over HTTP/1.0 a cut export looks whole, and the CLI saves it as such

`crates/sekisho-server/src/api/audit_export.rs:87-116`, `crates/sekisho-server/src/api/audit.rs:198-219`;
`crates/sekisho-cli/src/server.rs` (`download`); `docs/audit.md`, "Exports".

**Scenario.** Sekisho is behind a proxy that talks HTTP/1.0 to it, which was nginx's default (`proxy_http_version`)
for most of its releases. A session ends or the database fails in the middle of an export. Sekisho's body gives an
error, and hyper closes the connection. In HTTP/1.0 the end of the connection **is** the end of the answer, so the
proxy ends its own answer to the client cleanly. `sekisho audit export` renames the `.part` file, prints a SHA-256 and
exits 0 with a truncated file. An archive made monthly with it is short, and the records are then deleted by
retention.

**Evidence.**
- hyper 1.12.0, `proto/h1/role.rs:930-934`: a body of unknown length to an HTTP/1.0 request is
  `Encoder::close_delimited()`. `dispatch.rs:403-406`: a body's error only ends the connection.
- A small server that answers as hyper does and closes halfway: `curl --http1.0` exits **0** with the part; over
  HTTP/1.1 (chunked) it exits 18.
- Bold in the brief: "a cut export never looks whole". `docs/audit.md` promises that "the connection breaks, and
  `curl` exits with an error". Proxies in front are supported (`SEKISHO_TRUSTED_PROXIES`).
- `complete: false` is still on the record, so it can be found out, but only by someone who compares.

The proxy's part is from HTTP's rules and what I know of nginx; no nginx was run here.

**Simplest fix.** Refuse an export to an HTTP/1.0 request before it starts: take `axum::http::Version` in `events` and
`calls`, and answer 400 "an export needs HTTP/1.1; in nginx, set `proxy_http_version 1.1`". One line in the docs, one
test.

## Minor

### M1. The watermark sometimes holds a pull or an export back for a writer that is no problem

`query.rs:55-68`, `497-499`, `538-540`; `audit.rs:203-207`.

`pg_locks` and `pg_stat_activity` aren't read at one instant. A session that is idle in one and writing in the other
has a lock and no `xact_start`, which reads as `-infinity`. Measured with the statement as written, 8 sessions doing
one-row inserts: 95 of 59,019 marks (0.16 %) at 50 writes a second, 1,062 of 53,304 (2 %) at 500.

It fails closed and skips nothing. But an export then answers 503 for no reason, a pull is empty though there are
rows, and the log warns that a transaction's beginning "can't be read", which sends an admin looking for a role or a
prepared transaction that isn't there. Fix: when `served` is null, run the statement once more before believing it.

### M2. The record of an export whose client left can say less than was sent

`audit_export.rs:283-293`, `248-252`. The last chunk is counted when the next one finds room, or in `drop` if the
channel is open. When the client leaves, the channel is closed, so the last chunk is never counted, taken or not.

Scenario: a client reads everything of the first page and hangs up while the second is being read. `rows`, `bytes` and
`sha256` leave out the chunk it took: up to 64 KiB and a record, which can be hundreds of rows. The brief has these as
"of the bytes handed to the connection", and an audit of what left should err the other way. Fix: `Parts::poll_next`
counts the chunks it hands out in a shared `AtomicU64`, and `drop` counts `waiting` if its chunk is among them.

### M3. A read that is answered during a stop can lose its record

`main.rs`, the `drained` block and what follows `try_join!`. Without running streams the drain ends at once, waits for
exports (none), and flushes. The admin listener may still be finishing a slow browse, or an export request that waits
for the watermark. Its `audit.viewed` or `audit.exported` is submitted after the flush, held for its minute, and
discarded by `audit_task.abort()`; the log only counts it. The brief wants a record for each read answered 200.

Refusals had this before, but they are answered fast; these reads can take seconds. Fix: after `try_join!`, wait for
`exports_ended()` and flush once more, both within a second, before the abort.

### M4. Ctrl-C leaves the records gathered so far beside the target (the builder's fourth concern)

`crates/sekisho-cli/src/commands/audit.rs:50-75`. Confirmed: the file is deleted by `Drop`, which a killed process
doesn't run. An interrupted export of a month is the likely case, not a rare one, and what stays is names, addresses
and `User-Agent`s in a hidden file, on Windows with the folder's permissions. `docs/cli.md` says a cut download leaves
no file. Fix: `tokio::select!` the download with `tokio::signal::ctrl_c()`, as `run.rs` and `mcp_bridge` do, and return
an error, so that the file is dropped. `kill -9` can't be helped.

### M5. 30 s without a byte is short for the CLI (the builder's third concern)

`commands/audit.rs:33-35`, `server.rs` (`download`). Judged: real but narrow.
- The CLI sends no filter, so an admin's pages are always full and fast.
- A person's own export is the selective one, and the indexes on the actor serve it: 0.4 ms with a custom plan, 178 ms
  with a generic one, on 2 million rows.
- Over the API, a filter without an index (`tool`, `outcome`, an environment's name) scanned 2 million rows in 0.2 to
  0.9 s, so 30 s is tens of millions of rows in the window. `curl` has no such limit, but a proxy may.
- The other way there is waiting for a permit behind five slow reads, before any page.

Nothing is lost: the command exits 1. But trying again can't help. Fix: give `audit_export` its own idle limit of some
minutes; the 30 s to connect and to get an answer stay. No change to the server is needed.

## Noted, not counted

- An admin's `audit.viewed` for a page asked for with only a cursor doesn't say which times it covered, and the cursor
  isn't signed, so its window can be made up. It is as the brief says ("as given ... without `cursor`") and the report
  names it. If the owner wants the window on record, add the cursor's `from` and `to` when a cursor was used.
- The services and hooks listeners still wait without a limit for a client that reads nothing. That is from before
  this task, and only the gateway should reach them.

## Checked and found right

- **Pages.** `(time, id)` keyset with the same order in SQL and in Rust's merge (UUIDs compare by bytes in both);
  each table gives a whole page before the cut, so merging can't skip. Browse reads `limit + 1`. Microseconds are kept
  whole between the cursor and the database. `from` is included through the nil ID.
- **The watermark.** `recorded_at` defaults to `clock_timestamp()`, and an INSERT takes its lock on the parent before
  it is evaluated, so a writer not seen in `pg_locks` records later than `clock.now`. If a session's `xact_start` is
  that of a later transaction, the earlier one has committed, and the page's statement, which starts after, sees its
  rows. No transaction spans the two statements. Attaching a partition takes no `RowExclusiveLock` on the parent.
- **An export's end.** `to` is checked against `settled` and `served` before the first page, and nothing can be
  recorded before `to` afterwards. Adjoining exports meet without gap or overlap.
- **SQL.** Only fixed column and table names are formatted in; every value is bound.
- **Scope.** `readable` is on every query of both kinds and of the request route, in parentheses, after the filters.
  `credential`, `request_id` and `coding_tool` drop the target's branch. The nine fields are blanked in the store, so
  JSON, NDJSON and CSV agree. A cursor of an admin's gives a person nothing more. The 403 is the same for a person, an
  agent and nobody, before any query; the request route gives one 404 for another's request and for none. Upper-case IDs
  are made equal first.
- **The cursor.** Limited to 1,024 bytes, strict base64, unknown fields refused, bound to route, order and filter
  (values can't hold the line break that parts the hash's lines), times outside the years 0-9999 refused. No panic
  found for hostile input, nor an overflow in dates, `limit` or the token sum.
- **Permits.** Nothing waits for an audit permit while it holds a connection, so no deadlock. An export holds neither
  while it waits for its client. `still_stands` looks at the session, the person and the admin mark between pages, and
  an error of the database ends the export.
- **The export's end and record.** One record however it ends: `ended` starts as `error`, so a panic or a dropped task
  is a failure. `_running` is dropped after the record is submitted. `End` is sent only after the last chunk was taken.
  Over HTTP/1.1 a channel that closes without it cuts the chunked body.
- **The stop.** `serve_until_stopped` gives up only the admin listener, and only when the budget is over; the four
  listeners still end together through `try_join!`. Exports end at the stop's beginning, not after the drain.
- **CSV.** The guard comes before the quotes and covers the seven starts; numbers pass; a JSON cell can't start like a
  formula. Quoting and CRLF are by RFC 4180.
- **The CLI's file** (by reading). Made beside the target, renamed only after a clean end and `sync_all`; on Windows
  `MoveFileExW` replaces an existing file, and a target that is open gives an error and no leftover. The hash is of
  what was written. A 401 exits 4.
- **Collapsing.** Only `audit.viewed` among the successes; its key has the actor and the whole `details`.

## Verdict

**Changes needed: fix I1 and I2, then it can go in.** Reading, paging, scope and the watermark hold up. I1 undoes the
quarter-of-the-pool rule the design relies on, and any signed-in person can trigger it. I2 breaks a promise the brief
and the docs make in bold; its fix is a few lines. M1-M4 are small enough to do in the same round; M5 is a constant.
