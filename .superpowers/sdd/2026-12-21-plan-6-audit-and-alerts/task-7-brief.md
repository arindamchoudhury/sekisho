### Task 7: MCP tool calls and agent calls (D106, D262, D365, D372, D373)

**Left by Task 5:** a tool call that a key's limits or a grant refuse is
refused by agentgateway's rules and leaves no refusal record. This task's
guard records each `tools/call`: there, record `access.refused`
`tool_not_granted` too (D359), and take the line out of `docs/audit.md`'s
unrecorded list.

**Left by Task 4:** agentgateway logs an `error` for every A2A call whose
hook answer has no `x-sekisho-caller` (the `caller` metadata has no
default). Candidate: `default(response.headers["x-sekisho-caller"], null)`;
check that the agent is then sent no header at all.

**Left by Task 2:** the request ID `extproc.sekisho_request` exists only
where an ext_proc guard sets it, and today only the model route's does.
The MCP inner hop has no guard and no ID; the A2A card route has none
(a direct response). The MCP record is written by the **public** hop's
guard, the only place that sees the server's real status (401 shows in its
response phase). That guard and the A2A call guard must be taught to set
`sekisho_request`. The inner hop and the card route write nothing.

**The A2A request ID (D372, decided 2026-12-25):**
- `admit` makes the ID (32 random hex digits, without a replica's prefix,
  which only charging reads), writes the call's record with it and returns
  it in `Admitted`. The agent tools' path (`sekisho-mcp` `tools.rs`,
  `Via::post`) calls `admit` itself and writes its own end row.
- By route, `extAuthz` answers with it in a header that the route's
  `metadata` maps to `extauthz.request`; it isn't sent to the agent. The
  route's `extProc.requestAttributes` hands it, with the charge secret, to
  the guard, which checks the secret as the model route does, repeats the
  ID as `extproc.sekisho_request` (so Task 16's trace attribute works
  unchanged) and writes `agent.call_ended` when its stream ends, however
  it ends: no status if the agent never answered.
- Without an ID (a gateway on an older config) or the secret, the guard
  writes no end row and logs a warning.
- Proved on 2026-12-25 on the pinned gateway, with stand-in hooks and a
  mock agent: `requestAttributes` sees `extauthz.request` on an A2A route.
  In 60 of 60 calls (both A2A versions, plain and streamed, up to 20 at
  once, each with a forged `x-sekisho-request`) the guard got the hook's
  own ID and the secret, and the trace carried the ID it repeated; the
  agent received neither. A hook that sends no ID gives `""` through
  `default(extauthz.request, "")`. A refused call opens no guard stream.
  With the agent down (503) the guard gets the request headers only, then
  its stream ends. The attributes come with the first message alone, so
  the guard must keep them. Not tried: Sekisho's real hooks, and writing
  the row.

**The MCP request ID and record (D373, decided 2026-12-25):**
- The guard makes the ID on the request headers of the public MCP route
  and returns it as `extproc.sekisho_request` (`request_metadata`). It
  writes one row for a `tools/call`, once, when its stream ends, however
  it ends. No complete answer means `unknown`, whatever `client_status`
  says, and is decided before `mcp_outcome` is asked: on 2025-11-25 a
  client that left had already been sent a 200, on 2026-07-28 there was
  no status yet. A complete answer is the call's JSON-RPC result or
  error, or a server's refusal by HTTP status (400 or more), which needs
  no JSON-RPC body: a plain 401 stays a failure, `error_type` `401`
  (D262).
- The public route's transformation sets `x-sekisho-request` from
  `extproc.sekisho_request`. `own_target` sets it again from the request
  and every other target removes it. It goes into `SEKISHO_HEADERS`, so
  the other routes remove a client's copy, and into the MCP public
  route's exceptions there: agentgateway removes after it sets.
- Sekisho's own server (`services.rs`) reads it for `tools/call` only,
  takes exactly one value of 32 hex digits (else no parent), and carries
  it in `Call` to `Via::post`, so every agent request of the call,
  `agent_result`'s too, stores it as `parent_request_id`. `tasks/get` and
  `tasks/cancel` pass none.
- Migration `0028` adds `tool_calls.parent_request_id text NULL`: 0026 has
  only `request_id` and `trace_id`.
- The card route neither asks for `caller` nor for a request ID: its hook
  sends neither (see "Left by Task 4").
- Tried on 2026-12-25 with throwaway patches, the real guard, renderer
  and own server, and mock agents: the ID reached the agent request in 37
  of 37 calls, 20 of them at once; two requests of one call (a broken
  stream, then a resubscribe) had one ID, also for 12 calls at once;
  `agent_result`'s four polls had its own ID; no forged value got
  through; no other server or agent received the header; each guarded
  request ended once in the guard. Not tried: writing the row, and a
  replica killed mid-call.

