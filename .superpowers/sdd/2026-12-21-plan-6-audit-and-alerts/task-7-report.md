# Task 7 report: MCP tool calls and agent calls are recorded

Built 2026-12-25 by an Opus 5.6 agent, test-first with the exceptions under
"RED and GREEN". Nothing is staged or committed. HEAD was `c6ecb24`.

## What was built

**Store**

- `migrations/0028_tool_call_parent.sql`: `tool_calls.parent_request_id` with
  a partial index, and `agent_tool_grants.id` (`DEFAULT uuidv7()`, unique).
- `src/audit/calls.rs` (new): `ToolCall`, `CallKind` and `mcp_outcome` (the
  JSON-RPC code first, then the server's status from 400, then `tool_error`).
- `AuditWriter::call`: calls go through the audit's own queue.
- `ToolAccess::granted_by` and `GrantRef`: the grant and the definition's
  SHA-256 a call was made with.

**Hooks**

- `src/calls.rs` (new): `CallOrigin` (who, with what, which parent),
  `is_request_id`, and `AgentCallEnd`, which writes `agent.call_ended` when it
  is dropped, however the call ends.
- `admit` makes an A2A call's ID, writes the call's only record and returns the
  ID (D372). By route, `extAuthz` answers it in `x-sekisho-request`; the guard
  takes it from `requestAttributes` once the charge secret matches, repeats it
  as `extproc.sekisho_request` and writes the end. Without an ID or the secret
  it logs a warning and writes no end row.
- The MCP guard makes the request's ID (D373) and writes one record per
  `tools/call` when its stream ends. No complete answer is `unknown`. A tool
  the caller's limits or grants leave out is also an `access.refused` with
  `tool_not_granted`.

**Gateway config**

- A2A call routes ask the hook for the ID and pass `requestAttributes`.
  `caller` is now `default(…, null)`. A card route asks for neither.
- The public MCP route sets `x-sekisho-request` from the guard's ID;
  `own_target` sets it again; every other target removes it. It is the 17th of
  `SEKISHO_HEADERS`.

**`sekisho-mcp`**

- `services.rs` reads the header for `tools/call` only: exactly one value of 32
  lowercase hex digits. It goes by `Call` to `Via::post`, which hands it to
  `admit` as the parent and writes its own end row. `tasks/get` and
  `tasks/cancel` pass none.
- `tool_probe.failed` is an audit event, with one word for why.

**Docs**: `audit.md` (new section "MCP and agent calls"), `mcp.md`,
`a2a-agents.md`, `gateway.md`, `agents.md`, `docs/README.md`, `README.md`.

## The candidate fix for `caller`

It holds. `default(response.headers["x-sekisho-caller"], null)` gives a null;
the `set` of the header then has no value and agentgateway removes the header.
Read in the source at `ac3c24da`, and proved on the running stack by
`a_card_fetch_leaves_no_record_and_no_gateway_error`: a call that forges
`x-sekisho-caller` reaches an agent that isn't told who calls without the
header, and the gateway logs no "failed to evaluate". The older test
`an_agent_told_who_calls_gets_a_token_that_verifies_and_one_that_isnt_gets_none`
also sends a forged one and passes.

## Named tests

| Test | Where |
|---|---|
| `a_servers_401_inside_a_200_is_recorded_as_the_servers` | hooks `tests/mcp_guard.rs` |
| `a_tool_error_is_tool_error` | hooks `tests/mcp_guard.rs` |
| `a_jsonrpc_error_wins` | hooks `tests/mcp_guard.rs` |
| `one_record_per_tool_call_across_the_two_hops` | e2e `tests/mcp.rs`, both protocols |
| `an_agent_call_by_route_and_by_tool_is_one_record_each` | e2e `tests/a2a.rs` |
| `an_agent_calls_end_row_has_its_request_id` | by route: hooks `tests/a2a.rs`; by tool: mcp `tests/tools.rs`; both again in the e2e test above |
| `an_agent_that_never_answers_leaves_an_end_row_without_a_status` | hooks `tests/a2a.rs`, mcp `tests/tools.rs` |
| `an_id_without_the_charge_secret_writes_no_end_row` | hooks `tests/a2a.rs` |
| `a_clients_own_request_id_is_never_used` | hooks `tests/a2a.rs` and `tests/mcp_guard.rs`; both e2e tests above forge one too |
| `a_tool_call_without_a_complete_answer_is_unknown_whatever_its_status` | hooks `tests/mcp_guard.rs`, both protocols; end to end as `a_tool_call_whose_client_leaves_is_unknown` in e2e `tests/mcp.rs` |
| `every_agent_request_of_a_tool_call_names_it_as_parent` | mcp `tests/tools.rs` |
| `an_agent_call_for_a_task_poll_or_cancel_has_no_parent` | mcp `tests/tasks.rs` |
| `only_sekishos_own_server_gets_the_request_header` | gateway `tests/render_mcp.rs`; live in `one_record_per_tool_call_across_the_two_hops`, which reads the headers the server got |
| `a_card_fetch_leaves_no_record_and_no_gateway_error` | e2e `tests/a2a.rs` |
| `a_step_up_beyond_the_cap_is_recorded` | e2e `tests/mcp.rs` |
| No row holds an argument or a result | hooks: `a_tool_call_is_recorded_once_with_who_and_what_and_no_words`; e2e: a marker sent as an argument and echoed back is searched for in a `pg_dump` of the whole database, as text and as hex, in `one_record_per_…` and `an_agent_call_by_route_…` |

Added beyond the list: the grant and definition on an agent's MCP row
(`an_agents_tool_call_names_its_grant_and_the_tools_definition`), a refused
tool (`a_tool_a_key_leaves_out_is_recorded_as_refused`), a call Sekisho cuts, a
call that names no server, what an end row says of each kind of answer, the
rendered `requestAttributes`, and the probe event
(`a_failed_probe_is_an_audit_event_without_the_servers_words`).

## RED and GREEN

RED, all in WSL2, before the implementation of each layer:

| Run | Result |
|---|---|
| hooks `--test a2a` | 46 passed, 6 failed: no rows, no ID |
| hooks `--test mcp_guard` | 52 passed, 9 failed: no rows, no ID |
| mcp `--test probe_tools --test tasks --test tools` | 9/1, 14/1 and 38/6 passed/failed: no parent, no end rows |
| gateway `--test render`, `render_a2a`, `render_mcp` | 32/1, 11/4 and 16/3 |
| the five new e2e tests, against the image built 2026-12-24 without this change | 0 passed, 5 failed |

Four of the e2e failures were `0 of 1 calls recorded`, or no `agent.call_ended`.
The fifth, `a_step_up_beyond_the_cap_is_recorded`, failed on a mistake of mine:
it expected the event to name the server, which it has not done since Task 5.
I took that assertion out. The event itself was already there before this task;
what the test adds is the call's record beside it.

Not test-first, or not shown to fail:

- The store's tests were written after the store's code. They have no RED run.
- These say that something is absent, so they passed before the code too:
  `an_id_without_the_charge_secret_writes_no_end_row`,
  `a_card_fetch_leaves_no_record_and_no_request_id` (hooks),
  `nothing_but_a_tool_call_leaves_a_call_record`,
  `a_tool_call_whose_id_isnt_known_gives_its_agent_requests_no_parent`.
- `an_agents_tool_call_names_its_grant_and_the_tools_definition` was written
  after the code.

GREEN, on a fresh stack built from this code:

| Suite | Result |
|---|---|
| e2e `mcp` | 36 passed |
| e2e `a2a`, first run | 20 passed, 1 failed |
| e2e `a2a`, after correcting the test | 21 passed |
| e2e `audit` | 3 passed |

The failure was in the new `an_agent_call_by_route_and_by_tool_is_one_record_each`.
It expected `a2a_method` to be `SendMessage` on both agent records. The agent
tool sends `SendStreamingMessage` to an agent whose card offers streaming, so
the record was right and the test was wrong. The test now expects
`SendMessage` by route and `SendStreamingMessage` by tool. In the same edit I
made it check that the tool call's user agent and trace ID are on both rows.
Only `a2a` ran again, on the same stack, since only test code had changed.

## Checks

All in WSL2, after the last edit unless said otherwise.

| Check | Result |
|---|---|
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test` for `sekisho-core`, `-store`, `-testkit`, `-hooks`, `-gateway`, `-mcp`, `-server` | 1343 passed, **1 failed**, 1 ignored (the scale test) |
| `validate.sh` on the config the running stack had rendered (558,092 bytes) | valid; run before the e2e test was corrected, on the same build |
| "failed to evaluate" in the gateway's log | 0 after the first e2e pass, and 0 after the second `a2a` run |
| `Cargo.lock` | unchanged |
| CR characters in the changed files | none |

The failure is `git_mode_applies_the_repository` in `sekisho-server`, at
`tests/git_mode.rs:155`. The test waits for the environment and then reads the
sync report, which was not stored yet. `CLAUDE.local.md` lists this race as a
known flaky test, and this change touches nothing in `sekisho-server`. I ran
its suite alone once afterwards: 10 passed. I did not fix it.

Not run: the tests of the crates this change doesn't touch, other than
`sekisho-server`; the e2e suites other than `mcp`, `a2a` and `audit`; the
ignored gateway scale test. So the time the new route metadata adds at scale
is not measured.

The e2e stack is down, with its volumes. The rendered config, which held test
secrets, is deleted.

## Files changed

43 tracked files (3,295 lines added, 193 removed) and three new ones:

- New: `crates/sekisho-store/migrations/0028_tool_call_parent.sql`,
  `crates/sekisho-store/src/audit/calls.rs`, `crates/sekisho-hooks/src/calls.rs`.
- `crates/sekisho-core/src/lib.rs`.
- `crates/sekisho-store`: `src/lib.rs`, `src/tool_grants.rs`,
  `src/audit/{mod,writer}.rs`, `tests/{audit,tool_grants}.rs`.
- `crates/sekisho-testkit/src/audit.rs`.
- `crates/sekisho-hooks`: `src/{a2a,a2a_guard,authz,cache,extproc,lib,mcp_guard,ratelimit}.rs`,
  `tests/{a2a,mcp_guard}.rs`.
- `crates/sekisho-mcp`: `src/{lib,probe,services,tasks,tools}.rs`,
  `tests/{probe_tools,tasks,tools}.rs`.
- `crates/sekisho-gateway`: `src/render/{a2a,mcp,mod}.rs`,
  `tests/{render,render_a2a,render_mcp}.rs`, `tests/golden/basic.yaml`.
- `crates/sekisho-e2e`: `src/lib.rs`, `tests/{a2a,mcp}.rs`.
- `README.md` and `docs/{README,a2a-agents,agents,audit,gateway,mcp}.md`.

The working tree also has edits that aren't mine: the plan, `progress.md`,
`CLAUDE.local.md`, `global-constraints.md` and `task-7-brief.md`.

## Existing tests changed

- hooks `a_call_to_a_quarantined_server_is_recorded_and_left_to_the_gateway`
  compares two answers. Each now carries an ID of its own, so the test checks
  that both have one and compares the rest.
- mcp `tests/tools.rs`: `records()` leaves out `agent.call_ended`. Four tests
  count refusals and now also saw end rows. The end rows have tests of their
  own.
- gateway render tests and `golden/basic.yaml`: the 17th header, `caller`'s
  default, the ID and the attributes.

## Choices the brief didn't settle

1. **`agent_tool_grants.id`** is new. `tool_calls.grant_id` is a `uuid`, and a
   grant had only its agent, entry and tool. A tool asked for again keeps its ID.
2. **What counts as refused by the gateway.** agentgateway answers a tool its
   rules leave out with 400, or 500 on the old protocol, and nothing says who
   refused. The guard asks Sekisho's cache whether the caller reaches the tool.
   If not, the record has no server status, and `tool_not_granted` is recorded.
3. **A tool the environment itself leaves out** is `tool_not_granted` too.
4. **A server the environment doesn't have** is not named, nor is the tool:
   both are the client's words. A quarantined server is named.
5. **A result Sekisho replaced or couldn't read** (a request to open a web
   page, for one) is `unknown`. A server's JSON-RPC error counts either way.
6. **An agent's JSON-RPC error inside a 200** isn't told apart: the end row
   says status 200 and `success`.
7. **The end is started before the guard may refuse the stream**, so a call cut
   at once still gets its end row.
8. **An MCP row's time is when the call ended**, with its duration.
9. **Refusals on the MCP and A2A routes now carry the request ID**, so the
   refusal and the call's record can be put together.
10. **`tool_probe.failed`** holds one word, never the server's text. The reason
    in full stays a warning in the server's log.

## Known gaps

- The agent requests a tool call makes have the coding tool `unknown`: the
  public MCP route takes `x-sekisho-tool` off, so `services.rs` can't read it.
  Their user agent and trace ID are kept, and the parent's row has the tool.
- On those rows, a person acting as an agent has the credential `session`, not
  `delegated`, as on Task 5's quarantine record: `sekisho-mcp` isn't told the
  token's ID.
- In the moment before the guard's cache has learnt of a change that the
  gateway already has, a tool the gateway refuses is recorded as a failure with
  the server's status, and not as refused.
- A probe that fails writes one event each time, every 10 minutes by default,
  for as long as the server is broken. They are not collapsed.

## Files the orchestrator keeps

- The plan's Task 7 checkboxes, its as-built notes, the ledger and the state in
  `CLAUDE.local.md`.
- "Left by Task 4" (the `caller` error) and "Left by Task 5" (the refused tool)
  are closed. "Left by Task 2" (`extproc.sekisho_request` on the public MCP and
  A2A call guards) is done.
- The design's section 9.11 could note choices 1 to 6.
- `.claude/skills/working-with-agentgateway/SKILL.md` could say that a CEL
  `null` in a header `set` removes the header.

## Fix round 1 (2026-12-25)

Code: `crates/sekisho-hooks/src/mcp_guard.rs` and one lookup in `cache.rs`
(`mcp_signed_in_to`). What a client is answered hasn't changed, only the
record. The gateway's words are named constants (`STREAM_FAILED`,
`NO_DIRECT_REQUESTS`, `SEND_FAILED`, `NO_TOKEN`, `NO_SESSION`) with a comment
to check them on a version bump. Source below is agentgateway `ac3c24da`,
`crates/agentgateway/src/`.

### Important 1: a broken stream

In a 2xx, -32603 with exactly `upstream stream failed` is no answer: `unknown`,
no `jsonrpc_code`, `upstream_status` 200.

**Added:** the same for `gateway cannot route direct server-to-client requests;
return an input_required result instead`. The gateway writes it into a 200
stream, on the newer protocol only, when a server sends the client a request
(`reject_direct_request`). It isn't the server's answer either.

### Important 2 (A): `failed to send message`

500, -32603 and these words: `unknown`, no `upstream_status`, no
`jsonrpc_code`. What the source says:

- It is `mcp::Error::SendError`, the fallback of `handle_error`
  (`mcp/session.rs`): always HTTP 500 in JSON, the same on both protocols.
- It comes from: a connection that is refused or breaks, a name that doesn't
  resolve, a timeout (300 s); and a server's **2xx** that can't be used (another
  content type, JSON that doesn't parse, or 202/204 to a call). On the older
  protocol also from a server the gateway's config doesn't have.
- **A server's own HTTP error can't come out as this message.** A status
  outside 2xx is `ClientError::Status`, passed on with its status, headers and
  body. The one exception is a server that is itself behind an agentgateway and
  answers 500 with these words. It is recorded `unknown`, which is true of that
  call too.
- Where Sekisho knows the gateway refused the call (no such server, a tool the
  caller isn't granted, a quarantine), the same answer stays `failure` with
  the code, as before.
- `service unavailable` (`Error::Unavailable`) comes only from requests to
  every server, never from a `tools/call`.

### Important 2 (B): no token for the server

`failure`, `error_type` the status, no `upstream_status`. The gateway sends
fixed words in `text/plain` with no charset: `invalid request` (400) and
`backend authentication failed` (500, 502). The guard answers at the headers and
never reads that body, so the signal is all of: the status, a content type of
exactly `text/plain`, a `content-length` equal to those words' length, and a
server that people sign in to (only for those does the config have an
exchange).

The absence of other headers was considered and doesn't work: the answer
crosses the private route over HTTP, which adds `date` and `content-length`.

Left ambiguous, and in the code comment and `docs/audit.md`: a server people
sign in to whose own error has that status, that bare type and that length.

**Added:** the gateway's `404 session not found`, known the same way, has no
server status either. For a 404 the sign-in says nothing, so any server's own
404 of that form and length (17) is mistaken for it.

### Small ones

1. An error without a numeric code, or that isn't an object, is `failure`:
   `error_type` is the status from 400, else `_OTHER` (OpenTelemetry's value for
   the rest). `"error": null` beside a result is still a success.
2. `docs/audit.md`: the grant is recorded for an agent's own key and for a
   person acting as the agent.
3. Verified: at `c6ecb24`, `SEKISHO_HEADERS` in `render/mod.rs` has 16 names
   without `x-sekisho-request`, and `own_target` doesn't remove it either.
   `services.rs` takes any one value of 32 lowercase hex digits. The upgrade
   paragraph says so.
4. `docs/audit.md`: the tool's name is kept as the client wrote it, at most 256
   characters, without control characters.
5. **The finding is wrong as stated.** agentgateway passes on no event IDs:
   `event_id: None` in `mcp/handler.rs:2204` is what every event is sent with
   (`mcp/session.rs:1255`), and it reads no `Last-Event-ID`. So a client has no
   ID to resume a call with. What holds is in the docs: a call stays `unknown`
   even if its result reaches the client later on another stream.

`docs/audit.md` (outcome table, "The server's status", upgrade paragraph) and
"What is recorded" in `docs/mcp.md` are corrected. `docs/gateway.md` needed
nothing more.

**Still a gap, now in the docs:** for a moment after a change to what a caller
may use, the gateway may refuse a call that Sekisho's cache still counts as
allowed, or the reverse, and the server's status is then wrong.

### Tests: before and after

All in WSL2. "Before" is the guard as first reviewed.

| Test | Before | After |
|---|---|---|
| hooks `the_gateways_error_in_a_broken_stream_is_not_the_servers` | `failure`, `-32603` | passes |
| hooks `a_call_the_gateway_got_no_answer_to_is_unknown` | `failure`, `-32603` | passes |
| hooks `a_failed_exchange_records_no_server_status` | `upstream_status` 400 | passes |
| hooks `a_session_the_gateway_lost_records_no_server_status` | `upstream_status` 404 | passes |
| hooks `an_error_without_a_numeric_code_is_no_success` | `success` | passes |
| hooks `a_servers_own_internal_error_stays_the_servers` | passed: a guard against going too far | passes |
| hooks `a_servers_own_plain_text_error_keeps_its_status` | passed: the same | passes |
| e2e `a_tool_call_whose_server_breaks_off_is_unknown` | `failure`, `-32603` | passes |
| e2e `a_tool_call_to_a_server_that_is_down_is_unknown` | `failure`, `upstream_status` 500 | passes |
| e2e `an_expired_token_with_no_refresh_token_…` (assertions added) | `upstream_status` 400 | passes |

The fixture of the exchange test was wrong at first: a second sync didn't make
the server one that people sign in to. The world is now built with the sign-in.
Its failing run was repeated after that, with the new header check switched off
in the WSL copy.

New in the testkit: the mock MCP mode `breaks-off` (one event, then a broken
connection). Both e2e tests call on both protocols.

### Commands and results

| Command | Result |
|---|---|
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo test --locked -p sekisho-hooks -p sekisho-testkit` | 468 passed, 0 failed |
| e2e `mcp`, once, fresh stack built from this code | 38 passed |
| e2e `audit`, once, the same stack | 3 passed |
| "failed to evaluate" in the gateway's log | 0 |
| `docker compose -f e2e/docker-compose.yml down -v` | done |

Before the fix, the three e2e tests were run alone on a stack built from the
old guard: 3 failed as in the table. That stack was taken down too.

### Not verified

- e2e `a2a` wasn't run again: the A2A code is unchanged, but its `ask_<agent>`
  calls pass the changed MCP guard.
- Live, a token failure was seen as 400 only. 500 and 502, the direct-request
  message and the gateway's 404 were tested with the guard alone.
- The upgrade case (small 3) was read in the source, not run.

## Fix round 2 (2026-12-25)

Docs and one code comment. No behaviour changed. `rustfmt --check` on
`mcp_guard.rs` is clean; no clippy or test was run since the comment.

### What changed

- `docs/audit.md`, "The server's status": says that what Sekisho can't tell
  apart is recorded as the server's, and calls the list the known cases. New
  first case: a request that isn't well-formed MCP, with the examples below.
- `docs/audit.md`, outcome table: the gateway's own HTTP error has a third
  reason, a request that isn't well-formed MCP.
- `docs/audit.md`, request ID: never one a client sent, with a pointer to the
  upgrade case, where a client's ID can become a parent.
- `docs/audit.md`, tool name: also kept for a quarantined server and for
  Sekisho's own tools.
- `docs/mcp.md`, "What is recorded": no server status where the server is down
  or there was no token; the gateway's status where the request isn't
  well-formed.
- `mcp_guard.rs`, the constants' comment: they need
  `AGENTGATEWAY_UNSAFE_EXPOSE_ERROR_DETAILS` off, and what happens otherwise.

### Checked in the source

agentgateway `ac3c24da`, `crates/agentgateway/src/`:

| Request | Answer | Where |
|---|---|---|
| wrong `Accept` | 406, text | `mcp/streamablehttp.rs`, start of `handle_post`; status in `proxy/mod.rs` `http_status` |
| wrong `Content-Type` | 415, text | the same, before the body is read |
| a body that isn't an MCP message, or a `tools/call` without an ID | 400, text | the same; `validate_client_message` in `mcp/mod.rs` |
| older client, no session header | 400, text (`MissingSessionHeader`) | the same, end of the session check |
| 2026-07-28, `mcp-method` or `mcp-name` missing or not matching the body | 400, JSON-RPC -32020 | `validate_standard_headers`; code in `mcp/mod.rs` `jsonrpc_error_body` |
| protocol version in the header and in the body differ | 400, JSON-RPC -32020 | `validate_request_protocol` |
| 2026-07-28 in the body, no protocol header | 400, text (`InvalidProtocolVersion`, no JSON-RPC code) | the same |

One detail differs from the finding: a missing protocol header has no JSON-RPC
code, so its record's kind of error is `400`.

Our guard: the public route sends it the whole request body whatever the
content type (`render/mcp.rs`, `requestBodyMode: buffered`), and `request_body`
parses it without looking at the content type. So a call refused with 415 or
406 is parsed and gets a record. `refused_by_gateway` looks at 400 and 500 only,
and leaves the status as the server's where the caller may use the tool. A 400
in text is also answered by Sekisho with 200, so there the record has client
200 and server 400.

`AGENTGATEWAY_UNSAFE_EXPOSE_ERROR_DETAILS` (`proxy/mod.rs:171`; read at
`proxy/mod.rs:442` and `mcp/mod.rs:262`): with exactly `true`, clients get the
error's full text. `SendError` becomes `failed to send message: <cause>` and
`BackendAuthenticationFailed` `backend authentication failed: <cause>`.
`invalid request`, `session not found` and the two stream errors
(`mcp/handler.rs:2196`, `:2230`) stay the same. Sekisho sets it nowhere.
