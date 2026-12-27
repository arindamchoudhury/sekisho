# Task 13, review of the text: tests and docs

Against `bdb7104`. Read only; no suite was run. "Text" is the plan,
`.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md:2416-2511`.

**Critical 0, Important 15, Minor 6.** One point may need the owner (I15:
an unattended SIEM pull has no credential it can use).

## Important

### I1. The default `from`/`to` move, but the cursor is bound to the filter

- **Text:** "`from`, `to` (RFC 3339; default the last 24 h browsing …)";
  "`filter_sha256`}; another filter … is 400 `invalid_cursor`".
- **Evidence:** The text doesn't say whether the hash covers the filter as
  the caller gave it or as resolved. The only paging test is in the store's
  file, where the caller passes fixed times.
- **If built as written:** Hashing the resolved filter makes page 2 of a
  request without `from`/`to` a 400, since "the last 24 h" has moved. If the
  first request's `to` is frozen instead, an `order=recorded` pull never sees
  anything newer than its first request. Neither fails a named test.
- **Change:** Say: the hash covers only what the caller gave (never the
  cursor, `limit` or a default); the resolved bounds of a browse travel in
  the cursor; `order=recorded` has no default `to`. Add API tests, two
  requests at different times, without `from`/`to`: page 2 of a browse
  answers 200 and starts where page 1 ended; a recorded pull resumed later
  returns a record made after its first page.
  The `audit.viewed` collapse key needs the same rule: hash the filter as
  given, or every unbounded read makes its own row.

### I2. What `next_cursor` is at the end of a pull isn't said

- **Text:** "Answer `{ "records": [...], "next_cursor": … }`".
- **If built as written:** The usual reading is `null` on the last page. A
  SIEM that has caught up then has nothing to resume from; it restarts from a
  time and gets duplicates or gaps. An empty page has no last row to make a
  cursor from.
- **Change:** `order=occurred`: null at the end. `order=recorded`: always a
  cursor; on an empty page, the one sent. Test: pull to the end, get an empty
  page with a cursor, add a row, pull again with it, get exactly that row.

### I3. "2 h" doesn't cover rows Sekisho writes later than that

- **Text:** "searches `occurred_at >= cursor time - 2 h` (pruning; the
  writer's 30 s and a one-hour stream fit in it)"; `a_late_row_is_pulled`
  with a row "20 minutes old".
- **Evidence:**
  - `crates/sekisho-hooks/src/ratelimit.rs:121` `FALLBACK_MAX` is 24 h; the
    fallback at `:495-516` waits up to that long, and the row's `occurred_at`
    is the request's start.
  - `crates/sekisho-store/src/audit/backfill.rs` copies old quarantines with
    their old `occurred_at` and today's `recorded_at`
    (`docs/audit.md:283-292`).
- **If built as written:** A SIEM pull silently and permanently skips them,
  which is what D361 exists to prevent. The test's 20 minutes can't notice.
- **Change:** Derive the window from the longest delay in the code (24 h plus
  a margin), or drop the bound and let an index on `recorded_at` do it. Test
  a row at the edge (recorded 24 h after it occurred), named after the
  constant so changing one breaks the other. Say how backfilled rows are
  read (`order=occurred`), in the docs too.
- **Related:** A row written in a change's own transaction gets `recorded_at`
  at insert (`0026_audit.sql`, `clock_timestamp()`) and is visible at commit.
  A transaction open longer than 5 s is skipped. Either test it (insert,
  hold 6 s, pull, commit, pull again) or state the limit in the docs.
  `.private/research/plan-6-standards.md:118-122` names the
  `pg_snapshot_xmin` alternative.

### I4. `csv_cells_are_guarded` passes without a guard

- **Text:** "`csv_cells_are_guarded` (a key named `=HYPERLINK(...)`)".
- **Evidence:** A key's name isn't a cell. It is inside the `details` JSON
  (`crates/sekisho-store/src/keys.rs:277-279`), so the cell starts with `{`.
- **If built as written:** The test either asserts a `'` that never comes, or
  is written so that it passes with no guard at all.
- **Change:** Use values that do start a cell and that outsiders choose:
  `user_agent`, `mcp_tool` ("as the client wrote it"), a registered client's
  name (`target_name` of `account.client_registered`). A table test for each
  of `=`, `+`, `-`, `@`, tab, CR; add LF, which OWASP's CSV Injection page
  also lists. Plus a cell with a comma, a quote and a newline read back whole
  by a CSV reader, and the same row in NDJSON unchanged.
