### Task 2: Prove the gateway's MCP behaviour

Risks 1, 10, 11 and 14, and the gateway half of risk 12. The config
shapes below were checked against v1.8.0's schema while writing this
plan. **The behaviour was read in the source, not run.** Nothing after
this task depends on an unproved row. If a row fails, stop, record it,
and change the design with the user before Task 3.

**Files:**
- Create: `crates/sekisho-testkit/src/{mcp_server,upstream_oauth,stand_in_hooks}.rs`;
  `.private/research/spike-mcp.md` (private, never committed)
- Modify: `crates/sekisho-testkit/{Cargo.toml,src/lib.rs,src/main.rs}`
  (it gains `sekisho-proto` and `tonic`, already workspace dependencies),
  the workspace `Cargo.toml` and `Cargo.lock` (`rmcp` 3.10.0),
  `.claude/skills/working-with-agentgateway/SKILL.md`
- Test: `crates/sekisho-testkit/tests/{mcp_server,stand_in_hooks}.rs`
- Docs: none. Nothing anyone uses changes; the skill gets the findings.

**Interfaces:**
- Produces, as routes of `sekisho-mock-model` on port 8000:
  - `/mcp/{name}/{modes…}`: an MCP server with the tools `whoami`
    (answers with every request header it received), `echo`, `count`
    (per-session state), `slow` (progress every 5 s), `task` (answers
    with an MCP task) and `ask` (sends an elicitation, form or URL mode
    by its argument), one prompt and one resource. **Modes are path
    segments, never a query,** because agentgateway keeps only a target
    URL's path (v1.8.0 `types/local.rs:2186-2205`, D294): `era-old`
    speaks only 2025-11-25 and `era-new` only 2026-07-28; `auth-oauth`
    needs a token from the mock authorization server; `scope-a.b`
    answers 403 `insufficient_scope` to a token without both `a` and
    `b`. `/mcp/github/auth-oauth/scope-a.b` combines them. Every
    server's `initialize` and `server/discover` answers carry
    `instructions` holding a marker, `marker-<name>`; the mode
    `fake-heading` adds a line `[github]` to them.
  - `/upstream-oauth/`: an authorization server with RFC 8414 metadata,
    `iss`, PKCE, the `resource` parameter, dynamic registration, CIMD,
    rotating refresh tokens and revocation.
    `POST /upstream-oauth/control` sets the token lifetime, the scopes
    granted whatever was asked, refused refreshes, and an answer delay.
  - `GET /mcp-requests/{name}` lists the requests a server received, with
    their headers, path and query, so tests check what arrived upstream,
    not only statuses.
  - `sekisho_testkit::stand_in_hooks`: an `extAuthz` HTTP server and an
    `ext_proc` gRPC server on `sekisho-proto`'s vendored protos (compiled
    by `protox`, so no `protoc`), each driven by a script of answers per
    request: headers and metadata to add, a refusal, a session-ID
    rewrite each way, a body to replace. They record what they were sent.
    This machine has no `protoc` and can't install from PyPI without the
    user, so Task 2's stand-ins are Rust, not scripts.

- [ ] **Step 1:** Write the failing `tests/mcp_server.rs`, using `rmcp`'s
  client, with one test for each:
  - an old-protocol server refuses `server/discover` and accepts
    `initialize`, and a new-protocol server does the reverse;
  - `count` is kept per session;
  - `auth-oauth` without a token answers 401 with a `resource_metadata`
    URL whose document's `resource` equals the server's URL;
  - a refresh rotates the token, and the old token then fails;
  - `whoami` returns a header the client sent;
  - `ask` sends a form-mode and a URL-mode elicitation on both
    protocols, as each specification shapes it.

  And `tests/stand_in_hooks.rs`: each scripted answer comes back as
  scripted, and what was sent is recorded, over gRPC and HTTP.
- [ ] **Step 2:** Run them and expect FAIL. Implement the mocks on
  `rmcp`'s server features and expect PASS. Apply any lockfile pins.
