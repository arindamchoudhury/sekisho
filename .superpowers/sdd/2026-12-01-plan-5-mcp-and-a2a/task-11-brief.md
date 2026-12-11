### Task 11: The MCP route in the gateway config

**Files:**
- Create: `crates/sekisho-gateway/src/render/mcp.rs` (after moving
  `render.rs` to `render/mod.rs`)
- Modify: `crates/sekisho-gateway/src/snapshot.rs`,
  `crates/sekisho-server/src/app.rs` (`changes_config` adds `Catalog` and
  `McpServers`, never `McpConnections`)
- Test: `crates/sekisho-gateway/tests/{render,snapshot}.rs`,
  `crates/sekisho-e2e/tests/mcp.rs` (new)
- Docs: `docs/{gateway,mcp,catalogs,running,README}.md`

**Interfaces:**
- Produces: `GatewaySnapshot.mcp: Vec<McpRoute>`, where `McpRoute { env:
  EnvName, servers: Vec<EnvServer> }` has one entry per environment,
  including those without servers. `GatewaySnapshot` also gains
  `public_url` and `gateway_url`, and `HookTargets` gains
  `exchange_secret`.

Config rules, all proved in Task 2:
- `mcp-resource-metadata` is one `directResponse` route for every
  environment name. Its regex matches only well-formed names.
- **Two routes (D309),** both for exactly `/env/<env>/mcp`.
  - `mcp-<env>`, on the public gateway: `extAuthz`, with `x-sekisho-env`
    set to the literal name; a request transformation that removes the
    credential headers in Global Constraints and **sets**
    `x-sekisho-subject`, `x-sekisho-mcp` and `x-sekisho-instructions`
    from `extauthz.*`; the backend `host: 127.0.0.1:3001`.
    **Its `extAuthz` is always `failureMode: deny`, with no `cache`,
    whatever `RenderOptions.fail_open_authz` says (D293).** This task
    renders no `extProc`: Task 12 adds it with the guard, `failClosed`,
    so no commit in between sends MCP traffic through the model routes'
    tally.
  - `mcp-<env>-inner`, on gateway `inner: { port: 3001, bindAddress:
    127.0.0.1 }`: `mcpAuthorization`, `mcpGuardrails` and the MCP
    backend. `extauthz.*` doesn't cross the hop, so wherever the rules
    below say `extauthz.<x>`, render `request.headers["x-sekisho-<x>"]`
    (`"x-sekisho-instructions" in request.headers` for `has`).
  - Every target removes those three headers with
    `requestHeaderModifier.remove`; `sekisho` keeps the subject.
- A server whose URL's host is `localhost`, a `.localhost` name, or a
  loopback or unspecified address is left out of the config, with a
  warning (D309).
- **Targets:** `sekisho` (`<services>/mcp/<env>`, no condition, with
  `x-sekisho-subject` from `extauthz.subject`), then each server that is
  `None`, `OAuth` or `PersonalHeader`, by name, each with the condition
  on `extauthz.mcp`. Fixed headers use `requestHeaderModifier.set`. OAuth
  uses the exchange, with `resources: ["<the server's URL>"]`, the same
  string as its `mcp.host` (D292), and `cache: { maxEntries: 0 }`. A
  personal header uses it too, with `authorizationLocation.header` set
  to its name and prefix.
- **Tool rules (D258)** are only `allow` rules, so nothing else gets
  through. Each needs its target in `extauthz.mcp` too, except
  `sekisho`'s. A server with an allow-list gets
  `mcp.tool.target == "<t>" && mcp.tool.name in [...]` and nothing else:
  no prompts, resources or tasks. One without an allow-list also gets
  its prompts, resources and tasks. Names are written as CEL string
  literals with `cel_string`.
- A server URL is parsed as agentgateway does (`Uri`), and refused if it
  has user info, a query or a fragment (D294; Task 6 refuses them at
  sync, this catches rows applied before). One bad URL leaves out only
  that server, with a warning, and never the whole config.