- **Also undefined:** The rule as written turns the number `-32601`
  (`tool_calls.jsonrpc_code`) into `'-32601`. Say that numeric columns are
  exempt, and test it.

### I5. `paging_never_skips_or_repeats` passes with a broken cursor

- **Text:** "5,000 rows with equal timestamps, pages of 1,000 → every row
  once".
- **If built as written:** With every timestamp equal, a cursor that compares
  the ID alone passes, and that cursor skips rows on real data. So does one
  that truncates time to milliseconds.
- **Change:** Groups of equal times, times one microsecond apart, IDs whose
  order is not the time order, rows on both sides of a month's boundary; both
  orders; rows inserted between two pages (a browse shows no duplicate; a
  recorded pull shows them later). Smaller numbers do the same: about 60 rows
  with pages of 7.
- **And `/calls`:** Without `kind`, one answer merges `model_calls` and
  `tool_calls`. Nothing says how one cursor covers both, and nothing tests
  it. Add rows from both with equal and interleaved times, a page boundary
  falling between the two tables, and each `kind` alone.

### I6. The 5 s watermark makes tests slow or empty

- **Text:** "`order=recorded` serves rows with `recorded_at < now() - 5 s`";
  exports are "in `recorded` order".
- **Evidence:** The API tests make rows through the app, so `recorded_at` is
  now, and the triggers in `0026_audit.sql` refuse the UPDATE that would
  backdate them.
- **If built as written:** Every export test sleeps over 5 s, or exports
  nothing. On an empty export these pass: "without the admin's address … in
  both exports", `the_export_hash_matches_the_bytes`, `exports_use_otel_names…`.
  The watermark itself has no test.
- **Change:** Make the delay a parameter of the store's query, zero or short
  in the server's tests. Require every "is left out" assertion to find the
  row first. Test the watermark in the store: a row recorded now isn't
  served; the same row is, when asked with a later `now`; the cursor of the
  first pull doesn't step over it.
- **Say too:** whether an export leaves out rows newer than 5 s when `to` is
  now. If it does, the docs must say so.

### I7. An export that is cut off has no test, and one case isn't specified

- **Text:** "(`complete: false` when the client went away)".
- **If built as written:** The client-gone path is untested. A database error
  midway isn't mentioned: headers are already sent as 200, so ending the body
  normally gives a short file that looks whole.
- **Change:** Specify and test:
  1. The client goes away → one `audit.exported`, `complete: false`, with the
     rows and hash of what was sent.
  2. The database fails midway → the body ends in an error, never cleanly
     (assert the reader gets an error), and the row says `complete: false`.
  3. A finished export → exactly one row, `complete: true`.
  4. No records → 200, the CSV's header row alone, a row count of 0.

  Killing the server leaves no `audit.exported`; the docs should say so.

### I8. The CLI has no test, and its client can't do an export

