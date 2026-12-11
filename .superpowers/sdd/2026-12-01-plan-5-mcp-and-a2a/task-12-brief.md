### Task 12: Watching MCP streams

**Files:**
- Create: `crates/sekisho-hooks/src/{mcp_guard,session_binding,elicitation}.rs`
- Modify: `crates/sekisho-hooks/src/{extproc,lib}.rs`,
  `crates/sekisho-gateway/src/render/mcp.rs` (the MCP routes' `extProc`,
  always `failClosed`, on the public route)
- Test: those modules, `crates/sekisho-hooks/tests/extproc.rs`,
  `crates/sekisho-gateway/tests/render.rs`, `crates/sekisho-e2e/tests/mcp.rs`
- Docs: `docs/{gateway,mcp}.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_hooks::session_binding: `<id>~<first 16 bytes of the HMAC, base64url>`
  pub fn bind(key: &SubjectKey, env: &EnvName, user: Uuid, session_id: &str) -> String;
  pub fn unbind<'a>(key: &SubjectKey, env: &EnvName, user: Uuid, bound: &'a str) -> Option<&'a str>;

  // sekisho_hooks::mcp_guard; `sekisho_mcp::McpState` implements it
  #[async_trait]
  pub trait UpstreamRefusals: Send + Sync {
      /// Records what the server asked for, and says what to tell the model.
      async fn refused(&self, caller: &Caller, env: &EnvName, target: &str, status: u16,
          www_authenticate: Option<&str>) -> ToolMessage;
  }
  pub struct ToolMessage { pub text: String, pub connect_url: Option<Url> }
  // sekisho_hooks::credential
  pub struct Caller { pub user: Uuid, pub key: Option<EnvKeyId> }
  ```

`extproc.rs` branches on `RouteKind`: model routes keep the tally, MCP
routes use this guard, and A2A routes check for revocation (Task 13
adds reading their answers' task IDs, D290). The
trait keeps the hooks crate from depending on `sekisho-mcp`.

- **Session binding (D263):** the MAC key is separate from the subject
  key, derived from it with a label. The guard adds the MAC to the
  response's `mcp-session-id` and checks and removes it on requests. A
  missing, repeated or wrong MAC gets 404, which is how MCP says a
  session is unknown. Requests without a session ID pass.
- **Ending streams (D264):** any MCP stream ends when the credential
  does, as today. A call to a server that gets quarantined ends, and so
  does a GET stream that began with that server. No other config change
  ends a stream.
- **Refusals by a server (D262):** this happens when the public route's
  response has status 401 or 403, which through D309's split is a
  server's answer (`extAuthz`'s own refusals never reach this phase).
  The guard names the server from the request: the part of
  `params.name` before the first `_` (`tools/call`, `prompts/get`), or
  of the resource URI or task ID before the first `+`. It must be a
  target the caller's `x-sekisho-mcp` named. A request that names none
  gets a JSON-RPC error, and a GET or DELETE a plain 502, without
  upstream headers and without asking `UpstreamRefusals`.
  - the challenge is parsed (`error`, `scope`, `resource_metadata`), and
    everything else in it is ignored;
  - a 401 sets the connection to `needs_sign_in`. If the server was
    `None`, its challenge is checked and can turn sign-in on (Task 8,
    "A real challenge"), and the message then has a connect link;
  - a 403 `insufficient_scope` keeps the connection working and saves the
    scopes wanted, if they're within the cap. Beyond it, the message
    names the scope and the cap, gives no link and logs a warning (an
    audit event in plan 6);
  - any other 403 is passed on as the server's refusal, without its
    headers.

  The client gets 200 with a tool result
  (`{"jsonrpc": "2.0", "id": <the request's id>, "result": {"content":
  [...], "isError": true}}`), plus `resultType` for the new protocol. A
  method that isn't `tools/call` gets a JSON-RPC error. If the id can't
  be read, the client gets a plain 502 without upstream headers. A key
  gets a message, never a link, since only its owner can connect.
