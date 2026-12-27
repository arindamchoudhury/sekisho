# Task 13 code review: plan and decisions

Reviewer 1 of 3 (does the code do what the brief and the decisions say, and is
it well built). By reading only: no build and no test was run. Read: the brief,
the global constraints, the report, the code diff and the source around it,
design 9.11 and section 14, and Tasks 14 to 17. The test files were read in
part (names, the golden record, cursor, viewed-record and e2e tests).

**Critical 0, Important 0, Minor 5.**

## Findings

### M1 (Minor). A read through a cursor can leave an `audit.viewed` that doesn't say which time was read

- **Where:** `crates/sekisho-server/src/api/audit.rs:426-436` (`Asked::details`), `:393` (`times`).
- **Requirement:** "`filter` (as given, with `from` and `to`, ...)"; "the pages
  of one filter within 60 s are one row with a `count`"; D360 (admin reads are
  on the record).
- **Evidence:** `times` holds only the `from` and `to` in the query string. The
  brief lets a client send only its filters and the cursor, and the window then
  comes from the cursor (`:381`, `:389`). So:
  1. the second page of one read, asked for without the times, is another row
     (the builder's deviation 8, documented);
  2. that row has `"filter": {}`, which is also what a plain read of the last
     24 hours leaves. The cursor isn't signed, so an admin can write one for any
     month, and the record reads as "the last 24 hours". Following cursors
     honestly always leaves a first page with its times, so this only matters
     for a made-up cursor.
- **Simplest fix:** when a cursor is given, put the cursor's own `from` and `to`
  into the recorded filter where the request left them out. That closes (2).
  For (1) as well, write given times in the same form (`stamp`), so that the
  pages of a read with explicit times are one row whichever way they are asked
  for. Then change the "same filter and times" sentence in `docs/audit.md`.

### M2 (Minor). A pull's cursor without `order=recorded` is refused, and nothing says so

- **Where:** `crates/sekisho-server/src/api/audit.rs:335-342` and `:761`; `docs/audit.md`, the `cursor` row.
- **Requirement:** "So a client may send only its filters and the cursor."
- **Evidence:** a missing `order` becomes `Occurred` before the cursor is read,
  and `Cursor::read` then compares it with the cursor's `recorded`. A pull asked
  for with its filters and cursor alone gets 400 `invalid_cursor`, whose message
  says "start again without it": wrong advice for someone who only dropped
  `order`. The docs say "with the same filters" and don't name `order`. (The
  SIEM loop in the docs does send it.) No test covers it.
- **Simplest fix:** say "with the same filters and `order`" in the docs row. Or,
  closer to the brief, take the order from the cursor when none is given.

### M3 (Minor). Nothing ties the three column lists to the tables

- **Where:** `crates/sekisho-store/src/audit/query.rs:280-387`.
- **Requirement:** "Each column of the table under `semconv::field_name(column)`."
- **Evidence:** I compared the lists with migrations 0026 to 0028: complete
  today (`schema_version` is added in `fields_of`). But they are another
  hand-written copy, and `fields_are_opentelemetrys` compares against a header
  constant that is hand-written too. A column a later migration adds is left out
  of the answers and exports, and every test still passes.
- **Simplest fix:** one assertion in `audit_query.rs`: for each table, the names
  in `information_schema.columns` less `schema_version` are the source's columns.

### M4 (Minor). The API module's comment now says something untrue

- **Where:** `crates/sekisho-server/src/api/mod.rs:3-6`.
- **Requirement:** the brief changes this comment; Global Constraints: correct
  what the task made wrong.
- **Evidence:** it still says "every other `/api/v1` route is for admins", while
  three routes just added are for any signed-in person. The new sentence only
  covers field names. (The agents' routes already weren't covered; `docs/api.md`
  is right about both.)
- **Simplest fix:** name the audit's and the agents' routes in that sentence.

### M5 (Minor). One fact, browse or pull, is held in three places

- **Where:** `crates/sekisho-server/src/api/audit.rs:223-252`, `:290-321`.
- **Requirement:** quality (needless states).
- **Evidence:** `Asked.order`, the `Page` variant and `Window.to` being `Some`
  all say it. So `read` matches `asked.page` twice, the second time with a `_`
  arm, and a browse needs `window.to.unwrap_or(window.from)`: a fallback for a
  state that can't occur, which would answer an empty page without a word if it
  did.
- **Simplest fix:** `Page::Browse { from, to, after }` and
  `Page::Pull { from, after }`, one `match`, and the order's name derived from
  the page. Not worth holding the commit for.

## The 12 deviations