- **Text:** "`crates/sekisho-cli/src/commands/audit.rs` (`sekisho audit
  events`, `sekisho audit calls`, `--export ndjson|csv --from --to -o
  <file>`)"; "Implement, the CLI too". No CLI test in Files or Step 1.
- **Evidence:** `crates/sekisho-cli/src/server.rs:22-26`: 30 s for a whole
  request and 64 MiB for an answer, which is held in memory.
- **If built as written:** A month's export fails at 30 s or 64 MiB, and no
  test says so. `-o` can leave a partial file that looks whole.
- **Change:** Files: modify `crates/sekisho-cli/src/server.rs` (a streamed
  request, with an idle limit instead of a total one) and
  `crates/sekisho-cli/src/commands.rs`; test `crates/sekisho-cli/tests/audit.rs`
  (the harness of `tests/grants.rs` runs the real server). Tests:
  - each filter flag reaches the API; paging flags; `--json` or a table;
  - an export equals the API's bytes, and its printed SHA-256 the file's;
  - an answer larger than the limit streams (make the limit a parameter);
  - a cut-off stream gives a non-zero exit and no file at `-o` (write beside
    it, then rename); an existing file isn't replaced by a failed export;
  - control characters in a User-Agent don't reach the terminal
    (`hidden_chars::plain`, as other tables);
  - `--export` without `--from`/`--to`, and a person naming someone else,
    with the exit codes of `docs/cli.md:1257-1270`.

### I9. Filters: most have no test, and several have no meaning on calls

- **Text:** the list of filters; only `target` and `key` say "events only".
- **Evidence:** `model_calls` (0027) has no `outcome`, `reason` or
  credential kind (it has `status` and `key_id`, null for a signed-in
  person). `tool_calls` has `outcome` and no `reason` or `event`.
  `tool` can mean the coding tool (`tool_name`) or the MCP tool (`mcp_tool`).
  No API route takes query parameters yet, so there is no convention;
  `docs/api.md:46-49` promises that a misspelt field is refused.
- **If built as written:** `acter=person…` is ignored and exports everybody's
  records. `outcome=refused` on `/calls` returns either all model calls or
  none, and nobody decided which. `credential=<session>` finds no model call
  and looks like an answer.
- **Change:** A table in the text: filter × (events, model, mcp, agent), with
  the column each one reads. An unknown, repeated, empty or inapplicable
  parameter is 400 naming it. Split `tool` into two names. Tests: one table
  test in `audit_query.rs` that, for each filter, has a row that matches, one
  that doesn't, and one combined with a second filter; one in `audit_api.rs`
  for the 400s: a misspelt name, `kind=other`, `target=person` without an ID,
  a bad time, `from` after `to`, `limit` 0 and 1,001 (1,000 is fine); an
  `event=key.` prefix that doesn't match `keys…`, with `%` and `_` literal.

### I10. A person must not get around the forced filter, by any parameter

- **Text:** "naming another person as the actor, `on_behalf_of` or target of
  a filter is 403 and recorded"; `a_person_sees_only_their_records` "(by
  filter, cursor, request ID)".
- **If built as written:** The three named cases aren't spelled out, and one
  leak isn't considered: **the hidden fields work as an oracle.** In a row
  where the person is only the target, `credential=…`, `request_id=…` or
  `tool=…` still selects on the hidden value, so a match confirms the admin's
  request ID or tool. `calls/{request_id}` does the same.
- **Change:** Say that a filter on a hidden field doesn't match rows where
  the caller is only the target. Tests, each with rows of the other person
  present and an admin seeing them as the control:

  | Asked by Ada | Expected |
  |---|---|
  | `actor`, `on_behalf_of`, `target=person:` Bo | 403 each, recorded |
  | the same with an ID that is nobody's | the same 403, same text |
  | her own ID, also in upper case | 200 |
  | `credential`, `key`, `environment` of Bo's | 200, none of Bo's rows |
  | an admin's cursor for the same filter | only her rows, or 400 |
  | `calls/{id}` of Bo's; of an ID that doesn't exist | the same 404 |
  | `credential`, `request_id`, `tool` of the admin who ended her session | that row isn't there |
  | both export formats, for the first four rows | the same |
  | an admin whose mark was removed, next request | a person's view |

  For the recorded 403, state the event and reason: a handler's 403 is
  `access.refused`, reason `forbidden`
  (`crates/sekisho-server/tests/api_refusals.rs`), while `wrong_person`
  exists too (`crates/sekisho-core/src/audit.rs:598`).

### I11. Agents and keys as callers aren't mentioned

- **Text:** "anyone else reads only rows where they are the actor…".
- **Evidence:** Today four routes take an environment key and the rest answer
  401 (`docs/api.md:12-20`); tokens for one MCP endpoint and for working as an
  agent are refused (`:29-35`). "Anyone else" could be read as including keys.
- **Change:** Say "a signed-in person". Test 401 on all three routes for: no
  token, a person's environment key, an agent's key, an MCP endpoint's token,
  an agent-delegated token. Test that a person sees the calls their agent's
  key made (`on_behalf_of`), and not calls of an agent they merely manage.
  Document the last one in `docs/agents.md`: a holder of Manage doesn't see
  the agent's records.

### I12. The export's fields aren't pinned

- **Text:** "the export adds the cache counts under that name";
  `exports_use_otel_names_and_schema_version`.
- **Evidence:** `semconv.rs` renames `cost_*` to `sekisho.cost.*_usd`,
  "exported in USD", while the columns are integer micro-USD. The hash of a
  tool's definition is `bytea`, the address `inet`.
- **If built as written:** The rule left by Task 6 has no test; neither does
  the cost unit. A name saying USD over a micro-USD value is off by a million
  and nothing fails.
- **Change:** Name the tests: input 100, cache read 20, cache write 5 →
  `gen_ai.usage.input_tokens` 125, and with null cache counts 100 (say
  whether the JSON answer does the same as the export; it should); 1,234,567
  micro-USD → `"1.234567"`, the decimal string of `docs/api.md`; the hash in
  hex; an address without its mask; times in RFC 3339 UTC; the CSV's header
  row and column order fixed, the same for all kinds on `/calls`; each
  `field_name` used once per answer. One golden record per table and format.

### I13. The Docs list misses sentences that become false

- **Text:** "Docs: `docs/audit.md` …, `docs/api.md`, `docs/cli.md`".
- **Change:** Add these files to the list, with the sentences:

  | Where | What is wrong or missing afterwards |
  |---|---|
  | `docs/audit.md:11-12` | "There is no command, API or page to read them yet." |
  | `docs/audit.md:23-36`, `:294-336` | No `audit.viewed`, `audit.exported`; columns shown without their exported names |
  | `docs/audit.md:338` | "An event that isn't a refusal is never merged with another": `audit.viewed` is |
  | `docs/audit.md:346-371` | The section on identical refusals: reads of others too, by admin and filter; up to a minute late |
  | `docs/audit.md:554-557` | "A long read … such as a `pg_dump`": a long export does the same |
  | `docs/budgets-and-spend.md:205` | "**There is no command, API or page to read them yet**" |
  | `docs/budgets-and-spend.md:220-221` | Input without the cache, where the export's count includes it |
  | `docs/README.md:63-74` | "read from a running stack's database only" (twice), "with no way to read them yet"; `:92` the table |
  | `README.md:76-77` | "There is no way to read the records yet." |
  | `README.md:424` | Release 3 streams audit to a SIEM: say that is push, and pulling works now |
  | `docs/api.md:3-5`, `:7-26` | "no … CLI for it yet"; "Everything else is for admins" (the audit routes aren't) |
  | `docs/api.md:46-49`, `:64-77`, `:81-151` | Unknown query parameters; 400 `invalid_cursor`, 403 for naming another person; three routes |
  | `docs/cli.md:3-7` and its command list | The new commands |
  | `docs/people-and-sign-in.md:226-236` | What a person can read about themselves |
  | `docs/agents.md:289-317`, `docs/mcp.md:682-695` | Where to read those records, and who can |
  | `crates/sekisho-server/src/api/mod.rs:1-9`, `crates/sekisho-e2e/tests/audit.rs:2`, `crates/sekisho-e2e/src/lib.rs:421-425` | Comments saying the same |

### I14. The e2e test has no content

- **Text:** "e2e `audit`"; "Run … e2e `audit` once".
- **Evidence:** The suite reads the database today, and its helpers wait up to
  90 s because repeated refusals are held for 60 s. Task 17 (`:2754-2785`)
  expects a person's own view and a month's export with the right hash.
- **Change:** One test, reading only through the admin listener and the CLI:
  1. Ada signs in and makes a key; one model call and one MCP tool call with
     it; an admin revokes the key; one refused call with it.
  2. Admin, `/audit/events?key=<id>`: created, then revoked, in that order.
  3. Admin, `/audit/calls?actor=<Ada>`: both calls, one from each table;
     `/audit/calls/{request_id}` of the model call returns it. Compare the
     request ID with the one the gateway returned.
  4. Ada, the same: her calls; the revocation with the admin's name and
     without address, User-Agent, credential and request ID. Naming the admin
     as actor: 403.
  5. Admin pulls `order=recorded` to the end, keeps the cursor; Ada makes a
     second key; the next pulls (poll, at most 15 s) return that record and
     nothing seen before.
  6. `sekisho audit events --export ndjson` and `csv` to files; `sha256sum`
     of each equals its `audit.exported` record, `complete: true`.
  7. None of the answers or files holds the key's secret, a session token or
     the provider key.

  Step 1's refusal is asserted last, so that its minute passes during the
  rest. Leave the existing tests on SQL: moving them adds waits for nothing.

### I15. The SIEM and record-keeping docs lack what an admin needs, and one step isn't possible

- **Text:** "how to keep records longer than their setting by exporting them
  …; reading, paging, pulling into a SIEM with `order=recorded`".
- **Possibly the owner's decision:** All three routes need a person's
  session. An access token is short-lived, and since D366 every session ends
  at an absolute limit (7 days by default). So an admin's scheduled pull stops
  at least weekly until a person signs in again. Either say this plainly as a
  limit of this version, or add a read-only audit credential (new scope; not
  proposed for this task).
- **Change:** List the content:
  - **SIEM:** the loop as a script; keep the cursor only after storing the
    page; records arrive 5 s late, refusals and `audit.viewed` up to a minute
    more, a model call that was cut off up to a day; drop duplicates by `id`;
    `invalid_cursor` after changing the filter means starting again from a
    time; what an outage longer than the retention loses.
  - **Keeping longer:** one export per month (31 days at most) and per route,
    at least a day after the month ends, and before the retention deletes it;
    the legal hold as the alternative.
  - **Checking a file:** `sha256sum`, and finding the export's record
    (`event=audit.exported`). The hash is of the bytes as sent, so opening
    and saving a CSV changes it. It shows that the file is what Sekisho sent,
    not that the records are true.
  - **CSV:** import it as text; the leading `'` isn't in the record; use
    NDJSON for exact values.
  - **A person:** the command for their own records, the fields left out where
    they are only the target, that they aren't told when an admin reads their
    records (`audit.viewed` targets nobody), and group changes they do see.

