# Task 13's text: review, plan and decisions

Reviewer 1 of 3 (plan and decisions), 2026-12-26, against `bdb7104`. Read
only; no test was run. "Plan" is
`.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md` (Task 13 is
lines 2416-2512), "design" is
`.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`.

**0 Critical, 12 Important, 7 Minor.** Two points need the owner's decision
(12 and 18).

## Important

### 1. A pull that searches only 2 hours back loses rows for good

- **Text:** "searches `occurred_at >= cursor time - 2 h` (pruning; the
  writer's 30 s and a one-hour stream fit in it)". D361 says the same (plan
  129; design 2962-2964, "a stream lasts up to an hour").
- **Wrong because** rows are recorded much later than that:
  - `model_calls.occurred_at` is the request's start (D371: "The request's
    start decides the row's month and day"), and the row is written when the
    call is charged. D371: a kept report "waits at most 24 hours"
    (`crates/sekisho-hooks/src/ratelimit.rs:113-121`, `FALLBACK_MAX` = 24 h).
  - No stream has a one-hour limit. `STALLED` is 60 minutes *without a
    change*, and "a live one ... is never cut short"
    (`crates/sekisho-hooks/src/tally.rs:48-52`).
  - Task 10's backfill records old quarantines at their original times
    (`crates/sekisho-store/src/audit/backfill.rs:60-98`; design 2936-2938).
- **If built as written:** a charged model call recorded more than 2 h after
  it began never appears in any page of the pull, with no error. A SIEM's
  spend and calls then disagree with Sekisho's. The listed test
  (`a_late_row_is_pulled`, 20 minutes) passes anyway.
- **Change:** search from `cursor time - 48 h` (24 h, plus a long stream and
  the writer), or another figure above 24 h with its reason. Partitions are
  monthly, so 48 h reads at most one more partition than 2 h. Replace "a
  one-hour stream" by "a report may wait 24 h before it is charged (D371)",
  in the task, in D361 (plan table, design 9.11, section 14 and
  `decisions.tsv`). Add a test row whose `occurred_at` is 25 h old. Docs: the
  records of quarantines from before the upgrade are not in a pull; browse
  or export their dates. An export made to keep a period should be taken
  at least two days after the period ends, for the same reason.

### 2. Two filters the design requires are missing, and `tool` is ambiguous

- **Text:** "Filters: ... `target` (a kind and an ID, `person:<id>`; events
  only) ... `tool`, `model`".
- **Evidence:** design 2956: "Admins browse and filter by user, environment,
  key, model, **coding tool, server**, tool and time". Neither the coding
  tool nor the server is in the list. In the tables `tool_name` is the
  *coding* tool and `mcp_tool` the MCP tool
  (`crates/sekisho-store/migrations/0026_audit.sql:99-141`;
  `crates/sekisho-core/src/semconv.rs`: `user_agent.name` and
  `gen_ai.tool.name`), so `tool` can be read either way. The server and the
  agent called are `tool_calls.target_kind`/`target_id`, and `target` is
  "events only".
- **If built as written:** nobody can list a server's or an agent's calls,
  or a coding tool's; and the builder picks one of two meanings for `tool`.
- **Change:** `tool` = the MCP tool's name (`mcp_tool`), exact match;
  add `coding_tool` (`tool_name`, exact; both routes); let `target` apply to
  `calls` too (`mcp_server:<id>`, `a2a_agent:<id>`), or add `server` and
  `agent`. Say in the text that design 2956 is what they carry out.

### 3. How `calls` mixes two tables isn't settled

- **Text:** "(`kind=model|mcp|agent`; model calls from `model_calls`, the
  others from `tool_calls`)", then one list of filters for both routes.
- **Missing:** what a request without `kind` returns, and whether `kind`
  repeats; that the order and cursor cover the union of both tables; what a
  filter does on a table without its column. `model_calls`
  (`0027_model_calls.sql:41-91`) has no `outcome`, `reason`, `target`,
  `credential_kind` or MCP tool; it has `status`, and `key_id`, "NULL for a
  signed-in person". `tool_calls` has no `model`. Neither has `event`.
- **If built as written:** `calls?outcome=denied` either drops all model
  calls silently or fails in SQL; `credential=<a session's ID>` finds a
  person's MCP calls and not their model calls, silently, so an
  investigation of a stolen session looks complete when it isn't.
