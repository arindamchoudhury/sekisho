# Plan 5b research: keys narrower than their environment, and agents that start read-only

Date: 2026-12-14. Read-only research for plan 5b: design 9.5 (keys narrower
than their environment; D155, D256, D258) and D306 (a new agent's keys reach
only tools annotated `readOnlyHint: true`; others are granted one at a time;
annotation changes after a grant never widen it).

Sources read, at these commits:

- agentgateway `v1.8.1` (`b22a72a0`), read with `git show v1.8.1:<path>`;
  the fork tag `sekisho-v1.8.1-1` does not touch the MCP authorization code.
  hyper 1.12.0 and h2 0.4.20 from `Cargo.lock`, read from the cargo registry.
- ACH `56d1965` (fetched and fast-forwarded from `e829b96`, 2026-12-14).
- Obot `d8f648939` (fetched 2026-12-14, already current).
- MCP specification 2025-11-25 (`server/tools`, `schema`) and 2026-07-28
  (`server/tools`); rmcp 3.9.0 (`model/tool.rs`).
- Sekisho at `6665edc`.

## 1. Recommendation

**Keep agentgateway's `mcpAuthorization` as the enforcer (9.5 as written),
with one static `require` rule per inner MCP route, fed by a per-request
header that extAuthz writes.** Sekisho's own probes record each tool's
annotations; Sekisho computes each caller's reachable tools; agentgateway
refuses the rest, in both `tools/list` and `tools/call`.

Why this shape:

- The rule text is the same for every environment. Config size and render
  time do not grow with keys, agents or grants (the 3,000-environment
  change time, 4.9–7.2 s, is already over its 5 s target).
- `require` rules must all match, and they combine with the existing
  `allow` rules (the environment's allow-lists, D258), so the result is
  exactly the intersection 9.5 asks for. An evaluation error is `false`,
  so every failure refuses.
- Names are checked after agentgateway has unmuxed them
  (`<target>_<tool>` split once, by the gateway), so there is no parser
  difference between Sekisho and the gateway.
- `tools/list` is filtered per tool by the same rule, so a limited caller
  never sees a tool it cannot call (`mcp/handler.rs` 860–908).

### 1.1 Who reaches what

For a target `s` (a catalog entry, by `entry_id`, never by target name, D257):

- session (a person signed in): `Env(s)`, unchanged; 9.5 says sessions are
  never narrowed.
- person key: `Env(s) ∩ KeyTools(s)`.
- agent key: `Env(s) ∩ KeyTools(s) ∩ (ReadOnly(s) ∪ Granted(agent, s))`.

`Env(s)` is today's allow-list (`EnvServer.tools`, `None` = every tool).
`KeyTools(s)`: `NULL` = no limit, `[]` = nothing. Both ACH and Obot shipped
bugs where an empty list meant "everything" (section 2.6); Sekisho stores
"no limit" as `NULL` and never reads an empty list as all.

A key's server list also narrows `x-sekisho-mcp` (the hook already writes
only the targets a caller may use), so D256's `condition: listed(target)`
skips servers the key does not list, and a target whose effective set is
empty is dropped.

### 1.2 The header

The hook adds `x-sekisho-mcp-tools` to its `AllowMcp` answer. It is always
present on an allowed answer, wrapped in commas:

- `,*,` for sessions and for keys with no tool limit and no agent rule;
- otherwise a list of `<target>/*` (the whole target) and
  `<target>/<tool>` tokens, for example
  `,github/get_issue,github/list_issues,docs/*,`;
- `,,` when nothing beyond `sekisho` is reachable.