## Minor

### M1. Files and the coverage table

- **Text:** "routes; the coverage table marks them read-only".
- **Evidence:** `AUDITED` holds only POST, PUT, PATCH and DELETE routes, and
  `crates/sekisho-server/tests/audit_coverage.rs` fails on an entry that
  isn't one. What does change there: `ELSEWHERE` has
  `("audit.viewed", Writer::Pending(13))` and `("audit.exported",
  Writer::Pending(13))`, and the test's `13..=17`.
- **Change:** Replace the sentence: both become `Writer::By(…)`, and the range
  `14..=17`. Add to Files: `crates/sekisho-server/src/api/audited.rs`,
  `crates/sekisho-server/tests/audit_coverage.rs`,
  `crates/sekisho-core/src/audit.rs` (M2), `crates/sekisho-store/src/lib.rs`,
  `crates/sekisho-server/src/main.rs`.

### M2. `an_admin_read_of_others_is_recorded_once_a_minute`

- **Evidence:** `collapses()` is false for any success
  (`crates/sekisho-core/src/audit.rs:384-386`), and the tests' `flush()`
  writes held rows at once, so a server test can't show the minute.
- **Change:** Core: `audit.viewed` collapses on success, nothing else does.
  Store, with a short `collapse_window`: two reads in the window are one row
  with `count` 2, a third after it is a second row. Server: two filters, two
  admins → separate rows; the next page of the same read → the same row; an
  admin reading only their own → none; an unfiltered read → one; the row has
  no target.