- **Change:** add a table to the text, one row per filter, with its type, its
  match (exact, prefix) and whether it applies to `events`, `mcp`, `agent`
  and `model`. Rules proposed: no `kind` means all three, merged by the order's
  key; one `kind` at most; a filter that a named `kind` or the route doesn't
  have is refused (finding 7); a filter that only some kinds have, sent
  without `kind`, is refused too, with "add `kind=`"; `outcome` for model
  calls is either refused or derived from `status`, and the text says which;
  a model call's key is found by `credential`; docs say that a signed-in person's
  model calls carry no session ID.

### 4. The fields of an answer and an export aren't given

- **Text:** "field names from `semconv`, plus `schema_version`"; "text/csv";
  test `exports_use_otel_names_and_schema_version`.
- **Not settled:**
  - Which columns are returned: `id`, `recorded_at`, `count`, `first_seen`,
    `last_seen`, a call's `kind`, `unpriced`/`estimated`, labels.
  - Null: left out or `null` in JSON. In CSV the columns must be fixed, also
    for a mix of model, MCP and agent calls and for fields left out under
    D376 (empty cell, not a missing column).
  - `before`, `after`, `details` and `labels` in a CSV cell.
  - Costs. They are stored as micro-USD, and `semconv` names them
    `sekisho.cost.<part>_usd`, "kept in micro-USD and exported in USD". The
    API's rule is "Money is an exact USD decimal string"
    (`crates/sekisho-server/src/api/mod.rs:3-8`;
    `crates/sekisho-core/src/money.rs:57`, `to_usd_string`). A raw column
    under a `_usd` name is wrong by a factor of 1,000,000.
  - Times' precision, `definition_sha256` (bytea) and `client_address` (inet)
    as text.
  - Whether `schema_version` is on the page or on each record. An NDJSON
    file has no envelope; `semconv.rs` says "written to each row and each
    export".
- **If built as written:** each is a guess that becomes a public format on
  release, and `schema_version` then has to change to correct it.
- **Change:** one table in the task per record type, column to name to
  format. Proposed formats: RFC 3339 UTC with microseconds; costs as decimal
  USD strings; bytes as lower-case hex; an address without a mask; JSON
  leaves nulls out; CSV has a fixed header per route, in the table's order,
  empty cells for null, and compact JSON in cells for objects;
  `schema_version` on every record in both.
  Say in the text that these names are the exception to the API's snake_case
  rule, and correct the comment in `api/mod.rs`.

### 5. `gen_ai.usage.input_tokens` would mean two different numbers

- **Text:** "the **export** adds the cache counts under that name", while the
  answer also has "field names from `semconv`".
- **If built as written:** browsing shows the uncached count and the export
  the full count for the same call under the same name; the docs' field
  table can only be right for one of them.
- **Change:** "the answer and both exports give
  `gen_ai.usage.input_tokens` as input + cache read + cache write; a null
  cache count adds nothing; a null input count stays null." Test it in the
  JSON answer, NDJSON and CSV.

### 6. `from` and `to` aren't settled for paging, pulling or consecutive exports

- **Text:** "`from`, `to` (RFC 3339; default the last 24 h browsing, required
  for export)"; the cursor holds `filter_sha256`; exports are "streamed in
  `recorded` order".
- **Not settled:**
  - If the default is worked out on every page, the resolved filter changes,
    so page 2 is either `invalid_cursor` or a window that has moved.
  - With `order=recorded`, do they bound `occurred_at` or `recorded_at`?
    Where does a first pull start? If `to` defaults to "now", the pull ends.
  - Same question for an export: by which time does a row belong to a
    period, given that it streams in the other one's order?
  - Whether each end is inclusive.
  - Whether `next_cursor` is null or kept on an empty page of a pull. A SIEM
    that gets null has nothing to continue from.
- **If built as written:** monthly exports overlap or miss the boundary row,
  and "how to keep records longer than their setting by exporting them", which
  this task documents, isn't reliable. `the_key_filter_finds_a_keys_whole_history`
  finds only 24 h unless the test sends `from`.
- **Change:** `from` inclusive, `to` exclusive, both on `occurred_at` in
  browsing and exports. The values in use on the first page are carried in the
  cursor; `filter_sha256` covers the parameters as sent. In a pull, `from`
  means `recorded_at` for the first page only (default 24 h ago), `to`
  is refused, and `next_cursor` is always present. Browsing: `next_cursor`
  is null on the last page. State that `key` and `request_id` don't
  widen the default window, or that they do.