Tool names in tokens must match `^[A-Za-z0-9_.-]{1,128}$` (the MCP
specification's SHOULD; it also forbids commas and `/` in the name part).
A tool whose name does not match can be reached only through `<target>/*`
or by sessions; a key edit or grant that names one is refused with a clear
message. Target names are Sekisho's own (`[a-z0-9-]`), so they cannot
contain the separators.

Wiring, next to `x-sekisho-mcp` in `render/mcp.rs`:

- public route: metadata `tools: default(response.headers["x-sekisho-mcp-tools"], "")`,
  transformation `set` to the inner route; add it to the public route's
  `removed` list so a client copy is dropped first (and a failed `set`
  removes the header anyway: `http/mod.rs` 144–175);
- `own_target` and every `target()` `requestHeaderModifier.remove` gain it,
  so no upstream sees it (the same treatment as `SERVERS`).

Size: about 30 bytes a token. 25 tools ≈ 0.75 KB; 500 tools ≈ 15 KB; the
1,100-tool deployment in the Hacker News notes ≈ 33 KB. Spike row 23 passed
64 KiB of text (≈ 87 KiB base64) through the same extAuthz → metadata →
inner route path. The hard ceiling on the HTTP/1 hop is hyper's 417,792-byte
read buffer and 100 headers (section 2.3). **Recommend a 64 KiB cap**,
checked when a key, grant or allow-list changes and refused there with a
message naming the cap; the hook never truncates (a truncated list would
silently narrow, or with a bug, widen).

### 1.3 The rendered rule

One `require` rule, the same on every inner route (`H` stands for
`request.headers["x-sekisho-mcp-tools"]`; written out in the render):

```cel
(has(mcp.tool) && mcp.tool.target == "sekisho")
|| (has(mcp.prompt) && mcp.prompt.target == "sekisho")
|| (has(mcp.resource) && mcp.resource.target == "sekisho")
|| (has(mcp.task) && mcp.task.target == "sekisho")
|| H.contains(",*,")
|| (has(mcp.tool) && (
      H.contains("," + mcp.tool.target + "/*,")
   || (mcp.tool.name.matches("^[A-Za-z0-9_.-]{1,128}$")
       && H.contains("," + mcp.tool.target + "/" + mcp.tool.name + ","))))
|| (has(mcp.prompt) && H.contains("," + mcp.prompt.target + "/*,"))
|| (has(mcp.resource) && H.contains("," + mcp.resource.target + "/*,"))
|| (has(mcp.task) && H.contains("," + mcp.task.target + "/*,"))
```

In `mcpAuthorization` it sits beside today's `allow` rules:
`rules: [{require: <above>}, <today's allow rules>]` (the render's
`rules()` in `render/mcp.rs` 227–249 returns plain strings today, which
are `allow`; it needs the `{allow:}`/`{require:}` form, `http/authorization.rs`
130–140).

Notes:

- If the hook's answer lacks the header, the public route's metadata
  default makes it `""`, so only `sekisho` passes. If the header is somehow
  absent on the inner route, reading it is an error: the `sekisho` clauses
  come first and do not read `H`, so `sekisho` still works and every other
  target is refused (error → `false`). Write `H` as
  `default(request.headers["x-sekisho-mcp-tools"], "")` if the fork's `||`
  does not absorb errors; test both cases (section 4).
- A tool-limited target serves tools only: prompts, resources and tasks
  need `<target>/*`. That matches D258 ("a server with a tool allow-list
  serves those tools and no prompts, resources or tasks"). It also blocks
  task-augmented `tools/call` polling (`tasks/get`, `tasks/result`) on a
  limited remote target; see risk R5.
- `sekisho` is exempt here because Sekisho's own MCP server applies the
  same scope itself (section 1.6).
- No CEL budget limit exists in the fork's interpreter beyond parse depth
  48 (`cel` parser `max_recursion_depth`); this rule nests about 6 deep.
  `tools/list` evaluates it once per tool: N `contains` over L bytes, about
  1,100 × 33 KB ≈ 36 MB scanned in the worst case, a few milliseconds, and
  only for limited callers on large lists.

### 1.4 Where read-only comes from

**Sekisho's own probes, not live traffic.** Extend `sekisho-mcp`'s probe
and connection check:

- `probe.rs` `exchange` already sends `tools/list` (223–282) and drops the
  result. Keep it: follow `nextCursor` up to a bound (for example 50 pages
  or 4 MiB, the same `MOST_READ` limit mcp_guard uses), and store each tool.
- `check.rs` today checks a `sign_in: None` server only when it keeps
  instructions (47–95). Check every `sign_in: None` server on the same
  10-minute claim.
- Agents cannot sign in through Dex or connect accounts (9.14, 2737), so in
  release 1 an agent key reaches only `sign_in: None` servers and `sekisho`.
  An anonymous probe with the entry's fixed headers sees exactly what an
  agent sees. (The 2026-07-28 specification allows the tool list to vary
  by the authorization presented; it is the same authorization here.)
- For OAuth and personal-header servers, names come from the owners'
  connection checks and are only used for person-key tool lists, where no
  annotation matters.

Rejected sources: watching agents' own `tools/list` answers in mcp_guard
(it sees the list after filtering and muxing, on the hot path; usable only
as an extra feed that can narrow, never widen); trusting the client
(option D, never).

**Rule:** a tool is read-only when `readOnlyHint == true` and
`destructiveHint != true`. Unknown, unseen or missing annotations mean not
read-only (the specification's defaults: `readOnlyHint` false,
`destructiveHint` true).

**Ratchet**, keyed by `(entry_id, tool name)`, surviving URL changes: once
seen not read-only, a tool stays not read-only until an admin clears it
by hand; a tool listed twice is read-only only if every copy is. This is
what makes "annotation changes never widen a grant" true for tools that
were never granted (section 3, finding 2).

### 1.5 Data model

```sql
-- what Sekisho has seen
create table mcp_tools (
  entry_id      uuid not null references catalog_entries(id) on delete cascade,
  name          text not null,
  read_only     boolean not null,      -- the ratchet
  annotations   jsonb not null,        -- last seen, for the UI and audit
  first_seen    timestamptz not null,
  last_seen     timestamptz not null,
  changed_at    timestamptz not null,  -- last change of read_only
  primary key (entry_id, name)
);

-- grants belong to the agent, not to a key (keys rotate every <= 90 days)
create table agent_tool_grants (
  id                     uuid primary key,
  agent_id               uuid not null references agents(id) on delete cascade,
  entry_id               uuid not null references catalog_entries(id) on delete cascade,
  tool                   text not null check (tool ~ '^[A-Za-z0-9_.-]{1,128}$'),
  state                  text not null check (state in ('pending','active','refused','revoked')),
  requested_by           uuid not null,
  requested_at           timestamptz not null,
  annotations_at_request jsonb,          -- snapshot for the UI and audit
  read_only_at_request   boolean not null,
  approved_by            uuid,           -- the entry owner (section 3, finding 1)
  approved_at            timestamptz,
  revoked_by             uuid,
  revoked_at             timestamptz,
  unique (agent_id, entry_id, tool) where state in ('pending','active')
);

-- key limits (9.5)
alter table env_keys add column models  text[];   -- NULL = no limit
alter table env_keys add column entries uuid[];   -- MCP and A2A entries; NULL = no limit
-- entries whose tools the key limits; an entry not here = no tool limit;
-- an entry here with no env_key_tools rows = no tools (never "all")
alter table env_keys add column tools_limited uuid[];
create table env_key_tools (
  key_id   uuid not null references env_keys(id) on delete cascade,
  entry_id uuid not null,
  tool     text not null check (tool ~ '^[A-Za-z0-9_.-]{1,128}$'),
  primary key (key_id, entry_id, tool)
);
```

The cache (`sekisho-hooks/src/cache.rs`) adds to `CachedKey`: `models`,
`entries`, tool limits, and the agent id; and a per-entry read-only set and
the agents' active grants. New change kinds: `key_limits`, `agent_grants`,
`mcp_tools`. The probe notifies only when a tool is new or a `read_only`
flips, so routine checks cause no reloads. Effective sets are computed in
the hook at request time from these (a few set intersections per request).

### 1.6 The other doors

- **Models.** After the environment lookup in `model_refusal`
  (`authz.rs` 224–242), refuse a model outside `key.models`. Recommended
  answer: 404 `model_not_found`, message "this key may not use model X"
  (it tells the holder why without saying whether the model exists
  elsewhere, which docs/gateway.md promises for 404s). Delivery
  (`sekisho use`) must write only the key's models, and an environment
  default model outside the key's list must not become the tool's default.
- **A2A routes.** `decide_a2a` (`authz.rs` 413–504) must obey `entries`
  and the agent rule, or a key limited away from an agent can still call
  it directly. Outside the list: the route's existing 404 "no such agent".
- **Sekisho's own MCP server.** `tools.rs` `list` (265–330) and dispatch
  (343–360) must apply the same scope: `ask_<agent>` only for A2A entries
  the caller may reach, `agent_result` only for its own tasks. Annotate
  Sekisho's own tools: `connect` and `agent_result` `readOnlyHint: true`;
  `ask_*` `readOnlyHint: false`, `openWorldHint: true`.
- **`sekisho use --as <agent>`** (9.14, plan 5b) must mint or use the
  agent's key so the agent rule applies; it must never fall back to the
  person's session.

## 2. Evidence

### 2.1 What agentgateway's authorization can see

- `mcp/rbac.rs` 53–63: `McpAuthorizationSet::validate` builds `MCPInfo`
  from a `ResourceType` and the method name; `ResourceType` is
  Tool/Prompt/Resource/Task (72–81); `ResourceId` is `{target, name}`
  (110–117).
- `mcp/mod.rs` 544–558 `MCPTool {target, name, arguments, result, error}`;
  `From<&ResourceType>` (930–957) fills only `target` and `name`.
  `MCPView` with `params`/`result` exists only for guardrails (641–656).
  **The authorization CEL cannot see annotations, title or schema.**
- `mcp/handler.rs` 860–908 `merge_tools`: each tool is checked with
  `validate(Tool(server_name, t.name), TOOLS_LIST, cel)` before renaming;
  the merged answer has ttl 0 and `CacheScope::Private` (903–904). Prompts
  1038+, resources 1137+ the same way.
- `mcp/session.rs` 670–695: `tools/call` resolves the name, then authorizes
  `Tool(service, unmuxed tool)` with `TOOLS_CALL`; prompts 248, resources
  275. A refusal is shown as "unknown resource" (`mod.rs` 258–261), JSON-RPC
  -32602 (spike row 14: hidden in the list, refused on call, never reaches
  upstream).
- `http/authorization.rs` 254–274: any `deny` true → refuse; every
  `require` must be true; then any `allow` true → allow; if allow rules
  exist and none matched → refuse. 130–140: `Deny` is "not recommended
  because expression failures fail to deny". 358–364 `all_requires_match`.
  `cel/types.rs` 816–830: `eval_bool` maps errors to `false`.
- `cel` (fork) parser `max_recursion_depth` 48 (`parser.rs` 121);
  `matches` registered (`context.rs` 111); no runtime cost budget found.

### 2.2 Guardrails and ext_mcp

- `mcp/guardrails/mod.rs` 1–10: single-target methods see unmuxed names;
  the fan-out `*/list` response hook runs once on the merged, muxed result.
  Remote processor 190–203, `failureMode` default `FailClosed` (236–242).
  `client.rs` 27–33: gRPC ext_mcp, 10 s default timeout; check_request and
  check_response can pass, mutate or error.
- `guardrails/expression.rs` 52–92: CEL over `mcp.params`/`mcp.result`;
  evaluation errors fail closed as -32603. Upstream's own test (~245)
  filters a `tools/list` result by name with `r.tools.filter(...)`, so a
  list could be filtered by annotations in CEL, but the `tools/call`
  request phase cannot see annotations. Not enough on its own.
- **Fallback (option E) if the header budget ever runs out:** a Remote
  guardrail (ext_mcp) where Sekisho decides `tools/call` and filters
  `tools/list` itself, with no header size limit and unmuxed names on
  calls. Costs a gRPC hop per MCP message and a new hook. ext_proc
  enforcement (mcp_guard) is rejected: it parses `<target>_<tool>` itself
  (`read_call`, split at the first `_`) and would differ from the gateway
  on names containing `_`.

### 2.3 Header limits

- hyper 1.12.0 `proto/h1/io.rs` 23: `DEFAULT_MAX_BUFFER_SIZE` =
  8192 + 4096 × 100 = 417,792 bytes; `proto/h1/role.rs` 31:
  `DEFAULT_MAX_HEADERS` = 100. HTTP/2: `proto/h2/server.rs` 40 and
  `client.rs` 52, `max_header_list_size` 16 KiB by default.
- agentgateway `proxy/gateway.rs` 1808–1862: sets `max_headers` only when
  `http1_max_headers` is configured; never sets `max_buf_size`;
  `http2_max_header_size` optional.
- Spike rows 21 and 23 (`.private/research/spike-mcp.md`): extAuthz
  `maxRequestBytes` ≈ 2,090,111 bytes accepted, 2,100,111 → 413; 64 KiB of
  instructions text passed through the extAuthz → metadata → inner route
  path. That hop is HTTP/1 today; if it ever became HTTP/2, the 16 KiB
  default would bind (risk R3).
- `http/transformation_cel.rs` 252–262: add, then set, then remove.
  `http/mod.rs` 144–175: a `set` whose expression fails removes the header
  ("so a failed execution cannot mean the user can set arbitrary headers").

### 2.4 Sekisho today

- `render/mcp.rs`: consts 24–30 (`SUBJECT`, `SERVERS` = `x-sekisho-mcp`,
  `INSTRUCTIONS`, `OWN` = `sekisho`, kinds); public route 127–199 (removed
  headers, metadata, set 190–194); `listed()` 210–216; `rules()` 227–249
  (`sekisho` unconditional; a server with tools → `listed && allow(tool) &&
  mcp.tool.name in [...]`; without → all kinds); inner route 251–282;
  `own_target` 284–293; `target()` removes 306, condition 351.
- `sekisho-hooks/src/authz.rs`: `Decision::AllowMcp` 106–149;
  `model_refusal` 224–242; `decide_mcp` 268–363 (targets from
  `cache.mcp_targets`, 345); `decide_a2a` 413–504; `into_response` 693–711
  writes `x-sekisho-subject`, `x-sekisho-mcp`, base64 instructions.
- `cache.rs`: `CachedKey` 29–41 (no limits today); `usable_servers` 300–331;
  `mcp_targets` 336–341; reload on change kinds 101–113, 30 s safety net.
- `sekisho-store/src/mcp/servers.rs` 23–36: `EnvServer.tools: Option<Vec<String>>`.
- `sekisho-mcp/src/probe.rs` 223–282: one `tools/list`, result discarded,
  no cursor. `check.rs` 47–95 (which servers are checked), 119–145 (fixed
  headers), 167–200 (`check_one`).
- `sekisho-mcp/src/tools.rs` 265–330, 343–360: own tools, no annotations.

### 2.5 What the MCP specification says about annotations

- 2025-11-25 `server/tools`: clients MUST consider tool annotations
  untrusted unless they come from trusted servers. Names SHOULD be 1–128
  characters of `[A-Za-z0-9_.-]`, SHOULD NOT contain commas, SHOULD be
  unique within a server. `tools/list` is paginated (`nextCursor`);
  `notifications/tools/list_changed` exists.
- 2025-11-25 `schema` `ToolAnnotations`: all properties are hints; "Clients
  should never make tool use decisions based on ToolAnnotations received
  from untrusted servers." Defaults: `readOnlyHint` false,
  `destructiveHint` true (meaningful only when `readOnlyHint` is false),
  `idempotentHint` false, `openWorldHint` true.
- 2026-07-28 `server/tools`: the same warning and name rules; the tool set
  MUST NOT vary per connection but MAY vary by the authorization on the
  request; `ttlMs`/`cacheScope`; a deterministic order SHOULD be kept.
- rmcp 3.9.0 `model/tool.rs` 17–40, 54–91: `Tool.annotations:
  Option<ToolAnnotations>`; its doc repeats the warning.

So D306 trusts the catalog entry's server: that trust is the admin's choice
to add the entry, plus the owner's approval for anything not read-only.
Read-only by annotation is a default, not a security boundary; the
boundary is that nothing the server says can widen access after a grant,
and that unseen or ambiguous tools are not read-only. The docs should say
so plainly.

### 2.6 ACH and Obot

- **ACH** (`56d1965`): no use of tool annotations anywhere. Built on
  LiteLLM. `references/litellm-permission-model.md` §5 (50–62): an empty
  models or agents list means everything (fail-open); it needs sentinels
  such as `no-default-models`. §12 (335–355): `mcp_tool_permissions` reads
  as narrowing but also grants (widened the server set): an incident.
  Per-server `allowed_tools` (`internal/litellm/types.go` 222–225); no
  per-key tool limits found.
- **Obot** (`d8f648939`): no annotations (`MCPServerTool {ID, Name,
  Description, Params, Credentials, Enabled, Unsupported}`,
  `apiclient/types/mcpserver.go` 538). Agent API keys are limited to vMCP
  ids or `*` (`apiclient/types/agentidentity.go` 59–60, 74–75). vMCP
  profiles per subject, `AllowedTools` nil = all, `[]` = none
  (`apiclient/types/vmcp.go` 118–127; `pkg/vmcp/profiles.go` 74–135).
  Enforcement renders per-instance tool overrides (`pkg/mcp/vmcp.go`
  256–261; `restrictComponentTools` 490–503: "An empty intersection must
  disable tools explicitly: no overrides means unrestricted"). Fix
  `bba2f2801` (#3175): nil and empty `allowedTools` both meant all tools.

Where Sekisho differs: limits only narrow (never grant); `NULL` and `[]`
are distinct in the schema and tested; enforcement is in the gateway on
unmuxed names rather than rendered per caller; and read-only defaults for
agents, which neither has.

## 3. Where D306 and 9.5 cannot be built exactly as written

Each needs the owner's decision (rule 6); our proposals are the smallest
change.

1. **The owner-approval condition is always true.** D306: granting a
   non-read-only or `destructiveHint: true` tool needs the entry owner's
   approval. A read-only tool needs no grant, and `destructiveHint` only
   matters when `readOnlyHint` is false, so every grant is of a
   non-read-only tool and always needs the owner. Proposal: say "every
   grant needs the entry owner's approval".
2. **"Annotation changes never widen" needs the ratchet.** A grant snapshot
   protects granted tools, but an ungranted (or pending) tool that flips to
   `readOnlyHint: true` would join the default set and widen access. The
   ratchet (1.4) closes it. Decide too: **R1**, a new tool first seen
   read-only joins the default; or **R2**, only tools seen read-only when
   the agent was created (or at a grant review) do. R1 is what D306 says
   literally; R2 is stricter (a server can add a "read-only" tool that
   writes). We lean R1 plus an event in the audit log and the UI.
3. **A2A entries are not MCP tools.** D306 says "MCP tools", but agents are
   reachable as `ask_*` on `sekisho` and on A2A routes. Proposal: an A2A
   entry counts as one non-read-only tool, so a new agent reaches no other
   agent until granted (and 9.14 2737 already says agents can't hold access
   to other agents; this keeps the two consistent).
4. **Tasks on limited targets.** D258 refuses tasks on a server with a tool
   allow-list; a limited key or an agent then can't poll task-augmented
   calls on that server. Proposal: keep D258's rule (simplest, and
   long calls go through Sekisho's own tasks, D319); revisit if a server
   needs it.
5. **Error shapes.** 9.5 does not say what a refused model, server or tool
   looks like. Proposal: model 404 `model_not_found` "this key may not use
   model X"; A2A 404 "no such agent"; MCP -32602 "unknown resource" from
   the gateway (optionally rewritten by mcp_guard into a tool error that
   names the limit).

## 4. Risks and tests

Risks:

- **R1 Lying servers.** A server marks a writing tool read-only. Accepted
  by D306's trust in catalog entries; mitigated by the ratchet, the owner's
  approval for everything else and the audit log. Say it in the docs.
- **R2 Pagination and churn.** Unbounded `tools/list` paging; a tool that
  disappears and comes back. Bound the probe; keep rows (`last_seen`) and
  never reset the ratchet on disappearance.
- **R3 Header budget.** Over 64 KiB → refuse at edit time; ext_mcp (2.2) is
  the way out. If the inner hop moves to HTTP/2, 16 KiB binds: test the
  inner hop's protocol in e2e.
- **R4 Names outside the safe set.** Reachable only via `<target>/*`;
  list such tools in the UI so admins know.
- **R5 Tasks** (section 3, item 4).
- **R6 Stale cache.** A revoke must reach the hook quickly: notify on
  `agent_grants` and `key_limits`; the 30 s safety net remains.
- **R7 Agent bypass via `sekisho`'s own tools or A2A routes** if 1.6 is
  missed: covered by tests below.

Tests to write:

- render: the `require` rule text; each inner route has it plus today's
  `allow` rules; the header is in the public route's removed list, the
  transformation's set, `own_target`'s and every target's remove list.
- hook unit: header composition for a session (`,*,`), a key without
  limits (`,*,`), a key with a server list, a key with a tool list, an
  agent key (read-only ∪ grants ∩ key ∩ env), an empty result (`,,`),
  unsafe names skipped, targets dropped from `x-sekisho-mcp` when empty;
  `NULL` vs `[]` for models, entries and tools.
- store: the grant state machine; the unique pending/active index; the
  ratchet (read-only → not narrows at once; not → read-only does not
  widen; a duplicate name is read-only only if all copies are; a URL
  change keeps the rows).
- probe: pagination with a bound; annotations stored; notify only on flips.
- e2e (WSL2): a limited key's `tools/list` hides tools and `tools/call` on
  a hidden one returns -32602 and never reaches the upstream; a client-sent
  `x-sekisho-mcp-tools` is stripped; a missing header leaves only
  `sekisho`; the header never reaches the upstream; a new agent sees only
  read-only tools, then a granted one, then not after revoke; an
  annotation flip after a grant does not widen; a limited key cannot call
  an A2A agent outside its list on either route nor see its `ask_*` tool;
  a model outside the key's list gets 404 `model_not_found`; a 60 KiB
  header works and an edit past 64 KiB is refused.
