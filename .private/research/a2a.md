# A2A: the protocol, agentgateway, coding tools and other gateways

Research for design section 9.8 and plan 5, done on **2026-11-12**. Nothing
here is decided. Proposals are marked as such and need the user's call before
they go into the design.

Every factual claim was checked against a source on 2026-11-12; section 7
says how. Claims that rest on inference or weak evidence say so where they
appear, marked **(inferred)** or **(weak)**. Nothing here is from memory alone.

Sources, read at these commits (read-only clones in the session scratchpad):
A2A spec `a2aproject/A2A` `d18aa92` (2026-11-11); `a2aproject/a2a-cli`
`68149c8`; `a2aproject/a2a-rs` `5a25b04`; agentgateway tag `v1.7.0`
(`26f5aeb`); Gemini CLI `aeb6c04`; Qwen Code `323bf2a`; Codex `c0cc9fc`;
OpenCode `df7911a`; Kilo `cf41438`; Pi `3c9a86b`; `github/copilot-cli`
changelog to 1.0.109; Claude Code changelog to 2.1.322 and docs index; ACH
`3f876ec`, and `78cffa6` (a local clone) for its A2A path in section 5;
Obot `ab9b95f`;
LiteLLM `1677c22`, and tag v1.109.1 (`6c4ead4`) for its agent headers, task
methods, push handling, served card, pricing and agent tags; `@a2a-js/sdk`
0.3.11 from npm;
Kong's Gateway changelog and `ai-a2a-proxy` plugin page; crates.io; plus the
GitHub issues and releases named below.

A follow-up the same day read ach-agent `dc53b1f` and the A2A Python SDK
`2ba8e7b` (section 5), ACH issue #51 and PR #54 on GitHub, and, for section
4.1: Qwen Code `0a291d0`, Codex `ce30310`, OpenCode `33aefad` (now
`anomalyco/opencode`), Kilo `54de37a`, Pi `2443c68` (now
`earendil-works/pi`), the MCP TypeScript SDK 1.32.2, and Claude Code's MCP
docs page. For section 4.2 it also read the MCP spec at tags `2025-11-25`
and `2026-07-28` (`5f5440b`), `modelcontextprotocol/ext-tasks` v0.2.3
(`cc9aaac`), agentgateway v1.7.0 and `main` (`e7cac5d`), and the MCP SDKs
for TypeScript, Python, Go and Rust (`rmcp` 3.9.0).

## 1. What this means for Sekisho

Design 9.8 says one line: A2A agents are catalog entries with an endpoint, and
each environment that lists one gets a route with the same access checks. The
research says that line is not enough, for five reasons:

1. **No coding tool Sekisho targets can use a bare A2A route except Gemini
   CLI.** Claude Code, Codex, Copilot CLI, OpenCode, Kilo CLI and Pi have no
   A2A client at all (section 4). ACH and the A2A project both close the gap
   with something in front of the route: ACH turns each agent into an MCP
   server, and the A2A project ships a CLI plus a skill.
2. **agentgateway's A2A support is thin.** It rewrites the URLs in the agent
   card and logs the JSON-RPC method. It doesn't change the card's sign-in
   schemes, it leaves signatures that its own rewrite has broken, it doesn't
   recognise the REST or gRPC bindings, and its policies can't see the
   method (section 3).
3. **An agent can only keep users' tasks apart if it knows who is calling.**
   The spec makes the agent scope `ListTasks` and `GetTask` to the caller
   (13.1). If Sekisho sends every user's calls with one shared backend
   credential, the agent sees one caller, and `ListTasks` shows everyone's
   tasks **(inferred** from 13.1; not tested against an agent**)**.
   ackstorm's own agent shows this in its code: it signs no caller in, so
   its task store files every caller under the same empty owner (section
   5). LiteLLM always sends the agent the caller's user and team ids,
   unsigned. ACH can
   add a signed token naming the caller, but LiteLLM passes it on only to
   agents set up to forward it (section 5).
4. **A2A calls carry no token usage.** The agent's own model spend happens
   outside Sekisho unless it calls models through Sekisho. LiteLLM charges a
   price per call or per token per agent.
5. **Versions differ in the field.** A2A v1.0 broke v0.3's wire format. Gemini
   CLI's client speaks v0.3 (it reads v1.0 cards, but sends v0.3 method
   names and no `A2A-Version` header), while Qwen Code serves v1.0.
   agentgateway passes both through without translating; LiteLLM translates.

## 2. The protocol today

- **Versions.** v1.0.0 on 2026-03-12, v1.0.1 in May 2026. v1.0 broke v0.3:
  no `kind` discriminator, the extended card flag moved, enum spelling,
  push-notification config shapes, OAuth implicit and password flows removed
  (device code and PKCE added). JSON-RPC method names changed too (v0.3
  `message/send`, v1.0 `SendMessage`). Clients send `A2A-Version: 1.0` as a
  header (or query parameter); an empty value means 0.3, and an agent that
  doesn't serve the asked version must answer `VersionNotSupportedError`
  (spec 3.6).
- **Three bindings, none required.** JSON-RPC (`POST` with a `method`),
  HTTP+JSON/REST (`POST /message:send`, `POST /message:stream`,
  `GET /tasks/{id}`, `GET /tasks`, `POST /tasks/{id}:cancel`,
  `POST /tasks/{id}:subscribe`, push-config paths under
  `/tasks/{id}/pushNotificationConfigs`, `GET /extendedAgentCard`), and gRPC.
  Streaming is SSE (`text/event-stream`) on both HTTP bindings (spec 9.4.2,
  11.3). Media type `application/a2a+json`.