### 7. Unknown, malformed and conflicting parameters have no answer

- **Text:** only "another filter, order or a malformed cursor is 400
  `invalid_cursor`" and the 403 have a status.
- **Evidence:** no route in `crates/sekisho-server/src/api/` reads query
  parameters today, so there is no convention to follow; `api/mod.rs` has 400
  `bad_request` and 422 `validation` with field names. Obot met this and says
  why: "A filter that is not valid is 400, rather than ignored, so that a
  mistyped one never reads as no events"
  (`C:\Users\arind\Projects\obot\pkg\api\handlers\adminauditevent.go:36-41`,
  at `145ca3fe1`).
- **If built as written:** axum's `Query` ignores unknown names, so an admin
  who types `actr=<id>` reads or exports everyone's records and takes them for
  one person's.
- **Change:** state: an unknown or repeated parameter, or one the route or
  kind doesn't have, is 400 `bad_request` naming it; a value that doesn't
  parse, `limit` outside 1-1,000, `to` not after `from`, and an export
  without `from` and `to` or over 31 days are 422 `validation` naming the
  field; `limit`, `cursor` or `order` with an export is refused; `format=`
  wins over `Accept`, its values are `ndjson` and `csv`, and an unknown one
  is 422. Types: `actor`, `on_behalf_of`, `credential` and `key` are UUIDs;
  `environment` is a name or an ID, and which (a deleted environment's name
  can be used again); `event` ends in `.` for a prefix and is exact
  otherwise, and `_` is not a wildcard; `target` is `<kind>:<id>` from the
  fixed list of kinds.

### 8. `audit.viewed` can't be written as described, and its content isn't given

- **Text:** "each read of another person's records writes `audit.viewed`";
  "`audit.viewed` collapses like refusals, keyed by admin and filter".
- **Evidence:**
  - `collapses()` is `outcome != Success && COLLAPSING.contains(name)`
    (`crates/sekisho-core/src/audit.rs:382-386`, list at 434-443), so a
    successful `audit.viewed` never collapses. `docs/audit.md:338` promises
    "An event that isn't a refusal is never merged with another", and D359
    is about refusals only.
  - The filter must be in the key, and `Key`
    (`crates/sekisho-store/src/audit/writer.rs:301-313`) has no place for it.
- **Not settled:** whether an unfiltered read, a read filtered to `system` or
  `anonymous`, an agent's rows, an empty page, or
  `/audit/calls/{request_id}` counts; whether each page counts; what
  `details` holds (`.private/research/plan-6-standards.md:75` recommends the
  filter and the row count); whether an export writes it as well as
  `audit.exported`.
- **If built as written:** either one row per page (a 5,000-row browse
  writes 5 to 50), or an implementer changes D359's rule without anyone
  deciding it. A SIEM polling each minute also adds a row a minute that its
  next pull returns; the text should say so.
- **Change:** "Every admin read on these routes that isn't limited by its
  filter to the admin's own records writes one, when it is answered 200.
  `details`: `route`, `kind`, `order`, `filter` (the parameters as sent,
  without the cursor). Pages of one filter, and repeats within the window,
  are one row whose `count` is the number of reads. An export writes only
  `audit.exported`." Add `sekisho-core/src/audit.rs` and the change to
  `collapses()` and `Key` to Files; amend D359 and `docs/audit.md:338`:
  `audit.viewed` is the one success that is merged.

### 9. `audit.exported`: whose, what exactly, and what a failed export leaves

- **Text:** "when the stream ends, one `audit.exported` record with the
  filter, row count and the SHA-256 of the bytes sent (`complete: false` when
  the client went away)".
- **Not settled:** whether a person's export of their own records writes one
  (D360 says "exports", without a limit); the names in `details`; what
  happens when the database fails mid-stream. The status 200 is already sent
  by then, so an export that ends normally looks whole. And a replica that is
  killed during an export records nothing, although the rows left.
- **If built as written:** a truncated export can pass for a full one, which is
  the case the SHA-256 is for; and exfiltration followed by a crash
  leaves no trace, which is what D360 is for.