- **A failed exchange (D295):** a `tools/call` answered 400, 500 or 502
  with a `text/plain` body is agentgateway's own answer, or a server's
  bare error; neither body is passed on (Task 2, row
  18). The guard reads the target from the tool name: everything before
  the first `_`, which target names never contain. If that is a target
  the caller's `x-sekisho-mcp` named, the guard asks `UpstreamRefusals`
  as for a 401 (the connection's state, already `needs_sign_in` when
  Task 8 set it, decides the message and link) and answers the same 200
  tool error. Otherwise, and for other methods, the client gets a
  JSON-RPC error with the request's id, never agentgateway's body.
- **No URL-mode elicitation (D291),** in `elicitation.rs`, shaped by
  Task 2's row 20:
  - on requests, the `url` mode is removed from the client's declared
    `elicitation` capability (`initialize` on 2025-11-25, and wherever
    2026-07-28 carries client capabilities). Form mode stays. A
    capability that becomes empty is removed;
  - on responses, a URL-mode elicitation request from a server (an SSE
    message on 2025-11-25, or inside an `input_required` result on
    2026-07-28) is replaced: a request the client would have answered
    becomes a tool error on the call it belongs to, saying the server
    asked for a sign-in Sekisho can't pass on, with Sekisho's connect
    link where one helps. A `-32042` error from a server becomes the
    same tool error. The URL itself never reaches the client;
  - everything else, form-mode elicitation included, passes unchanged.
- The public MCP routes' `extProc` is rendered here, always `failClosed`
  (D293, D309). **A processor that changes a buffered request body also
  removes `content-length` in the request-headers phase,** or
  agentgateway answers 500 (Task 2, row 20).

- [ ] **Step 1:** Write the failing tests:
  - binding: round trip. Refused: another person, another environment, a
    changed ID, a cut-off MAC, two headers, and one person's key used for
    another person's session. The same person's session and their own key
    can share a session;
  - each row of "refusals by a server", on both protocols, with a string
    and a numeric id and one over 64 KiB into the body. Assert the exact
    JSON, and that no upstream `WWW-Authenticate`, `Location` or
    `Set-Cookie` remains;
  - **a server that lists tools to anyone but refuses a call:** the first
    refusal turns sign-in on and gives a link. After connecting, the call
    works, and the next probe doesn't turn sign-in off;
  - a challenge that is malformed, repeated or over 8 KiB is treated as
    having no scopes, and never panics;
  - a stream to a quarantined server ends while another continues, and an
    unrelated change ends nothing;
  - **failed exchanges:** agentgateway's 400 and 502 on `tools/call` to a
    connected target become the tool error with a link, and with a
    message only for a key; a tool name naming no listed target, and a
    `tools/list`, get a JSON-RPC error; none carries agentgateway's body;
  - **elicitation:** a client's `initialize` declaring form and URL
    modes reaches the server with form only, on both protocols; a
    URL-mode request, an `input_required` result carrying one, and a
    `-32042` error each become a tool error, and the URL appears nowhere
    in what the client receives; a form-mode request passes byte for
    byte;
  - render: with every `fail_open_*` option on, MCP routes' `extProc` is
    `failClosed`;
  - every existing model-route test still passes unchanged.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3:** Add e2e tests: Ana's session ID used by Ben gets 404;
  an idle GET stream ends within 2 s of the tool's session ending, a
  key's revocation and
  a disabled user; the mock revokes a token upstream, the call returns a
  link, the person reconnects and the next call works; a step-up within
  the cap and one beyond it; an expired token with no refresh token
  gives a link, not a 400; the mock's `ask` in URL mode never reaches
  the client's URL, and form mode works; with the hooks container
  stopped and `SEKISHO_HOOKS_FAIL_OPEN=authz,extproc`, the MCP endpoint
  refuses and the mock receives nothing. Run `mcp` and `e2e` once and
  expect PASS.
- [ ] **Step 4: Docs.** URL-mode elicitation is removed and form
  questions pass; what people see when their sign-in can't be used.
  Session binding, when streams end, and what
  people see when a server refuses them or wants more access.
- [ ] **Step 5:** Ask, then commit:
  `feat(hooks): MCP sessions tied to people, server refusals answered with links`