### M3. The 31 days, and which reads are recorded

- **Change:** Test exactly 31 days (200) and one second more (400); an export
  without `from` or `to` (400); `format=csv` against a different `Accept`
  (say which wins); an unknown `format` (400), and an `Accept` of `*/*` gives
  JSON. Say whether an admin's export writes `audit.viewed` too (one record
  is enough) and that a person's own export writes `audit.exported`.

### M4. OCSF: size it to event families, and check it

- **Text:** "the OCSF 1.10 mapping table".
- **Evidence:** `EVENTS` has 106 names. D357 only says a mapping is
  documented; the research rates it "could"
  (`.private/research/plan-6-standards.md:133`). `docs/audit.md` already
  misses one event, `webhook.disabled` (written by a later task), and nothing
  would notice a gap in a table of 106 rows.
- **Change:** About ten rows by prefix: `auth.*` → Authentication 3002,
  `session.*` → 3002 or Authorize Session 3003, `account.*`,
  `local_account.*`, `user.*` → Account Change 3001, admin changes → Entity
  Management 3004, grants and access → User Access Management 3005, calls and
  refusals → API Activity 6003; plus the five or so fields that map (time,
  actor, source address, status, message). Call it a guide, not an OCSF
  export. A test in `sekisho-core` reads `docs/audit.md` and fails when a
  prefix in `EVENTS` has no row, or when a name in the field table isn't what
  `semconv::field_name` gives.

### M5. Months, retention and the index

- **Change:** Add to `audit_query.rs`: a range whose month was already
  deleted answers with the rest and no error; a read across two months. Say
  whether an export holds one transaction throughout: if so it puts off
  deletion (`docs/audit.md:554-557`), if it pages it doesn't. An `EXPLAIN`
  test for the two `0030` indexes isn't needed; checking that a new month's
  partition has them is enough.

### M6. `the_key_filter_finds_a_keys_whole_history`

- **Change:** Say what the history is: created, changed, suspended, resumed
  and revoked, for a person's key and for an agent's; and that a refused call
  made *with* the key isn't in it (that is `credential`). Otherwise a test
  with one event passes.