- **Change:** "Every export writes one, a person's own too. `details`:
  `route`, `kind`, `format`, `filter`, `rows`, `sha256`, `complete`. An error
  after the first byte aborts the body (the client sees a broken transfer,
  never a clean end) and is `complete: false`, as a client that went away
  is. Known limit: a replica killed mid-export leaves no record." If the limit
  isn't acceptable, record the start as well. Test the database error.

### 10. `GET /api/v1/audit/calls/{request_id}` has no answer defined

- **Text:** "returns that request's call and events under the same rule."
- **Not settled:** the shape; a refused request, which has events and no
  call; an MCP call that made agent calls, each with its own request ID
  and `parent_request_id` (D373, migration `0028`); the status when nothing
  is there or nothing may be read; whether it writes `audit.viewed`; how it
  finds a row without a time in partitioned tables.
- **Later tasks depend on it:** Task 16 gives "spans under Task 13's reading
  rule" (plan 2735).
- **Change:** `{ "calls": [...], "events": [...] }`, `calls` holding the
  request's own row and those whose `parent_request_id` it is; 200 when
  either list has a row the caller may read, otherwise 404 `not_found`, the
  same for a request that doesn't exist and one that is another's (docs/api.md
  already does this for agents); `audit.viewed` as in finding 8. State
  that it searches every partition by the request ID's index.

### 11. The CLI is only a file name and one line, and no decision asks for it

- **Text:** "`sekisho audit events`, `sekisho audit calls`, `--export
  ndjson|csv --from --to -o <file>`"; Step 3: "Implement, the CLI too."
- **Not settled:** the filter flags; the table's columns; `--json`, which the
  other list commands have; paging and `--limit`; what `--from` accepts;
  without `-o`, stdout or an error; an existing file; a cut export's partial
  file; exit codes for 403 and a cut export (the codes are in
  `docs/cli.md`, "Output and exit codes": 0, 1, 2, 3, 4); how to look up one
  request.
- **Evidence it is extra:** D360 and D361 name the API only; design 3003-3019
  puts browsing in the web UI (plan 7).
- **If built as written:** the builder designs a command by themselves, and
  Step 1 has no test for it. A cut export saved as `audit.csv` with exit 0
  would be taken for a whole one.
- **Change:** either cut it to the export, which nothing else in release 1
  does comfortably (`sekisho audit export events|calls --from --to --format
  ndjson|csv -o <file>`), or specify it: one flag per API filter, a table
  by default with named columns, `--json` giving the API's answer,
  `--limit`, times as RFC 3339. In both: `-o` writes beside the target and
  renames when the export is whole, a cut one exits 1 and leaves no
  file, and one test for each. I would cut it. It is (our call).

### 12. A SIEM can't pull with any credential that lasts (owner's decision)

- **Text:** Docs: "pulling into a SIEM with `order=recorded`"; Interfaces
  never says what the SIEM signs in with.
- **Evidence:** admin routes take only a person's session token
  (`crates/sekisho-server/src/auth.rs`, `require_user`; `docs/api.md`, "Who
  may call it"); an agent can't be an admin (design 9.14); a session ends 7
  days after sign-in by default, at most 30 (D353, D366). Design 157 puts streaming
  to a SIEM in release 3, "release 1 exports CSV/JSON on demand".
- **If built as written:** the docs describe an integration that stops
  each week until an admin signs in again, and that runs with full admin
  rights.
- **Change:** say in the task and docs that a pull runs as a signed-in admin
  (`sekisho token`) and stops when that session ends; `order=recorded` stays,
  since D361 decided it. **Owner:** is that enough for release 1, or is a
  credential that only reads audit wanted (it touches D360's "no auditor
  role in release 1")? I would keep it as is and state the limit.

## Minor

### 13. Filtering on a hidden field confirms its value

- **Text:** "In a row where they are only the target, the answer and the
  export leave out the actor's `client_address`, ... credential, ...
  `request_id`" (D376).
- **Missing:** the same for filters. `credential=<id>`, `request_id=<id>`,
  `coding_tool=` and `/audit/calls/{request_id}` still match those rows, so a
  row that comes back confirms the hidden value. IDs can't be guessed, but a
  coding tool's name can.
- **Change:** "For a person, a filter on a field that is left out, and the
  request route, match only rows where they are the actor or the
  `on_behalf_of`." One case in `a_person_sees_what_an_admin_ended_for_them`.

### 14. "Anyone else" doesn't say which credentials

- **Text:** "anyone else reads only rows where they are the actor".
- **Evidence:** `/api/v1/me/spend` accepts environment keys
  (`crates/sekisho-server/src/api/mod.rs:126`), and the module comment says
  every route outside `/me`, `/agents` and the four machine routes is for
  admins.
- **Change:** "The three routes take a signed-in person's session token only
  (the `require_user` router). An environment key, an agent's key, an
  `--as` token and a token for one endpoint get 401." Update the module
  comment and `docs/api.md`'s "Who may call it". One test row per
  credential.

### 15. The 403 for "another person" doesn't cover agents or unknown IDs

- **Text:** "naming another person as the actor, `on_behalf_of` or target of a
  filter is 403 and recorded."
- **Problem:** a person who wants what their agent did for them must send
  `actor=<the agent>` and isn't told whether they may. And if an unknown ID
  gives an empty page while a real person's gives 403, the status tells who
  exists.
- **Change:** "For anyone but an admin, `actor` may be their own ID or any
  agent's (their own scope still applies); any other ID in `actor`,
  `on_behalf_of` or a `person:` target is 403, whether or not it exists."

### 16. Files and Docs are incomplete, and one instruction is out of date

- **Text:** "(routes; the coverage table marks them read-only)".
- **Evidence:** `AUDITED` holds only routes "that change something"
  (`crates/sekisho-server/src/api/audited.rs:31-33`), so there is nothing to
  mark. What has to change is `audited.rs:432-433`, where both events are
  `Writer::Pending(13)`, and the range `13..=17` in
  `crates/sekisho-server/tests/audit_coverage.rs` (about line 138).
- **Also missing:** Files: `crates/sekisho-core/src/audit.rs` and
  `semconv.rs` (findings 4, 8), `crates/sekisho-store/src/audit/mod.rs`,
  `crates/sekisho-server/src/main.rs` (the CLI's arguments are there),
  `crates/sekisho-cli/src/commands.rs`. Docs that become false:
  `docs/audit.md:11-12` and `:338`, `docs/budgets-and-spend.md:205` ("There
  is no command, API or page to read them yet"), `docs/README.md:71` ("with
  no way to read them yet") and its row for the audit page at `:92`.
- **Change:** add them; replace the parenthesis by "both events' writers in
  `audited.rs`, and the pending range in `audit_coverage.rs`".

### 17. The formula guard changes negative numbers

- **Text:** "a cell starting `=`, `+`, `-`, `@`, tab or CR gets a leading `'`".
- **Evidence:** JSON-RPC codes are negative: `tool_calls.jsonrpc_code`, and
  `error_type` holds the code as text (`crates/sekisho-store/src/audit/calls.rs`).