| # | Verdict | Why |
|---|---|---|
| 1. The test in `providers_models.rs` | Acceptable | One missing argument, and clippy with all features needs it. It has to be in the commit's paths |
| 2. The request ID comes from the record | Acceptable | I found no route or doc that answers a request ID to a gateway client. Correct the plan's e2e sentence |
| 3. No "changed" event for a key | Acceptable | `EVENTS` has only created, suspended, resumed and revoked, and `agent_key.rotated`. Correct the plan's test line |
| 4. `account.disconnected` is seeded | Acceptable | The reading rule is what is tested; Task 8 tests the writing |
| 5. The watermark also answers `settled`, null for `-infinity` | Acceptable | Same rule. It lets the export tell 422 from 503 by the database's clock |
| 6. A UUID `credential` without `kind` names `mcp` and `agent` | Acceptable | What the two rules of the brief give together |
| 7. A cursor over 1,024 bytes is `invalid_cursor` | Acceptable | A real cursor can be over 256 bytes, so the common rule couldn't hold |
| 8. A next page without its `from` is a second row | To be fixed, Minor | M1 |
| 9. Own ID as `target` is `person:<own ID>` only | Acceptable | The only kind of target that is a person |
| 10. Only the first type in `Accept` counts | Acceptable | "Any other `Accept` is JSON"; documented and tested |
| 11. `sha2` a normal dependency, `time` macros in tests | Acceptable | No new crate |
| 12. The comment in `spend.rs` | Acceptable | It would have been untrue |

Not in the report's list, all acceptable: `-o` also has the long form
`--output`; the CSV's content type has `charset=utf-8; header=present`;
`charges_at_once` became `a_quarter`; `Settings` has `export_stall`, set only by
tests, in the pattern of its neighbours; `docs/running.md` changed.

The report's concern 3 (a silent query over 30 s cuts the CLI's download): the
brief asks for both limits, and the CLI has no filters, so an admin's export
reads along the `recorded_at` index. A person with few records on a busy install
is the case to watch. Not measured; no change asked for.

## Checked, and as the brief says

- **Files:** all created and modified as listed; no new crate; `ELSEWHERE`'s two
  texts; the pending range is `14..=17`.
- **Routes:** three, under `require_user`, with the answers' shapes.
- **Parameters:** `order`, `from`, `to`, `limit` 1 to 1,000 (100), `cursor`,
  `format` over `Accept`. A browse's 24 hours each way, its window fixed in the
  cursor, `limit + 1` rows, null at the end. A pull needs `from` or a cursor,
  refuses `to`, and always answers a cursor.
- **Filters:** all 14 rows against the four kinds, exact match, `environment` by
  ID or name, `event` by name or dotted prefix, closed `reason`, `outcome`,
  `coding_tool` and `kind`, `target` split at the first colon, the `kind` to add
  named in the 400.
- **Errors:** each case of the 400 and 422 lists; `invalid_cursor`; 503 while
  records from before `to` are being written.
- **Cursor:** its eight fields, microseconds, null `to` in a pull, the hash over
  sorted `name=value` lines, a pull's start at the nil ID, the reader applied
  again to every request.
- **Watermark:** the brief's statement, before the page's, on its connection and
  outside a transaction; 5 s, `with_audit_delay` for tests; `-infinity` gives an
  empty page and a warning once a minute.
- **Exports:** 31 days, order, keyset pages of 1,000, a permit only while a query
  runs, a channel of one, the explicit end after the last chunk was taken, an
  error without it, the caller looked up between pages, the five `ended` values,
  the 30 s stall, one record from the drop guard with every named detail, no
  `audit.viewed`, the file names, empty exports.
- **At a stop:** exports end at once, are waited for at most 1 s before the
  flush, and the admin listener is given up when the budget is over.
- **Fields:** names by `field_name`, `sekisho.kind`, `schema_version` made now,
  input with both cache counts, costs as strings, six decimals, hex, no mask,
  nulls left out, CSV by RFC 4180 with one header per route, the formula guard
  and its number exception.
- **Who reads what:** the actor, on-behalf-of and person-target rule in SQL on
  every query; the nine fields emptied in the store; `credential`, `request_id`,
  `coding_tool` and the request route match only their own rows; one 403,
  recorded once by the middleware.
- **`audit.viewed`:** when, what (but M1), no target; `collapses()` and `Key` as
  D359 is amended. The longest free-text filters stay under the 4,096 bytes of
  `details`, by my sum.
- **`calls/{request_id}`:** both tables by either ID, 1,000 of each, one 404.
- **Migration 0030:** the brief's two indexes, and `details->>'key_id' = $1`.
- **CLI:** arguments, no total limit, 30 s to begin and 30 s idle, a temporary
  file renamed at a clean end, the three lines printed.
- **Decisions:** D359 to D361, D365, D371 to D378 and D381 hold. Nothing here
  updates or deletes a record.
- **Later tasks:** Task 16's trace route can use `audit_of_request`, `reader`
  and `viewed` as they are; 0031 and 0032 are free. Nothing makes Tasks 14, 15
  or 17 harder.

Looked at and not filed: the store's `matching` repeats which table has which
filter; it fails closed, and its comment says so. `still_stands` asks the cache,
which forgets an ended session after 65 minutes. One page would have to take
longer than that to send, so over 8 MB in 1,000 records to a client taking a
chunk each 30 s.

## Not proven

The e2e test has never run, and the final run was on Windows only. The brief's
Step 4 (the workspace, clippy, fmt and e2e `audit` in WSL2) is still open, and
`docs/README.md` already says what that e2e test proves.

## Verdicts

- **Spec: met.** Every item of the brief is in the code. M1 and M2 are where it
  reads the brief narrowly.
- **Quality: good.** Clear module borders, the reader's rule in one place, names
  and patterns like the codebase's, nothing sizeable that nobody asked for.
  M1 to M4 are a few lines each and best fixed before the commit; M5 can wait.