**Files:**
- Modify: `crates/sekisho-store/src/audit/mod.rs` (`ToolCall` and its
  insert into 0026's `tool_calls`), the new migration
  `0028_tool_call_parent.sql` (D373), `crates/sekisho-gateway/src/render/{mod,mcp}.rs`
  and `crates/sekisho-mcp/src/services.rs` (`x-sekisho-request`, D373),
  `crates/sekisho-hooks/src/mcp_guard.rs`
  (`response_headers`, `response_body`: the guard Task 2 found sees the
  server's status writes the record), `crates/sekisho-hooks/src/a2a.rs`
  (`admit`, `a2a.rs:130`, writes the agent call once; the `a2a.call` log
  line at 199 stays), `crates/sekisho-hooks/src/{authz,extproc,a2a_guard}.rs`
  and `crates/sekisho-gateway/src/render/a2a.rs` (the request ID, D372),
  `crates/sekisho-mcp/src/{tools,probe}.rs` (the end
  of Sekisho's own client calls; `tool_probe.failed` becomes an event)
- Test: `crates/sekisho-hooks/tests/{mcp_guard,a2a}.rs`, e2e `mcp`, `a2a`
- Docs: `docs/audit.md` (MCP and agent calls; the status is the
  server's; `unknown`; the parent; a replica killed mid-call leaves no MCP
  record), `docs/mcp.md`, `docs/a2a-agents.md` (calls are recorded, an
  agent call once whether by route or tool)

**Interfaces:**
- Produces, in `sekisho_store::audit`: `struct ToolCall { kind:
  CallKind, request_id: Option<String>, parent_request_id:
  Option<String>, trace_id: Option<String>, occurred_at, actor: Actor,
  credential: Option<Credential>, environment: EnvRef, entry: Target,
  method: String, tool_name: Option<String>, client_status: Option<u16>,
  upstream_status: Option<u16>, jsonrpc_code: Option<i64>, tool_error:
  bool, outcome: Outcome, error_type: Option<String>, duration_ms:
  Option<u32>, a2a_task_id: Option<String>, grant_id: Option<Uuid>,
  definition_sha256: Option<[u8; 32]>, tool: ToolInfo, user_agent:
  Option<String> }`; `enum CallKind { Mcp, Agent }`; `fn
  mcp_outcome(upstream_status: Option<u16>, jsonrpc_code: Option<i64>,
  tool_error: bool) -> (Outcome, Option<String>)` (OTel's MCP rule:
  `error.type` the JSON-RPC code, else the HTTP status when ≥ 400, else
  `tool_error`), asked only for a call that got a complete answer (D373).
- MCP: each `tools/call` is recorded (with plan 5b's grant and definition
  digest when an agent called); `initialize`, lists and pings are not.
  A2A: one record per `message/send`, `message/stream` and `tasks/*`
  call.
- An agent call is written **only** by `admit` (D106). Rows are
  append-only, so when the call ends after it was written, its status is
  a second row, `agent.call_ended`, with the same request ID.

- [ ] **Step 1: Write the failing tests:**
  `a_servers_401_inside_a_200_is_recorded_as_the_servers` (D262:
  `client_status` 200, `upstream_status` 401, outcome failure,
  `error_type` `401`); `a_tool_error_is_tool_error`;
  `a_jsonrpc_error_wins`; `one_record_per_tool_call_across_the_two_hops`
  (D309); `an_agent_call_by_route_and_by_tool_is_one_record_each`;
  `an_agent_calls_end_row_has_its_request_id` (by route and by tool; D372);
  `an_agent_that_never_answers_leaves_an_end_row_without_a_status`;
  `an_id_without_the_charge_secret_writes_no_end_row`;
  `a_clients_own_request_id_is_never_used` (A2A and MCP);
  `a_tool_call_without_a_complete_answer_is_unknown_whatever_its_status`
  (the client leaves mid-call, on both MCP protocols; D373);
  `every_agent_request_of_a_tool_call_names_it_as_parent` (a broken stream
  and `agent_result`);
  `an_agent_call_for_a_task_poll_or_cancel_has_no_parent`;
  `only_sekishos_own_server_gets_the_request_header`;
  `a_card_fetch_leaves_no_record_and_no_gateway_error`;
  `a_step_up_beyond_the_cap_is_recorded` (Task 5's event, end to end);
  no row holds a tool argument or result (a marker string sent as an
  argument is found nowhere).
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the tests and e2e `mcp` and `a2a` once. PASS.
- [ ] **Step 5: Docs** as listed. Ask, then commit `feat(audit): MCP tool
  calls with the server's status, agent calls once (D365)`.

---