- **If built as written:** `-32602` is exported as `'-32602` in both columns,
  which a program can't read as a number.
- **Change:** "except a cell that is only an optional `-` and digits". Amend
  D361's sentence, and add the case to `csv_cells_are_guarded`.

### 18. People can't see that an admin read their records, and only the plan says so (owner's decision)

- **Text:** "An `audit.viewed` row never targets a person (the filter is in
  `details`)."
- **Evidence:** the design doesn't say it. D375 is the owner's: records about
  what someone else did to a person target that person "so they can see". The
  choice is defensible (an investigation shouldn't warn its subject), but it
  limits what D375 gives people.
- **Change:** record it with its reason in design 9.11 and section 14 as
  (our call), and in `docs/audit.md`. **Owner:** confirm that people aren't
  shown that an admin read their records.

### 19. Names and emails in exports: the research's recommendation isn't answered

- **Text:** silent on it.
- **Evidence:** `.private/research/plan-6-standards.md:401-403` recommends
  IDs by default and names, emails and addresses only when asked for. D361
  neither takes nor rejects it.
- **Change:** one sentence in the task and in `docs/audit.md`: exports hold what
  the record holds, names and addresses included, because an admin reads
  the same in the answer; handle the file accordingly. No option in release 1.

## Checked, and in order

- Migration number `0030` is free (the last is `0029`).
- `details.key_id` is written for every `key.*` and `agent_key.*` event
  (`crates/sekisho-store/src/keys.rs:278`), so the `key` filter and its index
  fit what is built, D377 included.
- The fields left out for a person who is only the target are the ones D376
  names.
- No hash chain and no auditor role are asked for, as D360 says.
- The page sizes, the two orders, the 5 s delay and the 31 days match D361.
