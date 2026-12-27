# Task 13, code review: the judge

2026-12-27, on the uncommitted tree over `bdb7104`. R1 = correctness, R2 = plan, R3 = tests and docs. No cargo build
or test was run and no code was changed. What rests on Rust behaviour comes from reading sqlx 0.9.0, hyper 1.12.0,
axum 0.8.9 and the code; the watermark was measured on a throwaway `postgres:18` (removed), and the new SIEM loop was
run in bash with stubs for `sekisho`, `curl` and `sleep`.

**28 findings: 0 Critical, 4 Important, 24 Minor.**

| Verdict | Important | Minor | All |
|---|---|---|---|
| Upheld | 2 | 19 (one may wait) | 21 |
| Upheld with a different fix | 1 | 4 | 5 |
| Downgraded | 0 | 0 | 0 |
| Rejected | 1 | 1 | 2 |

**Not ready to commit until J1, J2 and J3 are in.** The e2e test and the WSL2 run (Step 4) are still to do.

Short names: `query.rs` = `crates/sekisho-store/src/audit/query.rs`; `audit.rs` =
`crates/sekisho-server/src/api/audit.rs`; `audit_export.rs` beside it; `audit_api.rs` =
`crates/sekisho-server/tests/audit_api.rs`; `audit_query.rs` = `crates/sekisho-store/tests/audit_query.rs`.

## Verdicts