- [ ] **Step 3:** Run agentgateway v1.8.1 with the mocks and the stand-in
  hooks on a scratch Compose network, using a hand-written config of the
  Global Constraints' shapes: a named route with an exact path; `extAuthz`
  with response metadata and `failureMode: deny`; `extProc` with
  `requestBodyMode: buffered` and `failClosed`; a route
  transformation that removes credentials; row 23's `mcpGuardrails`
  processor; and an MCP backend with
  `prefixMode: always`, `failureMode: failOpen`, `sseKeepAlive: 1s` and
  `statefulMode: stateful` (v1.8.0 drops `listChanged` without it).
  Its remote targets look like this:

  ```yaml
  - name: github
    condition: '("," + extauthz.mcp + ",").contains(",github,")'
    mcp: { host: "http://mock:8000/mcp/github/auth-oauth" }
    policies:
      backendAuth:
        oauthTokenExchange:
          host: hooks:9082
          path: /oauth/exchange
          subjectToken:
            source: { expression: extauthz.subject }
            tokenType: urn:ietf:params:oauth:token-type:jwt
          audiences: ["urn:sekisho:mcp:<env>:github"]
          resources: ["http://mock:8000/mcp/github/auth-oauth"]
          clientAuth: { clientId: sekisho-gateway, clientSecret: "<secret>" }
          cache: { maxEntries: 0 }
      transformations:
        response: { set: { x-sekisho-mcp-server: "'github'" } }
  ```

  The stand-in hooks are `stand_in_hooks`, and the exchange is a stand-in
  route on the same server. Record a pass or fail with evidence for each
  row:

  | # | Must hold |
  |---|---|
  | 1 | Two people on one route each reach `github` with their own token. With `maxEntries: 0`, each upstream request makes one exchange, and a token swapped in the hook applies to the next call |
  | 2 | No mock server ever receives the client's `authorization` or `cookie`, whether it uses OAuth, a static header or no sign-in, on POST, GET and DELETE, on both protocols |
  | 3 | A false condition, or one that errors because `extauthz.mcp` is missing, contacts no server. With every remote target excluded, the endpoint still serves Sekisho's target |
  | 4 | With `failOpen`, a server that is down or answers 401 during a fan-out is left out, and the others' tools are listed |
  | 5 | A single `tools/call` that gets 401 or 403 reaches `ext_proc`'s response headers with the status, `WWW-Authenticate` and `x-sekisho-mcp-server`, and `ext_proc` can replace it with a 200 JSON body |
  | 6 | `ext_proc` gets the whole request body in `buffered` mode, and can change `mcp-session-id` both ways: on the request before agentgateway decodes it, and on the response |
  | 7 | `sseKeepAlive: 1s` passes through `ext_proc`, so an idle GET stream ends within 2 s of a revocation |
  | 8 | A changed set of passing conditions answers the old session 404, and a new `initialize` works. Adding another environment's route doesn't end any session |
  | 9 | After a target is removed from the config, a session opened before the change can't call its tools, prompts or resources |
  | 10 | Two agentgateways with the same `SESSION_KEY` serve each other's sessions: POST, GET and DELETE (risk 10) |
  | 11 | Without a credential, a known and an unknown environment's `/mcp` answer with the same status, headers (except `date`) and body for GET, POST, DELETE and OPTIONS, also when the unknown one reaches the `llm:` block (risk 11) |
  | 12 | With an old and a new server together, a new-protocol client falls back cleanly, and rules and exchange work the same. With only new servers it needs no fallback (risk 12) |
  | 13 | Beside another target, a task ID becomes `sekisho+<id>` for the client, and Sekisho gets `<id>` back on `tasks/get` and `tasks/cancel`. A client that doesn't declare tasks gets a plain answer (risk 14) |
  | 14 | Tool rules with `has(mcp.tool)`, `has(mcp.prompt)`, `has(mcp.resource)` and `has(mcp.task)` hide and refuse everything no rule allows |
  | 15 | `directResponse`'s `bodyExpression` builds the metadata document from `request.path`, and `extAuthz` runs before a static `directResponse`. An `extAuthz` refusal reaches the client with its own headers |
  | 16 | A target URL with a query reaches the mock without it (confirming D294's reason), and one with mode segments reaches it whole |
  | 17 | The exchange request carries `resource` equal to the target's URL in the config, form-encoded once per `resources` entry (D292). An `invalid_target` answer means the mock receives nothing |
  | 18 | **A failed exchange on a single `tools/call`:** for the exchange answering 400 `invalid_grant`, 401 and 503, record exactly what the client and `ext_proc`'s response phase get (status, headers, body), and that `x-sekisho-mcp-server` is absent. Expected from v1.8.0's source: 400, then 502 twice (`http/auth/oauth/transport.rs:40-58`, `proxy/mod.rs:520-523`). `ext_proc` can replace each with a 200 JSON body (D295) |
  | 19 | **A fan-out where one target answers 401 or its exchange fails:** record what, if anything, of it reaches `ext_proc` or the client (expected: nothing; the target is just left out). This is why D289's check exists |
  | 20 | **Server-to-client requests:** on both protocols, `ask` in form and URL mode. Record how each reaches the client (an SSE request on 2025-11-25; on 2026-07-28 within the result), what capability the client's `initialize` or request declares, whether `ext_proc` sees it in the response body, can drop the URL-mode capability from the request, and can replace a URL-mode request with a tool error. Also a `-32042` URL-elicitation error from a server (D291) |
  | 21 | **Body limits:** the largest MCP request body that passes `extAuthz` (`includeRequestBody`) and `extProc` buffering, and what the client gets just over it. If the schema has a setting, set it explicitly to 2 MiB; record the limit for Tasks 13 and 15b |
  | 22 | **Fail closed (D293):** with the stand-in hooks stopped, an MCP request and an A2A card request are refused, with `extAuthz` `deny` and `extProc` `failClosed` set on those routes, while a model route set to fail open still passes |
  | 23 | **Servers' instructions (D297):** a `kind: expression` processor with `methods: {"initialize": response, "server/discover": response}` and `transform: mcp.result.merge({'instructions': has(extauthz.instructions) ? string(base64.decode(extauthz.instructions)) : ''})`, the stand-in `extAuthz` answering `x-sekisho-instructions` (base64) only for those two methods. On both protocols, with one and two servers, the client gets the stand-in's text, or none, and never a mock's marker. Record: whether `has()` on a missing key is false rather than an error; whether clients get an empty string, and that `rmcp` accepts it; the largest header value that passes (4,096 characters of text, up to 12 KiB in UTF-8 and 16 KiB in base64, must; D302); that a failing transform refuses the `initialize`; and that the sessionless `server/discover` runs it too. If the expression can't read `extauthz.*`, use a `kind: remote` processor on an `ext_mcp` stand-in instead (D297's fallback), and record it |

- [ ] **Step 4:** Write `.private/research/spike-mcp.md`: the config, each
  row's evidence and the latency added by a token exchange (the median of
  200 `echo` calls with and without it). Add the proved rows to the
  skill's table, headed "v1.8.1". Validate the final config with
  `validate.sh` and break one field on purpose. Tear the stack down.
- [ ] **Step 5:** Tell the user the results. Ask, then commit the test
  kit, lockfile and skill paths:
  `test(testkit): mock MCP servers, an authorization server and stand-in hooks`