- **Agent card** at `/.well-known/agent-card.json` (versions before v0.3 used
  `/.well-known/agent.json`). It lists `supportedInterfaces` (binding, URL,
  version, optional `tenant`; v0.3 had one top-level `url`), skills,
  capabilities, extensions, and `securitySchemes` + `security`: API key,
  HTTP (bearer, basic), OAuth 2.0 (authorization code with PKCE, client
  credentials, device code), OpenID Connect, mTLS. Cards **may** be signed
  with JWS over the RFC 8785 canonical form minus `signatures` (8.4); clients
  **should** verify one signature. An authenticated **extended card** can
  show callers more skills (13.3).
- **Push notifications.** The client names a webhook URL, and the agent
  POSTs task updates straight to it, with credentials the client supplied
  (spec 6.6). The config can be set with its own method, or **inside
  `SendMessage` itself**: `configuration.taskPushNotificationConfig` in v1.0,
  `configuration.pushNotificationConfig` in v0.3. A gateway is on the
  callback's path only if the client names a URL on that gateway. The spec
  tells agents to refuse private and link-local addresses against SSRF
  (13.2).
- **Registries aren't standardised.** The spec names curated registries as a
  discovery method but defines no API for them.
- **Roadmap** (updated 2026-09-15): v1.1 refinements, bidirectional streaming,
  elicitation and multi-turn work, and the **A2A CLI for coding harnesses**
  (issue A2A#1929).
- **SDKs** in Python, Go, JS, Java, .NET and Rust, a TCK and an inspector.
- **The official CLI**, `a2aproject/a2a-cli` (Go, Apache-2.0, v0.4.0 on
  2026-11-04; Homebrew and winget). It speaks v1.0 over JSON-RPC, REST and
  gRPC. It ships an Agent Skill (`skills/a2a-cli/SKILL.md`) and a Claude Code
  plugin in the `a2aproject/agent-plugins` marketplace, so a coding tool can
  call agents through the shell. Credentials come from **credential helpers**
  using the Bazel credential-helper protocol (`<cmd> get`, stdin
  `{"uri": ...}`, stdout `{"headers": {...}, "expires": ...}`), scoped by
  host and configured in `~/.config/a2a-cli/config.yaml`. It refuses helpers
  named in a repo's local `.env`.
- **The Rust SDK**, `a2aproject/a2a-rs`: crates `a2a-lf` 0.4.2 (types) and
  `a2a-client-lf` 0.2.9 (client), both published 2026-10-16, so both pass
  the 14-day rule. JSON-RPC, REST, gRPC (tonic) and SSE. Its `reqwest` 0.13,
  `tonic` 0.14 and `prost` 0.14 match Sekisho's. But the client depends on
  `a2a-pb`, whose build script runs a prebuilt `protoc` from
  `protoc-bin-vendored` unless `PROTOC` is set; Sekisho compiles its protos
  with `protox` to avoid `protoc`. All pre-1.0.

## 3. agentgateway v1.7.0

What the `a2a: {}` backend policy does (`crates/agentgateway/src/a2a/mod.rs`):

- **Agent card:** on `GET .../.well-known/agent.json` or `agent-card.json`, it
  rewrites v1.0 `supportedInterfaces[].url` (or the v0.3 `url`) to point back
  through the gateway, taking route URL rewrites into account.
- **Calls:** on a JSON `POST` it reads the JSON-RPC `method`. On a JSON
  response it records the outcome, error code, result kind, task state and
  context id, for v0.3 and v1.0 shapes. These become access-log and trace
  fields (`a2a.method`, `a2a.task.state`, ...).

What it doesn't do:

- **Policies can't use the method.** The A2A step runs after backend
  `authorization` and `extAuthz` (`apply_backend_policies` in
  `proxy/httpproxy.rs`), and the method isn't a CEL variable. A rule like
  "this environment may not set push configs" has to parse the body itself.
  Sekisho's `extAuthz` hook can: agentgateway's `extAuthz` has
  `includeRequestBody` with a byte limit.
- **REST and gRPC bindings aren't classified.** A REST `POST /message:send`
  has no `method` field, so it's logged as `unknown`; `GET /tasks/...` isn't
  recognised; gRPC isn't JSON.
- **The card's `securitySchemes` pass through unchanged,** so clients see the
  backend's sign-in, not the gateway's.
- **Signatures pass through after the URL rewrite,** so a signed card fails
  verification at the client (agentgateway#2701 names this).
- **No version handling, no translation.** Streamed (SSE) answers aren't
  inspected: the response check reads JSON bodies only.
- **Known bug:** a card whose interface URL is already public gets its path
  doubled (agentgateway#3500). The fix, agentgateway#4329, merged on
  2026-11-06, after v1.7.0, and isn't in a release yet.

Open agentgateway issues that would help: #2701 (an A2A v1.0 proxy
conformance profile, including signed-card policy), #3587 (platform-served
agent cards), #3610 (A2A guardrails like MCP's), #3018 (card URL rewrite for
agents that don't serve the standard card path). #3504 (label selectors on
A2A backends) is for agentgateway's Kubernetes controller only, so it doesn't
affect Sekisho.

agentgateway's `directResponse` policy can answer a path with a static body
and headers, so Sekisho can serve an agent card itself instead of proxying the
agent's (#3587 does the same with an `ext_proc` today).

## 4. Which coding tools can call an A2A agent