| Finding | Verdict | Evidence | Fix |
|---|---|---|---|
| R1-I1 a caller who hangs up frees the permit, the query goes on | **Upheld, Important** | See "Looked at hardest" 1 | J1 |
| R1-I2 over HTTP/1.0 a cut export looks whole | **Upheld, Important** | See 2 | J2 |
| R3-I2 the SIEM loop goes blind when its person is no admin | **Upheld, Important; different fix** (docs only; check after the page, not before) | See 4 | J3 |
| R3-I1 `cache_write` isn't OpenTelemetry's name | **Rejected** | See 3 | none |
| R1-M1 the watermark holds back for no writer | **Upheld, Minor** | Measured: at 194 one-row inserts a second, 414 of 17,243 marks (2.4 %) came back null; asked a second time at once, 3 (0.02 %). At 5,500 a second, 48 % and 4 %. Nothing is skipped, but an export answers 503 and the log blames a transaction that isn't there | J4 |
| R1-M2 the record can say less than was sent | **Upheld, Minor; smaller fix** | `audit_export.rs:285-292`: with the channel closed, `waiting` is never counted. Also when the sender is dropped with a chunk still in the channel (`stalled`, `stopped`): the receiver delivers it before it sees the end. No shared counter is needed | J5 |
| R1-M3 a read answered during a stop loses its record | **Upheld, Minor; different fix** | `main.rs`: `drained` flushes once, while the admin listener may run on until the budget ends; `audit_task.abort()` then discards. A fixed extra second could pass the 29 s that `docs/running.md:67-70` promises, so use what is left of the budget | J6 |
| R1-M4 Ctrl-C leaves the `.part` file | **Upheld, Minor** | `commands/audit.rs:49-54`: only `Drop` deletes it. `mcp_bridge/mod.rs:706` already has `stop_signal()` | J7 |
| R1-M5 30 s without a byte is short for the CLI | **Rejected** | The brief sets it ("30 s without a byte"). R1 itself found no query near it (0.4 to 178 ms for a person's export on 2 million rows), and nothing is lost: exit 1, no file | may wait |
| R2-M1 (and R1's first note): a read by cursor alone has no window on its record | **Upheld, Minor; half of it** | `audit.rs:393`, `:427`. The cursor isn't signed, so `"filter": {}` can stand for any month. The other half (one row for all pages of a read, however asked) stays as documented | J8 |
| R2-M2 a pull's cursor without `order` is refused | **Upheld, Minor** | `audit.rs:335-337` makes it `occurred` before `:761` compares. The brief: "a client may send only its filters and the cursor" | J9 |
| R2-M3 the column lists aren't tied to the tables | **Upheld, Minor** | `query.rs:280-387` by hand, and the golden header too | J10 |
| R2-M4 the module comment is untrue | **Upheld, Minor** | `api/mod.rs:3-7`: "every other `/api/v1` route is for admins"; the audit's and the agents' aren't | J11 |
| R2-M5 browse or pull is held in three places | **Upheld, Minor; may wait** | True, no wrong behaviour | none now |
| R3-D1 deprecated OCSF classes | **Upheld, Minor** | See 5 | J12 |
| R3-D2 the OCSF fields don't fit calls | **Upheld, Minor** | `MODEL_CALL_COLUMNS` (`query.rs:354`) has no event, outcome or address; `TOOL_CALL_COLUMNS` has an outcome only | J12 |
| R3-D3 the loop ends on an outage and hides errors | **Upheld, Minor** | Exit 4 is only "not signed in" (`output.rs:30`), others are 1; `-s` without `-S` prints nothing | J3 |
| R3-D4 "Checking a file" sees 24 hours | **Upheld, Minor** | Its request has no `from` | J12 |
| R3-D5 the months are UTC | **Upheld, Minor** | Partitions go by UTC months | J12 |
| R3-D6 lists not updated | **Upheld, Minor** | `docs/README.md` CLI row; `docs/api.md:78`, `:86` | J12 |
| R3-D7 the README sentence | **Upheld, Minor** | It stands in the list of what is *not* proven | J12 |
| R3-T1 `sixty` inserts in ID order | **Upheld, Minor** | `(n * 7) % 6 == n` for 0 to 5; `(n * 5) % 6` gives 0, 5, 4, 3, 2, 1 | J13 |
| R3-T2 a `target` filter without its kind would pass | **Upheld, Minor** | `audit_api.rs:205-300`: no other row has `srv:1` | J13 |
| R3-T3 a 3 s margin and a 3.5 s sleep | **Upheld, Minor** | `audit_api.rs:601-615` | J13 |
| R3-T4 one 2 s stall limit for every cut | **Upheld, Minor** | `audit_api.rs:1679`, `:1739`: up to 3 s of waiting under a 2 s limit | J13 |
| R3-T5 an export's own record can hold the next one back | **Upheld, Minor** | `audit_api.rs:498-506` | J13 |
| R3-T6 two clocks | **Upheld, Minor** | `audit_query.rs:341`, `:401`, `:445`, `:495`, `:557`, `:666` | J13 |
| R3-T7 gaps in who may read | **Upheld in part, Minor** | `/calls` in the 403 loop: yes. Showing that the two other tokens work elsewhere: may wait, since both are minted by the real routes and tested there | J13 |

## Looked at hardest

1. **The permit.** Confirmed in the sources. Dropping sqlx's `PoolConnection` spawns `return_to_pool()`, which pings
   first (`sqlx-core/src/pool/connection.rs`); PostgreSQL's `ping` reads until the running query's `ReadyForQuery`
   (`sqlx-postgres/src/connection/mod.rs:94-106`, `:180-188`), and the pool's slot stays taken meanwhile. No cancel is
   sent. hyper drops the handler when the client is gone (`proto/h1/conn.rs`, `mid_message_detect_eof`). The local
   `_room` goes at once. **Other routes leave their connection busy in the same way**, but their queries are short and
   have no permit to undermine. Here the brief asks for one held "for as long as its query runs", so that readers leave
   three quarters of the pool to the hooks. So the fix is for the audit's reads only: the query owns the permit, on a
   task the caller can't cancel, as `sekisho-mcp/src/connections.rs:107-113` does. Not a `statement_timeout`: nobody
   asked for one, and it alone wouldn't keep the cap.
2. **HTTP/1.0.** Confirmed. With an unknown length hyper sends an HTTP/1.0 answer without chunks, ended by the
   connection's close (`proto/h1/role.rs`, `Encoder::close_delimited()`), and a body error only closes the connection
   (`dispatch.rs`). A cut export and a whole one look the same, to `curl`, the CLI and a proxy that asks over 1.0. The
   brief says "a cut export never looks whole". A length can't be known before the end, and a reset isn't possible from
   the handler, so the smallest correct answer is to refuse.
3. **`cache_write`.** The plan pins the GenAI conventions at 0.1.0 (`semconv.rs:21`). In
   `open-telemetry/semantic-conventions-genai`, tag v0.1.0 (`d0e74ba6`), the registry has
   `gen_ai.usage.cache_write.input_tokens`, and the changelog says it was renamed from
   `gen_ai.usage.cache_creation.input_tokens`; `main` agrees. R3 read the old repository's page (v1.46.0), where the
   name is marked deprecated and "moved to the GenAI repository". agentgateway v1.8.1 uses the older name.
   Sekisho's research (`.private/research/plan-6-standards.md:132`) and plan line 474 are right. **Change nothing.**
4. **The SIEM loop.** Confirmed: losing the admin mark ends no session, an admin's cursor serves a person their own rows
   with 200 (the brief wants that), and the loop keeps the moved cursor. Asking `/me` *before* the page, as R3 says,
   leaves a gap: the mark can go between the two. After the page and before storing it, a mark lost before the page is
   seen. If the two requests reach two replicas, one may know a few seconds later; that remains, and is not worth more.
5. **OCSF 1.10.** The schema server (1.10.0) marks 3001 and 3005 deprecated since 1.9.0, superseded by User Management
   (3007), whose activities include create, enable, disable, assigning and removing roles and privileges. 3002, 3003,
   3004 and 6003 aren't deprecated.
6. **The flaky tests.** R3's are real by reading; no failure was seen. One more, not counted: see "May wait" 5.

## Fix list

### J1 (Important, R1-I1). An audit read keeps its permit until its query ends

**`query.rs`.** One private helper that all five readers use (`browse_audit`, `pull_audit`, `export_audit`,
`audit_watermark`, `audit_of_request`):

```rust
/// Runs `read` with a place among the audit's reads and a connection, on a
/// task the caller can't cancel. PostgreSQL goes on with a query whose caller
/// has gone, and the connection stays taken until it ends: so the place must
/// too, or callers that hang up could take the whole pool.
async fn audit_read<T, F, Fut>(&self, read: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(PoolConnection<Postgres>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<T>> + Send + 'static,
{
    // Waited for here, so that a caller who leaves the queue is out of it.
    let room = Arc::clone(&self.audit_reads).acquire_owned().await.ok();
    let pool = self.pool.clone();
    let task = tokio::spawn(async move {
        let _room = room;
        read(pool.acquire().await?).await
    });
    match task.await {
        Ok(result) => result,
        Err(failed) => match failed.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            // The runtime is shutting down.
            Err(_) => Err(sqlx::Error::WorkerCrashed.into()),
        },
    }
}
```

- The methods keep their signatures; they clone the `AuditQuery` and copy `request_id` into the closure. Adjust types
  as the compiler asks.
- `HeldBack::warn` stays with the caller: `pull_audit`'s closure returns `None` when nothing is served.
- The module comment's "Each takes a permit … while its queries run" gets "also when the caller has gone".

**Test,** `audit_query.rs`, `a_reader_who_leaves_keeps_its_place`: a second `Store` on `store.database_url()` with
`max_connections: 4` (one permit). A transaction on the first store runs
`lock table audit_events in access exclusive mode`. Six times
`timeout(100 ms, small.browse_audit(...))` gives up. Then `timeout(5 s, small.database_time())` answers. Roll back;
then a browse on `small` answers too. Without the fix the abandoned reads hold all four connections and it fails.

### J2 (Important, R1-I2). No export over HTTP/1.0

**`audit.rs`.** `events` and `calls` also take `version: axum::http::Version` (an extractor) and pass it to `read`. First
thing in the `Page::Export` branch, before the watermark:

```rust
// Over HTTP/1.0 an answer ends with the connection, so a cut one would
// look whole.
if version < Version::HTTP_11 {
    return Err(bad("an export needs HTTP/1.1 or later: over HTTP/1.0 a cut one \
        would look whole (in nginx, `proxy_http_version 1.1`)".to_owned()));
}
```

**`docs/audit.md`, Exports,** after the bullet "A file that was cut never looks whole":

> - An export needs HTTP/1.1 or later: over HTTP/1.0 a cut one can't be told from a whole one, so it is refused (400).
>   If a proxy such as nginx stands in front, set it to HTTP/1.1 (`proxy_http_version 1.1`).

**Test,** `audit_api.rs`, `an_export_needs_http_1_1`: a raw `TcpStream` sends `GET … HTTP/1.0` with the bearer token for an
export: status 400, `bad_request`, and no `audit.exported`. The same for a plain page: 200.

### J3 (Important, R3-I2, with R3-D3). The SIEM loop stops when it would miss records

**`docs/audit.md`, "Into a SIEM".** Replace the code block (this one was run with stubs: an outage of the token, a 503, an
empty page, a sign-out and a lost admin mark all did the right thing, and the cursor didn't move on the last):

```bash
server=https://sekisho.example.com
next=$(cat cursor 2>/dev/null || echo "from=2026-12-27T00:00:00Z")
get() { curl -sSf -H "Authorization: Bearer $token" "$server/api/v1/$1"; }
while true; do
  token=$(sekisho token)
  case $? in
    0) ;;
    4) echo "signed out: run sekisho login, then this again" >&2; exit 1 ;;
    *) sleep 60; continue ;;
  esac
  if page=$(get "audit/events?order=recorded&limit=1000&$next") && me=$(get me); then
    # Anyone but an admin gets only their own records, with no error.
    jq -e .admin <<<"$me" >/dev/null || { echo "not an admin" >&2; exit 1; }
    # Send them on here. Keep the cursor only once they are stored.
    jq -c '.records[]' <<<"$page" >> events.ndjson || exit 1
    next="cursor=$(jq -r .next_cursor <<<"$page")"
    echo "$next" > cursor
    [ "$(jq '.records | length' <<<"$page")" -gt 0 ] && continue
  fi
  sleep 60
done
```

After the bullet "**It runs as a signed-in admin**" add:

> - **If that person stops being an admin, the answers don't fail:** they hold only the person's own records, and the
>   cursor would pass everyone else's by. So the loop asks `/api/v1/me` after each page, and stops before it stores one
>   if the person is no admin.
> - Errors are printed and tried again after a minute. A 400 `invalid_cursor` won't go away by itself: the filters or
>   the file with the cursor were changed.

No test: it is a page of the docs. Don't bind the cursor to being an admin; the brief has an admin's cursor give a
person their own rows.

### J4 (Minor, R1-M1). Ask twice before believing that a writer's start can't be read

**`query.rs`, `watermark()`:** if `served` is null, run the statement once more and return the second answer. Comment:
"`pg_locks` and `pg_stat_activity` aren't read at one instant: a session that began to write in between has a lock and no
start yet. One that really can't be read is so twice." Leave the SQL alone. No new test (it is a race);
`only_writers_of_the_audit_hold_a_pull_back` must still pass, its one warning included.

### J5 (Minor, R1-M2). A cut export's record never says less than was sent

**`audit_export.rs`, `Drop for Sending`:** count `waiting` whenever there is one; drop the `is_closed()` and `capacity()`
conditions. Comment: "The last chunk of a cut export: the connection may have it, so it counts." In a whole export
`room()` has already taken it.

**`docs/audit.md`, Exports,** at the end of the `audit.exported` bullet: "For one that was cut, `rows`, `bytes` and
`sha256` may include a last piece that didn't arrive."

**Test,** in `a_cut_export_never_looks_whole`: `begun` also returns the length of the first chunk; for `client_gone` and
`stalled` what the client received is `<= details["bytes"]`, without the `+ 200_000`.

### J6 (Minor, R1-M3). A last flush, inside the stop's budget

**`crates/sekisho-server/src/main.rs`.** An `Arc<OnceLock<tokio::time::Instant>>` made before `drained`, which sets it to
`budget_ends`. After `try_join!` and before `audit.pending()`:

```rust
// The admin listener may have answered reads of the audit after the drain's
// flush; what is left of the budget is theirs.
if audit.pending() > 0 && let Some(ends) = stop_ends.get() {
    let _ = tokio::time::timeout_at(*ends, audit.flush()).await;
}
```

An export's record is submitted before its body ends, so `exports_ended()` needn't be waited for again. The bound doesn't
change, so neither does `docs/running.md`. No test: `main.rs` has none for the stop, and it isn't worth a harness.

### J7 (Minor, R1-M4). Ctrl-C deletes the unfinished file

**`crates/sekisho-cli/src/commands/audit.rs`, `audit_export`:**

```rust
tokio::select! {
    done = audit_export_within(ctx, args, TIMEOUT) => done,
    // Dropping the download deletes its unfinished file.
    () = crate::mcp_bridge::stop_signal() => {
        Err(CliError::error("interrupted: no file was saved"))
    }
}
```

**`docs/cli.md`,** "Exporting the audit": "If the download is cut, you press Ctrl-C, or nothing comes for 30 seconds, the
command exits with 1 and leaves no file." No test.

### J8 (Minor, R2-M1). A page asked for by its cursor has the times on its record

**`audit.rs`, end of `Asked::parse`.** With a cursor and no `from` in the request, put the window's `from` into `times`,
written by `stamp`, and its `to` if it has one and none was given. With a `from` in the request change nothing: the
cursor must have the same one, and the pages of that read stay one row, which `an_admin_read_is_recorded` checks. A
SIEM's polls still collapse, since a pull's cursors keep one `from`.

**`docs/audit.md`, "Reading is recorded too".** Replace "The same read within 60 seconds is one record with a `count`,
further pages included if they are asked for with the same filter and times." with:

> A page asked for by its cursor, without `from`, has the cursor's times there. The same read within 60 seconds is one
> record with a `count`, and so are its further pages if they are asked for with the same filter and times.

**Test,** in `an_admin_read_is_recorded` or beside it: a browse with only a filter and `limit=2`, then its cursor with only
the filter: the second record's `filter` has the cursor's `from` and `to`.

### J9 (Minor, R2-M2). A cursor brings its order

**`audit.rs`.** `parse` keeps `order` as an `Option`. `Cursor::read` takes that option, parses the cursor's own order (an
unknown one is `invalid_cursor`), refuses a given one that differs, and returns the order with the window. Without a
cursor, none given is still `occurred`. `cursor.to.is_some() == (order == Occurred)` uses the cursor's order. `to` with
a pull stays 400.

**`docs/audit.md`,** the `cursor` row: "The cursor keeps the times and the order, so you needn't send them again".

**Test,** in `an_empty_pull_gives_its_cursor_back`: the filter and the cursor alone give the same as with
`order=recorded`. The refused cases of `a_cursor_belongs_to_its_query` stay.

### J10 (Minor, R2-M3). A new column can't be forgotten

**Test,** `audit_query.rs`, `every_column_is_read`: for `audit_events` against `AuditSource::Events.columns()`, and for
`tool_calls` and `model_calls` together against `AuditSource::Calls(None).columns()`, the set of
`information_schema.columns` less `schema_version` is equal. No code changes.

### J11 (Minor, R2-M4). The module comment

**`crates/sekisho-server/src/api/mod.rs:3-7`:** "`/api/v1/me` routes are for any signed-in person, and those machines read
(…) for environment keys too. The audit's are for any signed-in person, who gets their own records, and the agents' for
those who may run or manage one; every other `/api/v1` route is for admins." Keep the rest.

### J12 (Minor, R3-D1, D2, D4 to D7). Docs

- **`docs/audit.md`, the OCSF classes:** the two rows with 3001 and 3005 become one: `account.…`, `local_account.…`,
  `user.…`, `tool_grant.…`, `agent_access.…`, `group.members_changed`, `environment.access_changed` | User Management
  (3007). Below the table: "3007 replaces Account Change (3001) and User Access Management (3005), deprecated since OCSF
  1.9."
- **The OCSF fields,** below that table: "Calls have no event and no client address. An MCP or agent call has a
  `sekisho.outcome`; a model call has only its HTTP status, `sekisho.status`."
- **"Checking a file":** the URL ends in `?event=audit.exported&from=2027-01-02T00:00:00Z`, with "Give a `from` a little
  before the export was made: without one you see the last 24 hours."
- **"Keeping records longer":** "once for each month (UTC)".
- **`docs/README.md`, the CLI row:** add "exporting the audit" after "`sekisho check`".
- **`docs/api.md:78`, `bad_request`:** add "; on the audit's routes, a parameter that is unknown, given twice, empty or of
  the wrong type".
- **`docs/api.md:86`, `unavailable`:** "Something Sekisho needs, such as Dex, can't be reached, or records from before an
  export's `to` are still being written; try again".
- **`docs/README.md`, the not-proven list:** replace "[reading and exporting](audit.md#reading-and-exporting) the records
  beyond this: … (most filters, and an export that is cut, are proven inside Sekisho only);" with "most filters of
  [reading and exporting](audit.md#reading-and-exporting) the records, and an export that is cut (each proven inside
  Sekisho only);". And after the sentence that ends "tokens signed with ES384 (a forged one refused).": "So is reading
  and exporting the audit: an admin and a person reading that person's key, calls and refusal, a pull that goes on
  where it was, and `sekisho audit export` in both formats." This holds only once the e2e test has passed.

### J13 (Minor, R3-T1 to T7). Tests

- **T1** `audit_query.rs:210-211`: `(n * 5) % 6`.
- **T2** `each_filter_selects_and_only_where_it_exists`: one more event that differs only in `target_kind: "agent"`, with
  `target_id: "srv:1"`; `target=mcp_server:srv:1` doesn't find it.
- **T3** `a_cursor_belongs_to_its_query`: no `edge`, no sleep. Read two pages of 2 without times and decode both
  cursors: the same `from` and `to`. A row put between them isn't on the second page.
- **T4** `a_cut_export_never_looks_whole`: the 2 s limit only in an app of its own for `stalled`; the rest with the
  default.
- **T5** `an_export_waits_for_what_is_being_written`: `exported(&app, 1).await` before `later` is taken, so that the first
  export's own record is written.
- **T6** `audit_query.rs`, the six `started`: `store.database_time().await.unwrap()`, and the same clock for times that are
  compared with `recorded_at`.
- **T7** `a_person_sees_only_their_records`: the 403 loop over `[EVENTS, CALLS]`, with `target=person:` as the case allows
  (`/calls` without `kind` refuses `target` with 400, so use `kind=mcp` there).

## Plan, design and decisions (the controller)

`decisions.tsv`: **nothing.** D359, D360, D361 and D381 stay true, and D380 isn't touched. Plan line 474
(`cache_write`) stays.

**Plan** (`.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`, Task 13; line breaks as they are there):

P1, Exports, Reading (J1). Old:

```text
  and at least 1, like `charges`, for as long as its query runs. No connection,
```

New:

```text
  and at least 1, like `charges`, for as long as its query runs, also when the
  caller has gone: PostgreSQL goes on with the query. No connection,
```

P2, Exports (J2). Old:

```text
  `cursor` or `limit` with an export is 400. The order is the pull's.
```

New:

```text
  `cursor` or `limit` with an export is 400. The order is the pull's. So is an
  export over HTTP/1.0, where a cut one can't be told from a whole one.
```

P3, Exports, the record (J5). Old:

```text
  connection), `complete`, and `ended` when not complete. No `audit.viewed`.
```

New:

```text
  connection; a cut one may count a last chunk that didn't arrive),
  `complete`, and `ended` when not complete. No `audit.viewed`.
```

P4, Exports, at a stop (J6). Old:

```text
  before it flushes the audit, so their records are kept; and the admin
```

New:

```text
  before it flushes the audit, so their records are kept, and flushes again
  once the listeners have ended, if the budget has time left; and the admin
```

P5, `audit.viewed` (J8). Old:

```text
  `route`, `kind`, `order` and `filter` (as given, with `from` and `to`, without
  `cursor` and `limit`), or `route` and `request_id`. No target: people aren't
```

New:

```text
  `route`, `kind`, `order` and `filter` (as given, with `from` and `to`, without
  `cursor` and `limit`; a page asked for by its cursor without `from` has the
  cursor's times), or `route` and `request_id`. No target: people aren't
```

P6, the watermark (J4). Old:

```text
- It fails closed. A writer whose start can't be read (another role's, a
```

New:

```text
- When it gives `-infinity` it is asked once more, since the two views aren't
  read at one instant.
- It fails closed. A writer whose start can't be read (another role's, a
```

P7, Step 1. No `key.changed` event exists. Old:

```text
  - `the_key_filter_finds_a_keys_whole_history`: created, changed,
```

New:

```text
  - `the_key_filter_finds_a_keys_whole_history`: created, rotated,
```

P8, Step 5, the OCSF row (J12). Old:

```text
`account.`, `local_account.` and `user.` Account Change 3001, grants and access User Access Management 3005,
```

New:

```text
`account.`, `local_account.`, `user.`, grants and access User Management 3007,
```

P9, Step 5, the "Into a SIEM" row (J3). Old:

```text
and stops when that session ends, after 7 days by default** |
```

New:

```text
and stops when that session ends, after 7 days by default**, or when the person is no admin any more: the answers would then hold only their own records, with no error |
```

**Design** (`.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`, 9.11, D381). One clause, for J2. Old:

```text
  holds no database connection; one that is cut ends in an error, never
  cleanly, and its one `audit.exported` says so. A replica that is killed
```

New:

```text
  holds no database connection; one that is cut ends in an error, never
  cleanly (so none is given over HTTP/1.0, which can't show it), and its one
  `audit.exported` says so. A replica that is killed
```

## What may wait, and why

1. **R2-M5,** one type for browse or pull: a refactor with no wrong behaviour today.
2. **A time limit on one audit read** (`statement_timeout`). After J1 slow reads can hold up only other readers of the
   audit. Worth weighing when the web UI (plan 7) brings more readers.
3. **A longer idle limit in the CLI** (R1-M5): only if someone meets the 30 s.
4. **T7's other half,** the delegated and the endpoint's token shown to work where they belong.
5. **e2e,** `crates/sekisho-e2e/tests/audit.rs:358`, `assert_eq!(hers, calls)`: a call recorded between the two reads would
   fail it. Look there first if it fails once.
6. **The hooks' and services' listeners** wait without a limit for a client that reads nothing (R1's second note): older
   than this task, and only the gateway reaches them.

## Questions for the owner

None.

# Re-check of fix round 1

2026-12-27, from `task-13-fix-round-1.diff`, the working tree and the builder's account. Read only: no cargo, so that
tests pass, and that they failed before the fix, is the builder's word.

**Verdict: approved.** All thirteen are fixed as they should be, and I found nothing that the fixes broke. No further
change is needed. The commit still waits for the full WSL2 run and the e2e test, because `docs/README.md` now says that
reading and exporting the audit is proven end to end.

| Fix | Fixed | Does its test prove it |
|---|---|---|
| J1 | Yes. All five readers go through `audit_read`; the wait for a place is outside the task, the place and the connection inside it, and the warning stays with the caller | Yes: six readers who leave, a pool of four |
| J2 | Yes, in the export branch only and after the 403, so a refused person still gets that | Yes: both routes and formats 400, a page 200, no record |
| J3 | Yes. The published loop is the one I ran, letter for letter; both bullets are there | Run with stubs by the builder too |
| J4 | Yes. The SQL is untouched | None wanted; the test for a real hold-back stays |
| J5 | Yes | Yes, and better than what I asked for (deviation 1) |
| J6 | Yes. Bounded by the stop's own budget, so the documented bound holds | None wanted |
| J7 | Yes. If the file is already in place, the signal can't win: nothing is awaited after it is renamed | None wanted; not tried by hand |
| J8 | Yes. A request with a `from` is recorded as before; with only a `to`, that one is kept as given | Yes, against the times inside the cursor |
| J9 | Yes. A given order that differs, an unknown one and one that doesn't fit its `to` are all `invalid_cursor`; `to` with a pull is still 400 | Yes, each of these |
| J10 | No code | Yes, shown to fail with a column left out |
| J11 | Yes | |
| J12 | Yes, every item | |
| J13 | T1 to T7, yes. T3 no longer sleeps | |

## The builder's deviations

1. **J5's stricter `client_gone`: accepted, and right.** My check would have passed without the fix. The new one holds the
   second page back with a lock and compares rows, bytes and hash exactly. I looked for a race on Linux: the lock must
   be taken before the second page is read, and a page is about 14 MB while the sending side buffers at most 4 MB and a
   reader that has stopped lets its own side grow little. So it holds. That the `stalled` check proves nothing about the
   fix is fine; it guards the rule.
2. **`stalled` as a test of its own: accepted.** It is what T4 asked for.
3. **One row for the refusals on both routes: accepted.** That is how refusals collapse (D359), and the count still shows
   that each was recorded.
4. **The first page as a second record of its filter: accepted.** It comes from the test reading the records in between.
5. **J10 compares the calls' two tables together: accepted.** I listed it so. What it misses is a column that a later
   migration adds to both tables and that is put into only one list. May wait.

## The builder's concerns

- The `.part` file and the loop: settled, as it says. The rest of its first list was judged before and stays as it was.
- The README's claim: right to raise. Don't commit that sentence before e2e `audit` has passed.

## Only if the files are open anyway

Three lines weren't wrapped again: the module comment in `crates/sekisho-server/src/api/mod.rs` ("every other …"),
`docs/README.md` ("test sees the gateway …") and `docs/cli.md` ("the command exits with 1 …"). Not worth a round.
