# Plan 5: independent review of the plan, before execution (2026-12-06)

Reviewer: a fresh-context Opus agent, read-only, over
[plan 5](2026-12-01-plan-5-mcp-and-a2a.md) at `main` `6a6fc0f`. Read at:
agentgateway v1.8.0 `131238ca` and v1.8.1 `b22a72a0` (`origin/main`
`1511b6f9`), ACH `889ebdc` (fast-forwarded from `97dabcd`; the 3 new
commits are releases and OpenCode), Obot `ab950ea6e` (fast-forwarded from
`7424fe114`). api.github.com was unreachable from its shell: #4427's state,
the v1.8.1 image and rmcp 3.10's 2026-07-28 server support are unverified.

Checked by me after the report: C1, I1, I2, I3, I5 and minors 1 and 2
against the plan and agentgateway at the tag (evidence below). Minor 2 was
wrong (`Delivered` is `sekisho-store/src/environments.rs:210`) and is
dropped. **Status: all applied to the plan on 2026-12-06** at the owner's
"Yes, apply them": the four decisions as the owner's D288–D291 (as
recommended below), the fixes as our calls D292–D295, and every minor
except 2 (wrong) and 16 (no change needed). Minor 9 went to plan 8's row.

## Critical

**C1. The exchange isn't bound to the URL a gateway sends the token to.**
Plan lines 379, 1083–1084, 831–836, 1209–1214. The audience is
`urn:sekisho:mcp:<env>:<target>`, and the exchange answers from Sekisho's
current data, while agentgateway sends the token to the URL in *its*
config. A gateway with an old config (design 9.4 keeps the last config
indefinitely; D162 and #4427; the normal 5 s) whose `github` target still
points at U1 gets the token of a connection at U2 and sends it to U1. The
same happens when a target name passes to another entry (remove `foo@a`,
add `foo@b`). Breaks Global Constraints "No token that isn't for a server
is sent to it" (line 102) and D260. Verified: `OAuthTokenExchangeAuth` has
`resources` ("`resource` parameters with the target service URIs", v1.8.0
`schema/config.json:4432`).
Fix: render `resources: ["<server url>"]` and have the exchange require it
to equal the current `EnvServer.url` exactly (or a digest of entry ID and
URL in the audience); `invalid_target` on a mismatch; Task 9 tests for a
moved URL (also after connecting at the new one) and a reassigned target
name; a Review Focus item.

## Important

**I1. agentgateway drops the query from MCP target URLs.** Verified: v1.8.0
`crates/agentgateway/src/types/local.rs:2186-2205` keeps `uri.path()`
only. Task 2's mock modes are queries (lines 335–337, 370), so rows 1, 5
and 12 would fail for the wrong reason; Task 8 assumes queries survive
(lines 931–932). Fix: mock modes as path segments; refuse a remote MCP URL
with a query at check and apply (or prove the `{host, port, path}` form
keeps it); Task 11's URL rule (lines 1222–1224) to match; docs.

**I2. Fail-open settings switch off MCP and A2A guarantees.** Lines
108–110 cover only `extAuthz`. Verified: `render.rs:179` renders
`fail_open_extproc` as `failOpen`. With `ext_proc` failing open: D263's
session binding stops, an upstream 401/403 and `WWW-Authenticate` reach
the client (D262), `x-sekisho-mcp-server` leaks. With `extAuthz` failing
open, the A2A card's `directResponse` is served to anyone. Fix: MCP and
A2A routes always `extAuthz` `deny` and `extProc` `failClosed`, a render
test, `docs/gateway.md`; assert no `extAuthz` `cache` on these routes
(opt-in, `http/ext_authz.rs:203-209`) and `maxEntries: 0` on every
exchange (on by default, `http/auth/oauth/mod.rs:552-560`; the plan's
example already sets it).

**I3. A failed exchange reaches the client as a bare 400 or 502.**
Verified: a token-endpoint 4xx other than 401/403 → `InvalidRequest`
(`http/auth/oauth/transport.rs:40-58`, `:281-290`); 5xx, 401, 403 →
`CredentialProvider` → 502 (`proxy/mod.rs:520-523`). Task 9's
`invalid_grant` and 503 (lines 1090–1093) therefore give a raw error with
no JSON-RPC id, and Task 12's guard needs `x-sekisho-mcp-server`
(lines 1313–1314), which no upstream set. Fix: a Task 2 row; the guard
turns agentgateway's own 400/502 on `tools/call` into a tool error naming
the target from the tool name's prefix; Task 8: an expired token without a
refresh token is `NeedsSignIn` and updates the connection.

**I4. A connected server refusing its token in a fan-out vanishes
silently.** Every session has `sekisho` plus a remote target, so
`initialize` and `tools/list` fan out; with `failOpen` a 401 just leaves
the target out (row 4, line 394) and `ext_proc` sees no per-target
status. The connection stays `connected`, the model never sees the tools,
D262's link never appears. Fix: a Task 2 row on what of a fan-out 401 is
visible; then a way to detect it (decision 2 below); a Task 17 test.

**I5. Task 2's stand-in hooks can't be "small scripts"** (lines 386–387):
rows 5–7 need an `ext_proc` gRPC server rewriting `mcp-session-id` both
ways and replacing bodies; no `protoc` here, PyPI installs need the user.
Fix: write them in Rust in `sekisho-testkit` on `sekisho-proto`'s vendored
protos; list them in Task 2's Files.

## Minor

1. `.` → `-` in agent tool names (line 1520) does nothing: entry names
   can't hold `.` (`sekisho-core/src/names.rs:48-60`). Qualified names
   (`mcp__sekisho-<env>__<target>_<tool>`) can pass providers' 64-character
   function-name limits; a Task 17 row for the longest names.
2. ~~`Delivered.scopes` names no type~~: wrong, `Delivered` exists.
3. Sekisho's client metadata (`/oauth/mcp-client.json`) and dynamic
   registrations should list `refresh_token` in `grant_types`; a
   `choose_scopes` row for `offline_access` in `scopes_supported` with no
   `grant_types_supported` (Obot `dae2cdd29`, 2026-12-04, Entra).
4. Task 13: test that A2A routes refuse MCP endpoint tokens (design 9.1);
   `admit` refuses a v0.3 method on a v1.0 interface and the reverse.
5. The personal-header form (`/connect/{token}/header`, line 916) needs the
   OAuth connect flow's protections (sign-in as the link's person, browser
   binding, form token, `frame-ancestors 'none'`); its tests (line 1022)
   check only sealing.