| Tool | A2A client | Evidence |
|---|---|---|
| Claude Code | No **(weak)** | Closed source. No mention of A2A in its changelog (to 2.1.322) or its docs index (`code.claude.com/docs/llms.txt`) |
| Codex | No | No `a2a` word in its source |
| Gemini CLI | **Yes, v0.3** | "Remote subagents": `kind: remote` Markdown files in `.gemini/agents/` or `~/.gemini/agents/`, with `agent_card_url` or inline `agent_card_json`. `auth` types `apiKey`, `http` (bearer, basic), `google-credentials`, `oauth` (PKCE, endpoints found from the card); secrets can be `$ENV` or `!command`. On by default (`experimental.enableAgents`). REST, JSON-RPC and gRPC transports. Built on `@a2a-js/sdk` 0.3.11, which implements spec v0.3.0, uses v0.3 method names and sends no `A2A-Version`. Gemini CLI maps v1.0 cards' `supportedInterfaces` onto the SDK's v0.3 fields, so it can read a v1.0 card |
| OpenCode | No | No `a2a` word in its source |
| GitHub Copilot CLI | No **(weak)** | Closed source. No mention in its changelog (to 1.0.109, 2026-11-10) or README |
| Pi | No | No `a2a` word in its source (`badlogic/pi-mono`) |
| Qwen Code | Server only | Its daemon serves workspace agents as A2A v1.0 over JSON-RPC (`@a2a-js/sdk` 1.1.0). It imports only the SDK's server modules, and has no client code |
| Kilo CLI | No | No `a2a` word in its source (`Kilo-Org/kilocode`, which publishes `@kilocode/cli`) |

"Weak" means only the public changelog and docs could be searched, not the
program.

### 4.1 How long an MCP tool call may run

An MCP tool that relays to an agent waits until the agent answers. Each tool
caps that wait (streamable HTTP; defaults, all overridable per server):

| Tool | Limit on one call | Does progress extend it? | Progress shown? | Evidence |
|---|---|---|---|---|
| Claude Code **(weak)** | About 28 h (`MCP_TOOL_TIMEOUT`, or a per-server `timeout` in ms). Also an idle limit: 5 min with no response or progress over HTTP (`CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT`) | The idle limit, yes; the 28 h limit, no | To the user | Its MCP docs page and changelog |
| Codex | 300 s (`tool_timeout_sec`, seconds) | No | No, only logged | `codex-rs/codex-mcp/src/rmcp_client.rs:123`; `codex-rs/rmcp-client/src/logging_client_handler.rs:63-71` |
| Gemini CLI | 10 min (per-server `timeout`, ms) | No | To the user | `packages/core/src/tools/mcp-client.ts:99`, `1457-1476` |
| Qwen Code | 10 min (per-server `timeout`), plus an idle limit (`mcp.toolIdleTimeoutMs`) | The idle limit, yes; the 10 min limit, no | To the user | `packages/core/src/tools/mcp-tool.ts:729-745` |
| OpenCode | 12 h (`mcp.servers.<n>.timeout.execution`, ms); 10 min for attached servers | No | No: it asks for progress only to keep the stream open | `packages/core/src/mcp/client.ts:43-44`, `720-727` |
| Kilo CLI | 60 s, the MCP SDK's default (`mcp.<n>.timeout` or `experimental.mcp_timeout`, ms) | Yes, with no total cap | No | `packages/opencode/src/mcp/catalog.ts:61`; SDK 1.32 `DEFAULT_REQUEST_TIMEOUT_MSEC` |
| Pi | 60 s (per-server `timeout`, seconds); its own MCP client | Yes, with no total cap | To the user | `packages/mcp/src/client.ts:537-542`; `packages/coding-agent/src/extensions/mcp/runtime.ts:50` |
| Copilot CLI **(weak)** | `copilot mcp add --timeout` (ms); default not documented | Unknown | To the user | Its changelog (v0.0.389) |

So a relay tool must send progress at least once a minute, or Kilo CLI and
Pi end the call, and Claude Code ends it after 5 minutes. Even with
progress, a call can't last longer than 5 minutes in Codex or 10 in Gemini
CLI and Qwen Code unless the user raises the limit. A2A tasks can run longer
than that.

MCP tasks lift those limits for long work, but only Claude Code supports
them today (section 4.2).

### 4.2 MCP tasks: which clients support them

With MCP tasks, a server answers a long `tools/call` with a task, and the
client polls until the task ends. There are two incompatible forms:

- **2025-11-25, an experimental core utility** (SEP-1686). A tool declares
  `execution.taskSupport` (`forbidden`, `optional` or `required`). The
  client asks for a task per call with `params.task`, and the server
  returns a `CreateTaskResult`. The client polls `tasks/get` and fetches
  the answer with `tasks/result`, which blocks until the task ends. There
  are also `tasks/list`, `tasks/cancel` and an optional
  `notifications/tasks/status`.
- **2026-07-28, the official extension `io.modelcontextprotocol/tasks`**
  (SEP-2663, status Final). Revision 2026-07-28 was released that day, and
  MCP's extensions page lists the extension as "Beta, to Core". The client
  declares the extension; there's no per-tool flag, and the server decides
  call by call. It answers `tools/call` with `resultType: "task"`, a
  `taskId`, `status`, `ttlMs` and `pollIntervalMs`. The client polls
  `tasks/get`, which carries the final result or error once the task ends.
  `tasks/update` answers the task's input requests, and `tasks/cancel` is
  cooperative. There's no `tasks/result` or `tasks/list`. A server must not
  return a task to a client that didn't declare the extension.