- **Servers' instructions (D297):** every `mcp-<env>-inner` route renders row
  23's `mcpGuardrails` processor, the same expression everywhere, and
  its `extAuthz` metadata maps `instructions` from
  `x-sekisho-instructions`. Until Task 14, `extAuthz` never sends that
  header, so every session gets no server's instructions.
- `SESSION_KEY` is always set for agentgateway (the design says Sekisho
  sets it): without it, v1.8.0 warns that MCP session IDs aren't
  encrypted (`config.rs:1239`), and two gateways can't share sessions.

- [ ] **Step 1:** Write the failing render tests:
  - the parsed config has the rules above, and the schema accepts it. The
    e2e tests also check that `initialize` offers `tools.listChanged`, and
    that the GET stream opens, with Sekisho's own server alone and beside
    a server that offers neither;
  - MCP routes and the `llm:` block both send `origin` to the hook;
  - the inner gateway binds only `127.0.0.1`, a server at a loopback
    address is left out, and a client's `x-sekisho-*` headers change
    nothing (e2e, also when the hook sends only a subject); port 3001 is
    refused from another container. Record the scale test's config size
    and reload time with two routes per environment (D309);
  - the same data in another order renders the same bytes, and adding an
    environment changes no other route's `name`;
  - for **every kind of target**, the route transformation removes every
    header in Global Constraints;
  - a tool name holding `"`, `\`, a newline or `${}` stays one CEL
    string;
  - a server with an allow-list has no rule for prompts, resources or
    tasks;
  - an unreadable URL, and one with a query, drops one server and keeps
    the rest;
  - every exchange's `resources` equals its target's `mcp.host`, and its
    cache is `maxEntries: 0`;
  - **with every `fail_open_*` option on,** MCP routes still render
    `extAuthz` `deny` with no `cache`, while model routes follow the
    options;
  - `Unknown` and `Unsupported` servers aren't rendered;
  - no OAuth token or personal header value is ever in the config;
  - every MCP route has the instructions processor, for `initialize`
    and `server/discover` responses only.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3:** Write the e2e tests. The stack must be rebuilt, and
  Sekisho's target serves an empty tool list until Task 14:
  - two people each connect `github` and call `whoami`. Each gets their
    own token. The recorded requests contain no Sekisho token on any
    method, for an OAuth server, a personal-header server and one without
    sign-in;
  - the allow-list hides and refuses other tools, prompts and resources,
    for a client that names them directly;
  - a token granted beyond the cap never reaches a server;
  - **connecting mid-session:** the old session gets 404, a new one lists
    the new server, and before and after that the other server's tools
    still work. The same when disconnecting;
  - **quarantine:** within 5 s, a session opened earlier can't list or
    call the server's tools, while its other servers work. After the
    quarantine is lifted it can again;
  - another environment being created doesn't end a session;
  - a stopped server doesn't break the others;
  - `initialize` on the old protocol and `server/discover` on the new
    bring no mock server's marker, with one server and with two.
- [ ] **Step 4:** Run the e2e suites `mcp` and `catalogs` twice, and
  expect PASS. Run the workspace tests.
- [ ] **Step 5: Docs.** The endpoint, how tool names are built
  (`<server>_<tool>`), what an allow-list hides, what happens when a
  server is down or not connected, and quarantine's effect. In
  `docs/gateway.md`, beside the fail-open settings: they never apply to
  MCP and A2A routes, and why. In `docs/running.md`: `SESSION_KEY` is
  required for MCP and must be the same on every gateway. In
  `docs/mcp.md`, a limit: a tool that doesn't list tools again when its
  session is replaced (Obot `3090e01e4` found Cursor does this) sees a
  newly connected server only after a restart; Task 17 records which of
  the eight do. Also in `docs/mcp.md`: servers' instructions are
  dropped, and why (D296). Remove the statements that MCP servers can't be called
  yet (`docs/README.md`, `docs/catalogs.md`).
- [ ] **Step 6:** Ask, then commit:
  `feat(gateway): one governed MCP endpoint per environment`