6. Refresh holds a row lock across an upstream call (lines 987–988): bound
   the call (e.g. 10 s, under agentgateway's exchange timeout).
7. `sseKeepAlive: 1s` through `fullDuplexStreamed` `ext_proc` is a hook
   message per idle stream per second: idle GET streams in Task 17's scale
   row (risk 4).
8. Without `SESSION_KEY` agentgateway warns MCP session IDs aren't
   encrypted (v1.8.0 `config.rs:1239`): `docs/running.md` says it is
   required for MCP.
9. The subject key and exchange secret can't be rotated ("made once",
   line 1061): add to plan 8's D147 row.
10. Tasks 3–17 say "Ask, then commit:" without paths; Task 17 Step 5 edits
    the private design. Each: "the Files list, never `.private/` or
    `CLAUDE.local.md`".
11. The plans index row still says risk 14 proves v1.7.0; design risk 14
    wants Claude Code run before the task path, the plan runs an rmcp
    client (Task 2 row 13) and Claude Code by hand after (Task 15). Align.
12. Task 11 renders `extProc` (`buffered`) and runs e2e before Task 12's
    MCP branch exists: say what Task 11 renders, or no `extProc` on MCP
    routes until Task 12.
13. Some clients (Cursor) don't re-list tools on a new session (Obot
    `3090e01e4`, 2026-12-02); Sekisho's stateless target can't send
    `list_changed`. Document the limit, or let `sekisho` hold a GET stream.
14. "2 MiB, the gateway's limit" (line 1719) unverified: set the buffer
    explicitly and test either side. Which `allow_private_network` applies
    to a private server's authorization server is unsaid.
15. Sekisho's own addresses are compared by public URL only; with private
    networks allowed, `sekisho:9082` and `agentgateway:3000` slip past.
16. rmcp 3.10.0 fine (3.11.0, 2026-11-17, also old enough; v1.8.0 uses
    3.9.0); `sse-stream` 0.3.0 fine.

## Held at v1.8.0 (the reviewer's checks)

Client headers and extensions copied to every target
(`mcp/upstream/mod.rs:86-114`, context after the route's policies,
`mcp/streamablehttp.rs:165`); sessions refused when conditions or targets
change (`mcp/session.rs:1026-1098`, `mcp/handler.rs:716-740`); `condition`
needs two or more targets (`mcp/README.md:8-20`); `listChanged` only when a
server offers it and sessions are stateful (`handler.rs:912-935`,
`2106-2119`); no `Last-Event-ID`; `extAuthz` HTTP mode sends the raw body,
413 when too big, passes its denial whole (`http/ext_authz.rs:724-735`,
`926-932`); task IDs renamed `<target>+<id>` (`handler.rs:238-240`);
`dns.maxTtl`, `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE`, `SESSION_KEY` and
every schema field used exist; #4302, #4304, #4329, #4174, #4285, #4300,
#4549, #4554 are in v1.8.0.

## Decisions for the user

1. **v1.8.0 or v1.8.1.** v1.8.1 adds telemetry flushed after drain, the LLM
   prompt-guard/webhook buffer limit, a clearer hybrid-mode error and Helm
   CRD packaging; nothing in MCP, A2A, `ext_authz`, `ext_proc` or token
   exchange; `schema/config.json` and the model catalog are byte-identical.
   Both tagged 2026-12-01, so D246's exception covers either. The
   reviewer leans v1.8.1 (image publication unverified). `main` has
   unreleased MCP fixes (#4699 retries, #4710 404 when a pinned endpoint
   leaves, #4611 stricter paths).
2. **Detecting I4:** Sekisho checks connections itself with the person's
   token (e.g. its own `initialize` when the exchange hands out a token
   for an `initialize` or list, rate-limited per connection), a scheduled
   check, or accept and document.
3. **A2A task IDs for agents without caller identity (D247):** anyone who
   knows a task ID can `GetTask`/`CancelTask`/`SubscribeToTask` another
   person's task. Bind task IDs to people (ext_proc reads send
   responses), or document task IDs as shared bearer values.
4. **Server-to-client requests on 2026-07-28:** an `input_required` result
   can carry an elicitation, and URL-mode elicitation is a sign-in that
   bypasses Sekisho (what D262 prevents). Allow, strip or refuse?