| Tool | 2026-07-28 extension | 2025-11-25 form | Evidence |
|---|---|---|---|
| Claude Code **(weak)** | **Yes, public beta** (docs say v2.1.304+; the changelog's first entry is under 2.1.319). It moves the task to the background at once and tells the model when it ends. It polls `tasks/get` every `pollIntervalMs` (default 2 s, clamped to 250 ms–30 s), answers input requests with `tasks/update` in interactive sessions, and sends `tasks/cancel`. Not in subagents, `claude -p`, or the VS Code and desktop apps | Not mentioned | Its MCP docs page and changelog |
| Copilot CLI **(weak)** | Not mentioned. 1.0.81 shipped 2026-07-28 support, with no word on tasks | **Experimental** since 1.0.41 (2026-05-05), only for tools with `taskSupport: "required"`, and only in experimental mode **(inferred** from one changelog line**)** | Its changelog |
| Codex | No: on a 2026-07-28 connection, a `tools/call` answer other than a plain result or `input_required` is an error | No code found | `codex-rs/rmcp-client/src/request_input.rs:117-135` |
| Gemini CLI | No: it can't speak 2026-07-28 | No code found | Grep of `packages/core`; capabilities at `mcp-client.ts:1869-1885` |
| Qwen Code | No: it speaks 2026-07-28 only to stdio servers that opt in, and handles plain results only | No code found | `packages/core/src/tools/mcp-client.ts:477-492` |
| OpenCode | No: it speaks 2026-07-28, but handles plain results only | No code found | `packages/core/src/mcp/client.ts:356-364`, `711-730` |
| Kilo CLI | No | No: its `tasks: {}` capability is commented out, pointing at OpenCode issue #28567 | `packages/opencode/src/mcp/index.ts:56-66` |
| Pi | No: it speaks 2025-11-25 at most | No: it only parses `taskSupport` in tool lists | `packages/mcp/src/protocol/types.ts:4`, `72-74` |

"No code found" means a grep for the task methods, types and extension id
found nothing, not that a test showed it unsupported.

**Between the tool and Sekisho, agentgateway v1.7.0 already relays the
2026-07-28 extension** (PR #2745, merged 2026-07-29; v1.7.0 released
2026-10-27). It routes `tasks/get`, `tasks/update` and `tasks/cancel` to the
backend that owns the task, with an access check. When it multiplexes
several backends, it rewrites task ids to `<backend>+<id>` in task results
and status notifications. It advertises the extension only if a backend
does, and strips it for clients on older protocol versions. The 2025-11-25
form doesn't get through: `tasks/list` and `tasks/result` are refused as
unknown methods.

**SDKs for the server side.** `rmcp` implements the extension on both client
and server since 3.0.0-beta.1 (2026-07-23, #1020); 3.9.0 is current, and
agentgateway itself is built on `rmcp`. The TypeScript and Python v1.x SDKs
have only the experimental 2025-11-25 form. TypeScript v2 has only
deprecated wire types; Python v2 doesn't implement the extension yet
(its conformance suite lists it as an expected failure). The Go SDK has
neither form.

So today only Claude Code's terminal app would use MCP tasks for a long A2A
task. The relay tool can't rely on them: for the other seven tools it must
still work as a plain call, within their limits (section 4.1). The server
returns a task only to clients that declare the extension, so one tool can
serve both: a task for Claude Code, a plain call for everyone else.

## 5. How others do it

- **ACH** (its #51, released in v1.1.13 on 2026-11-11; read at `78cffa6`).
  ACH has no A2A code of its own apart from an MCP bridge: LiteLLM 1.108+
  holds the agents and proxies the calls. ACH adds access checks, a signed
  caller token, the MCP bridge and delivery.
  - **Registry.** Agents are registered in LiteLLM itself
    (`POST /v1/agents` with the card's fields). ACH never creates them; its
    console and admin API only list them.
  - **Grants.** An Environment lists agent names in `spec.runtime.a2aAgents`.
    The operator turns them into LiteLLM agent ids (`GET /v1/agents`) and
    writes them to the Environment's LiteLLM access group, so LiteLLM
    enforces the grant too. `agentGroups` grants by tag instead, but needs
    what ACH calls "the ackstorm patch". Stock LiteLLM v1.109.1 has an
    `agent_access_groups` column on agents, and its access check reads it,
    but `/v1/agents` drops the field on create and update and never returns
    it (LiteLLM's own test sets it with SQL). So on stock LiteLLM a tag
    grants nothing. The bug is LiteLLM issue #42766 (2026-09-23, filed by
    ACH's side **(inferred** from the reporter's name**)**). The fix,
    BerriAI/litellm#43200, is open and unreviewed (last updated 2026-10-13).
    No patched build is public, and ACH's own e2e runs stock LiteLLM.
  - **Plain route `/a2a/<agent>`,** a reverse proxy to LiteLLM. On each
    request the forwarder checks access. An environment key passes if the
    agent is in its environment's list. A personal key passes if some
    environment that lists the agent shares a team with the caller. The
    forwarder refuses LiteLLM per-request controls in the body (also inside
    the JSON-RPC `params`), strips client budget tags, stamps its own, and
    sends the caller's own LiteLLM key as `x-litellm-api-key`.
  - **Caller token.** With a `BackendIdentityPolicy` of kind `A2AAgent`, the
    forwarder puts an Ed25519 JWT in `Authorization`: 120 s, `aud:
    a2a:<agent>`, `sub`, `email`, `groups`, and `azp: ek:<env>` for agent
    keys, checked against `/.well-known/jwks.json`. **It reaches the agent
    only if the agent is registered in LiteLLM with `extra_headers:
    ["authorization"]`,** and neither a `static_headers` `Authorization` nor
    an Azure Entra sign-in for the hop replaces it. Otherwise LiteLLM drops
    it (see LiteLLM below). ACH documents that setting for MCP servers only.
    Its A2A e2e agent is registered without it and never checks the header,
    so the token's A2A path is untested.
  - **MCP face `/a2a/<agent>/mcp`** (`internal/forwarder/a2amcp`, about 170
    lines on the official Go MCP SDK and `a2a-go` v2). A stateless MCP
    server per agent with one tool, `send_message` (a message plus an
    optional `context_id`), relayed with `SendStreamingMessage`.
    - Its description is the card's description and skills. ACH decodes
      only those fields, because LiteLLM serves the card's `securitySchemes`
      in the v0.3 shape, which `a2a-go`'s v1.0 card type rejects. The card is
      fetched once per MCP request.
    - The tool calls the forwarder's own `/a2a/<agent>` on loopback with the
      caller's credential, saved before sign-in strips it. So access, the
      token, budget tags and body rules all run once, in the plain route.
    - `working` updates with text become MCP progress notifications.
      `completed` and `input-required` return the text with a
      `context_id: ...` line; `failed`, `canceled`, `rejected` and
      `auth-required` return a tool error.
    - Only text parts come back. Nothing polls or resubscribes, so if the
      stream drops, the answer is lost. ACH's forwarder notes give the
      reason: LiteLLM 1.108.1 forwards `GetTask` as v0.3 `tasks/get`, which
      v1.0 agents refuse.
  - **Delivery.** The hydrate manifest lists each agent at `/a2a/<agent>`.
    `ach-cli environment hydrate` writes it as an MCP server `a2a-<agent>`
    at that URL plus `/mcp` into Claude Code, Codex, Gemini CLI, OpenCode
    and Pi. Earlier `a2aAgents` config entries were dropped because "no
    tool read" them.
  - **Why, and how it was tested** (issue #51 and PR #54, both
    2026-11-11). The issue weighed one MCP server for all agents and
    rejected it: it would need its own catalog, tool names would clash, and
    one server would carry a long tool list. It also rejected registering
    each bridge in LiteLLM: one bridge per agent, and each grant kept twice.
    It left long tasks open (block with a timeout, or add a `get_task` tool)
    and put streaming out of scope. The PR streams anyway and has no
    `get_task`, citing LiteLLM's `tasks/get` problem. It had no review
    comments. Its tests are unit tests and the e2e run against the mock
    echo agent. Calling their production agent through the bridge is left
    unchecked, and no coding tool is mentioned as tried by hand.
- **ach-agent** (ackstorm's agent product, read at `dc53b1f`; paths under
  `runtime/src/ach_runtime/`):
  - **Serves A2A 1.0** over JSON-RPC and REST with streaming (`a2a-sdk`
    1.1+), at `/a2a/<channel>`. It also accepts the v0.3 names `tasks/get`
    and `tasks/cancel` (`enable_v0_3_compat=True` in `channels/a2a.py`),
    because LiteLLM forwards `GetTask` and `CancelTask` that way.
  - **Doesn't check ACH's caller token.** Each A2A channel checks one shared
    secret in a configured header (`channels/a2a.py:130-136`). Other request
    headers, minus `Authorization`, cookies and proxy credentials, reach its
    routing templates, so a channel can route by the unsigned
    `x-litellm-user-id`.
  - **Callers share one task scope.** Its task store (S3 when persistence
    is on, else in memory) filters `GetTask` and `ListTasks` by owner. But
    the owner comes from the SDK's default resolver, which reads the
    signed-in user's name, and ach-agent signs no one in. So the SDK's
    `UnauthenticatedUser` gives `''` for every caller **(inferred** from the
    code; not tested**)**.
  - **No push notifications:** no push config store, and the card offers
    streaming only.
  - **Model calls use the agent's own ACH credential** (a static `ek_`, or a
    token exchanged for its Kubernetes service account), not the caller's.
    Spend lands on the environment's team; the invoking user isn't passed
    along.
  - **Registration** asks only for the shared-secret header; nothing about
    LiteLLM's `extra_headers`.
- **LiteLLM** (the most complete): an agent registry with access groups;
  serves `/a2a/{agent_id}/.well-known/agent-card.json` by merging the
  upstream card with overrides so traffic and sign-in go through LiteLLM;
  serves A2A 0.3 or 1.0 per agent (the admin pins one) and normalises
  responses to it; prices calls per query or per token per agent; semantic
  agent search, also as an MCP tool. It forwards the invoking user and team
  to the agent, and when the agent calls back through LiteLLM with its own
  key and echoes them, LiteLLM narrows that key to what the invoking user may
  reach. Its **kill switch** is a webhook set per agent (method, URL, API
  key, basic or bearer auth, JSON body) that a proxy admin fires with
  `POST /v1/agents/{id}/kill_switch`; LiteLLM sends that one request and
  writes a `kill_switch_fired` audit row. What the webhook stops is up to
  the agent's owner. These details come from module docstrings and
  `kill_switch.py`; the rest of LiteLLM's A2A code wasn't read in full.
  - **Headers to the agent** (v1.109.1, `a2a_endpoints.py`). Client headers
    aren't copied wholesale. The agent gets the headers its `extra_headers`
    names, plus any `x-a2a-<agent>-<name>` header renamed to `<name>`, with
    the agent's `static_headers` winning a clash. Then come the caller's
    `X-LiteLLM-User-Id` and `X-LiteLLM-Team-Id` (the original user's, when
    an agent key acts for one) and a trace id. Last comes the hop's own
    credential: the agent's `api_key` as `Authorization: Bearer`, skipped
    when the headers above already carry `Authorization`, or an Azure Entra
    header, which always wins. Forwarded headers starting `x-litellm-` are
    dropped. Callers sign in with `x-litellm-api-key`, or with
    `Authorization: Bearer` when that header is absent.
  - **Agent tags.** Keys and teams can be granted agents by tag
    (`object_permission.agent_access_groups`), but the agent API can't set
    an agent's tags (see ACH above).
  - **Task methods** (v1.109.1). v1.0 names are turned into v0.3 names
    before forwarding, even for agents pinned to v1.0: `GetTask` →
    `tasks/get`, `ListTasks` → `tasks/list`, `CancelTask` →
    `tasks/cancel`, `SubscribeToTask` → `tasks/resubscribe`
    (`a2a_endpoints.py:108-120`). Params are lowered to v0.3, and answers
    raised back to the caller's version (`proxy/a2a/version_convert.py`).
    So a v1.0-only agent refuses them unless it also accepts v0.3 names, as
    ach-agent does. Only agent-level access is checked: task ids pass
    through, with no record of which caller made a task **(inferred** from
    the absence of any such code; not tested**)**.
  - **Push.** The push-config methods are proxied. `set` needs an `https`
    webhook that passes an SSRF check (`a2a_endpoints.py:180-190`). The card
    LiteLLM serves drops the `pushNotifications` capability ("proxy has no
    webhook plumbing yet", `proxy/a2a/agent_card.py:92`). A push config
    inside `message/send` wasn't traced.
  - **Served card.** Its `securitySchemes` is `{"LiteLLMKey": {"type":
    "http", "scheme": "bearer"}}` (`agent_card.py:75-81`), the v0.3 shape,
    and a card stored as v1.0 isn't converted. That's why ACH decodes only
    part of it.
  - **Pricing.** Per-agent `litellm_params`: `cost_per_query`, or
    `input_cost_per_token` and `output_cost_per_token`
    (`a2a_protocol/cost_calculator.py`). Tokens are estimated from the
    request and answer text, not reported by the agent. A stream is charged
    when it completes, and at zero if it fails. The charge goes to the
    calling key, user and team.
- **Still unknown; only ACH's developers can say:** see section 5.1.
- **Obot:** none. Its only A2A request was closed as not planned on
  2026-10-09, and it switches off the A2A gateway inside Bifrost, its LLM
  engine (obot#8421).
- **Bifrost** (Obot's engine) has an A2A gateway of its own (seen only through
  Obot's code).
- **Kong:** the `ai-a2a-proxy` plugin, added in Gateway 3.14.0.0 and
  available only with the **AI Gateway Enterprise** licence. It detects
  JSON-RPC and REST traffic, rewrites agent-card URLs (all
  `supportedInterfaces` since 3.14.0.10), streams SSE through unbuffered, and
  records method, binding, task state, task and context ids, latency and
  time to first byte for Konnect, Prometheus and OpenTelemetry. A2A v1.0
  wire format came in 3.14.0.16 and 3.16.0.1.

### 5.1 Questions for ACH's developers

Only what their code, issues and docs can't tell us: practice, intent and
plans. Ranked; under each, what the answer settles for Sekisho.

1. **Does the caller token reach agents in practice?** LiteLLM drops
   `Authorization` unless an agent is registered with `extra_headers:
   ["authorization"]`. Do your deployments register agents that way? Does
   any agent you know of verify the `BackendIdentityPolicy` token?
   ach-agent checks a shared secret and routes on the unsigned
   `x-litellm-user-id`: is that the pattern you recommend?
   *Settles:* signed caller identity in release 1 (design 9.8, open).
2. **Are ach-agent's tasks kept apart per caller?** Its task store gets the
   owner from the A2A SDK's default resolver. With no signed-in user that
   looks like `''` for every caller, while conversations are keyed per user
   through `sessionKey`. Can one user's `ListTasks` or `GetTask` reach
   another's tasks, or does something we missed prevent it?
   *Settles:* whether the "users see each other's tasks" risk is real
   (section 1, point 3; inferred, not tested).
3. **How long do your agents' tasks run, and do users hit the coding tools'
   call limits?** Codex ends a tool call at 5 minutes, Gemini CLI and Qwen
   Code at 10, and Pi after 60 seconds without progress, and hydrate sets
   no tool-call timeout. Have users seen calls cut off?
   *Settles:* how a plain call ends when an agent outlasts the client
   (D107; plan 5).
4. **Why streaming and no `get_task`, and did you consider MCP tasks?**
   Issue #51 left both open. Claude Code supports the 2026-07-28 tasks
   extension, and agentgateway relays it.
   *Settles:* D107's split between an MCP task for Claude Code and a plain
   call for the rest.
5. **Do models pick the right agent?** With many agents, each its own MCP
   server described from its card, do models choose well? Have card
   descriptions changed under you or misled a model? You fetch the card
   live rather than pin a reviewed copy: was that deliberate?
   *Settles:* tool names and descriptions on one endpoint (D105), and
   pinning cards at sync (proposal 1, plans 3 and 5).
6. **What do users run?** Agents per Environment, A2A versions and
   bindings, and whether anyone calls `/a2a/<name>` directly rather than
   through the MCP face.
   *Settles:* whether release 1 needs the plain A2A route and which
   bindings.
7. **Does anyone use push notifications** through LiteLLM, and do you plan
   to block them?
   *Settles:* push refused or allowed per agent (design 9.8, open).
8. **Do users want agents' model spend charged to the user who invoked
   them?** ach-agent's spend lands on its environment's team.
   *Settles:* the spend proposal (6) for plan 6.
9. **Smaller ones:** Do agents return file or data parts, and do you plan
   to keep them? Will you resubscribe after a dropped stream once LiteLLM
   sends v1.0 method names? Do you run the agent-tag patch
   (BerriAI/litellm#43200) in production? Did you try Gemini CLI's own
   remote-agent files?
   *Settles:* D108, D107's recovery, background, and D101.

Answered since the first list, so not asked: why one MCP server per agent
(issue #51); whether anything cancels a revoked caller's task (no
`CancelTask` in ACH); how LiteLLM handles `GetTask`, push and pricing (its
code).

## 6. Proposals for design 9.8 and plan 5

Each needs the user's decision before it goes into the design.

Taken into the design since (2026-11-12): proposal 2, decided as D100, with
its details as our calls D105–D108 (design 9.8, section 11, risk 14); and
proposal 3's Gemini CLI files, placed in release 2 (D101). Then:
proposal 1 as D163 (2026-11-17). On 2026-12-01, while writing plan 5:
proposal 5 as D247 (opt-in per agent), the push part of 4 as D248
(refused), and the rest of 4, 7 and 8 in D264–D269. Proposal 6 stays
with plan 6.

1. **Serve the agent card from Sekisho, not the agent.** At catalog sync,
   Sekisho fetches and pins the agent's card. The admin sees it with the
   update (as 9.9 already does for other entries). Sekisho serves it with
   `directResponse` at `/env/<name>/a2a/<agent>/.well-known/agent-card.json`,
   with Sekisho's interface URLs and Sekisho's own `securitySchemes`
   (bearer for environment keys, OAuth with Sekisho's authorization server),
   and without the agent's signatures. This avoids agentgateway's
   broken-signature and doubled-path problems, keeps discovery up when the
   agent is down, works for agents without a standard card path (#3018), and
   means descriptions that reach coding tools are the reviewed ones. Signing
   the served card with Sekisho's key can come later.
2. **Give every agent an MCP face, like ACH.** One tool per agent, like
   ACH's `send_message`, on the environment's existing MCP endpoint
   (`/env/<name>/mcp`), so
   all eight tools get A2A agents with no extra delivery work. Sekisho would
   need its own A2A client for this: agentgateway has no A2A-to-MCP bridge.
   Options are `a2a-client-lf` (section 2; fits our dependencies, but brings
   a vendored `protoc` binary into the build) or a small hand-written client
   for JSON-RPC and REST. Tool descriptions come from the pinned card.
   Two points from ACH's code for plan 5. On one endpoint every agent's tool
   needs a name of its own; ACH can call them all `send_message` only
   because each agent is a separate MCP server. And the tool should go
   through the same code as the plain route, as ACH's loopback call does,
   so access, identity and spend are checked once. ACH's gaps to avoid:
   non-text parts are dropped, and a dropped stream loses the answer.
   The tool also has to fit the coding tools' limits (section 4.1). It
   should send progress at least once a minute. For tasks that may outlast
   about 5 minutes (Codex's limit), it could return a task or conversation
   id and let the model fetch the answer with a second tool. For Claude
   Code, the only tool that supports it, it could answer with an MCP task
   instead, which agentgateway v1.7.0 already relays (section 4.2). The
   Rust SDK `rmcp` 3.x implements the server side. Sekisho's own A2A client isn't
   behind LiteLLM, so it can call v1.0 `GetTask` and resubscribe, and a
   dropped stream need not lose the answer.
3. **Also deliver natively where a tool supports it.** Write Gemini CLI
   remote-agent files (`~/.gemini/agents/sekisho-<env>.md`, auth `http`
   bearer with a `!sekisho ...` command that prints a token) in plan 4.
   Later, optionally, ship the official `a2a` CLI's skill with `sekisho` as
   its credential helper.
4. **Check methods in `extAuthz`.** Turn on `includeRequestBody` for A2A
   routes and classify the call (JSON-RPC `method`, or REST method and path).
   Refuse push notifications by default, both the config methods and a push
   config inside `SendMessage`, because the callback bypasses Sekisho and can
   be aimed at internal addresses. Refuse gRPC in release 1. An admin could
   allow push per agent. For comparison, LiteLLM proxies push configs but
   needs an `https` webhook that passes an SSRF check, and drops the push
   capability from the card it serves (section 5).
5. **Tell the agent who is calling.** Send a short-lived JWT signed by
   Sekisho naming the user, environment and key (like ACH's
   `BackendIdentityPolicy`), so agents can scope tasks per caller as the spec
   requires. `market-features.md` places "signed caller identity" in release
   3; A2A may need it in release 1. Without it, release 1 should at least
   refuse `ListTasks` for agents that share one backend credential. If it
   is built, an e2e test should show the token arriving at the agent: ACH's
   doesn't by default, because LiteLLM drops it on the way (section 5).
   ackstorm's own agent doesn't check the token, and puts every caller in
   one task scope (section 5).
6. **Spend.** Release 1 counts calls and records the agent's reported task
   states. Pricing per call (LiteLLM's model) can come with plan 6. Agents
   that call models through Sekisho with an environment key are already
   charged there; attributing that spend to the invoking user would need the
   identity in proposal 5 echoed back.
7. **Versions.** Record each agent's versions and bindings from its pinned
   card. The MCP face can speak whatever the agent speaks. Plain routes pass
   the client's version through. By the spec, an agent that doesn't serve
   v0.3 must refuse Gemini CLI's calls (empty `A2A-Version` means 0.3), so
   the UI should say which agents Gemini CLI can use **(inferred** from spec
   3.6 and the SDK; not tested**)**.
8. **Revocation and quarantine.** The `ext_proc` stream guard, put on A2A
   routes too, would cut SSE streams on revocation; the task keeps running at
   the agent (spec 3.5.2: a task outlives its streams). Sending `CancelTask`
   on revocation can come later. Quarantine removes both the route and the
   MCP tool.

Questions for the user: which delivery path (2, 3 or both) goes in release 1;
whether caller identity (5) moves into release 1; whether push notifications
are refused outright or allowed per agent.

## 7. How each claim was checked

All on 2026-11-12.

| Claim | How it was checked |
|---|---|
| A2A releases, v1.0's breaking changes, roadmap, SDK languages | GitHub releases and notes; `docs/roadmap.md`; the `a2aproject` org's repos |
| Versioning, bindings, REST paths, card, signing, extended card, push, registries | Read in `docs/specification.md` (3.5–3.6, 6.6, 8, 9.4.2, 11.3, 13) and `topics/agent-discovery.md`; push field names in `a2a.proto` and the 0.3.11 SDK's types |
| v0.3 and v1.0 method names | The 0.3.11 SDK's client code (`message/send`); v1.0 names in the spec |
| `a2a` CLI | README, `internal/README.md` (credential helpers), releases |
| a2a-rs crates | Its workspace `Cargo.toml`s and `a2a-pb/build.rs`; publish dates from the crates.io API |
| agentgateway behaviour | Read `a2a/mod.rs` in full, `apply_backend_policies` in `httpproxy.rs`; grep of `cel/` for the method (absent); `ext_authz.rs` body options; `DirectResponse` in `http/filters.rs` |
| agentgateway issues and #4329 | Read #3500, #2701, #3587, #3610, #3018, #3504; #4329's merge date from GitHub against the release list (latest is v1.7.0) |
| Gemini CLI | `docs/core/remote-agents.md`; `a2a-client-manager.ts` and `a2aUtils.ts`; `package.json`; the `@a2a-js/sdk` 0.3.11 tarball from npm (README says spec v0.3.0; no `A2A-Version` or `supportedInterfaces` in its code) |
| Codex, OpenCode, Kilo CLI, Pi | Shallow clones (files over 300 KB skipped), case-insensitive whole-word grep for `a2a` and `agent2agent`, and a grep for `agent-to-agent`: no hits |
| Claude Code, Copilot CLI **(weak)** | Closed source; grep of Claude Code's changelog and docs index, and Copilot CLI's changelog and README: no hits |
| Qwen Code | Its A2A design doc; grep of SDK imports (server modules only) and of client patterns (none) |
| ACH | `CHANGELOG.md`, `docs/user-guide/concepts.md`, `docs/developer-guide/architecture.md`, `internal/forwarder/a2amcp/a2amcp.go`. At `78cffa6` also: `internal/forwarder/server.go`, `proxy/handlers.go`, `proxy/proxy.go`, `proxy/bodytags.go`, `precheck/check.go`; `internal/litellm/agents.go` and `types.go`; the operator's agent resolution in `environment_controller.go`; the Environment and BackendIdentityPolicy types; hydrate's `handler.go`; `RuntimeMCPServers` in `internal/cli/adapter/adapter.go`; `docs/developer-guide/jwt-forwarder.md`; `references/services/forwarder.md`; `references/litellm-permission-model.md` §17; the A2A e2e test, the mock agent and its registration in `scripts/cluster.sh`; `git tag --contains` for the release |
| LiteLLM | Docstrings of `agent_card.py`, `a2a_routing.py`, `agent_caller.py`, `agent_search.py`, `cost_calculator.py`; `kill_switch.py` in full; the kill-switch endpoint in `endpoints.py` |
| LiteLLM headers to the agent, caller sign-in | At v1.109.1: `_caller_identity_headers`, `_forwarding_headers` and the header building in `proxy/agent_endpoints/a2a_endpoints.py`; `merge_agent_headers` in `interactions/agents/utils.py`; `resolve_a2a_hop_auth_header` in `llms/a2a/common_utils.py`; the key-header order in `proxy/auth/user_api_key_auth.py`. Read by a helper agent, and the key lines re-read by hand |
| Agent tags, the "ackstorm patch" | At v1.109.1: `LiteLLM_AgentsTable` in `schema.prisma`, `AgentConfig` and `AgentResponse` in `types/agents.py` (no `agent_access_groups`), the tag lookup in `agent_permission_handler.py`, the SQL in `tests/integration/authorization/test_agent_access.py`. Issue #42766 and PR #43200 via `gh`; no public `ackstorm/litellm` repo (`git ls-remote`) |
| ACH's token not reaching A2A agents by default | Follows from LiteLLM's header code above and ACH's e2e setup; not tested against a running stack |
| ACH's reasons and testing | Issue #51 and PR #54 on github.com, read with a summarising fetch, so the wording is paraphrased |
| ach-agent | Read by a helper agent at `dc53b1f`; the auth check, the v0.3 flag and the task store re-read by hand. The SDK's `resolve_user_scope` and `UnauthenticatedUser` read in `a2a-python` `2ba8e7b` (`src/a2a/server/owner_resolver.py`, `src/a2a/auth/user.py`, `src/a2a/server/routes/common.py:134-135`) |
| ach-agent's callers sharing one task owner **(inferred)** | Follows from that code; not tested against a running agent |
| LiteLLM task methods, push, served card, pricing | At v1.109.1, read by a helper agent; the method map, the push URL check, the card's capability note, `LITELLM_SECURITY_SCHEMES` and the pricing keys re-read by hand |
| MCP call limits (section 4.1) | Shallow clones at the commits in the header, read by helper agents; the cited default and progress lines re-read by hand. Kilo's 60 s is the TS SDK 1.32.2's `DEFAULT_REQUEST_TIMEOUT_MSEC` (Kilo pins 1.32.1) |
| Claude Code's and Copilot CLI's limits, Claude Code's MCP tasks **(weak)** | Claude Code's MCP docs page (its first 100,000 characters) and changelog; Copilot CLI's changelog |
| The two MCP task forms, their status | The spec repo at tags `2025-11-25` (`basic/utilities/tasks.mdx`) and `2026-07-28` (`5f5440b`, with its changelog); `modelcontextprotocol/ext-tasks` `specification/2026-07-28/tasks.md` (v0.2.3); SEP-2663's header; `docs/extensions/overview.mdx`. Read by a helper agent; the extension's method list, `resultType`, SEP status and stage re-read by hand |
| Each client's task support (section 4.2) | The clones at the commits in the header, grepped for the task methods, types and extension id; the cited lines re-read by hand. Claude Code and Copilot CLI from their docs and changelogs only **(weak)**; Copilot's form inferred from the `taskSupport` wording |
| agentgateway's task relay | v1.7.0 `crates/agentgateway/src/mcp/` (`mod.rs:84-90`, `handler.rs:204-240`, `session.rs:838-845`, tests at `mcp_tests.rs:1714`, `1774`), the same on `main`; PR #2745's merge date and v1.7.0's release date via `gh` |
| SDK task support | `rmcp`'s `CHANGELOG.md` (3.0.0-beta.1, #1020); the Python SDK's conformance expected-failures file; TypeScript v1.x `src/experimental/tasks/` and v2's migration notes; the Go SDK's `ROADMAP.md`. Read by a helper agent; the `rmcp` and Python lines re-read by hand |
| Obot, Bifrost | Obot's code, issue obot#5075 and PR obot#8421 (checked earlier the same day) |
| Kong | Kong's Gateway changelog and `ai-a2a-proxy` plugin page on developer.konghq.com |
| Users seeing each other's tasks through a shared credential **(inferred)** | Follows from spec 13.1; not tested against an agent |
| Gemini CLI refused by v1.0-only agents **(inferred)** | Follows from spec 3.6 and the SDK; not tested |
