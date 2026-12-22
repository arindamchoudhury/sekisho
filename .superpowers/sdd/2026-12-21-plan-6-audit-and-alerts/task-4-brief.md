### Task 4: What `extAuthz` sees: the coding tool, the User-Agent and the client's address (D227–D229, D277)

**Left by Task 2 (`.private/research/spike-plan-6.md`):** the hook gets
all six headers on the model, MCP public and A2A call routes, and
`x-sekisho-peer` from `source.address` (the connection IP, no port)
overwrites a client's copy **for the hook only**: a forged copy still
reaches ext_proc, the provider, the MCP server and the A2A agent, and
descriptors read it. So add `x-sekisho-peer` to the transformation
`remove` lists of the model, MCP public and A2A call routes, and make the
e2e test send a forged `x-sekisho-peer` and assert the hook is shown the
real address and the provider, the MCP server and the agent receive none.
The strings that passed `validate.sh`: `addRequestHeaders`
`{"x-sekisho-env": "request.path.split(\"/\")[2]", "x-sekisho-model":
"llm.requestModel", "x-sekisho-peer": "source.address"}`; `metadata`
`{key: response.headers["x-sekisho-key"], person:
response.headers["x-sekisho-person"], tool:
response.headers["x-sekisho-tool"]}`; `includeRequestHeaders`
`["authorization","origin","user-agent","x-sekisho-tool",
"x-claude-code-session-id","session-id","x-forwarded-for","traceparent"]`.
In `transformations.request.set` keys apply in order: `x-sekisho-env`
must come before `:path` (keep the map ordered where it is built).

**Files:**
- Create: `crates/sekisho-hooks/src/context.rs`
- Modify: `crates/sekisho-core/src/coding_tool.rs` (the logic),
  `crates/sekisho-gateway/src/render/{mod,mcp,a2a}.rs`
  (`includeRequestHeaders`, today `["authorization", "origin"]` at
  `mod.rs:192`; `addRequestHeaders`; `metadata` `tool`, `tool_version`,
  `session`; all in the strings Task 2 proved),
  `crates/sekisho-hooks/src/{authz,a2a,mcp_guard}.rs` (answer
  `x-sekisho-tool`, `x-sekisho-tool-version`, `x-sekisho-session` to the
  gateway as metadata, never upstream), `crates/sekisho-hooks/src/lib.rs`
  (`HooksState` holds the trusted proxies from `SEKISHO_TRUSTED_PROXIES`)
- Test: `crates/sekisho-core/tests/coding_tool.rs`,
  `crates/sekisho-hooks/tests/context.rs`,
  `crates/sekisho-gateway/tests/render.rs` (snapshot), e2e `models` (one
  test)
- Docs: `docs/gateway.md` (which client headers reach Sekisho's hook and
  are removed before the provider; the tool header never decides access,
  budgets or prices), `docs/running.md` (`SEKISHO_TRUSTED_PROXIES` now
  also applies to gateway routes)

**Interfaces:**
- Produces, in `sekisho_core::coding_tool`: `enum ToolName { ClaudeCode,
  Codex, GeminiCli, QwenCode, Opencode, KiloCli, Pi, CopilotCli, Other,
  Unknown }` (`as_str()`: plan 4's adapter names, `other`, `unknown`);
  `fn parse_tool(tool_header: Option<&str>, user_agent: Option<&str>,
  claude_session: Option<&str>, codex_session: Option<&str>) -> ToolInfo`
  (D228: the version by that tool's User-Agent pattern in
  `.private/research/coding-tool-attribution.md` section 3, at most 32
  characters of `[0-9A-Za-z.+-]`, else none; the session only from Claude
  Code's and Codex's headers, at most 128 printable ASCII); `fn
  clean_user_agent(&str) -> String` (D229: 256 printable ASCII).
- Produces, in `sekisho_hooks::context`: `struct RequestContext { tool:
  ToolInfo, user_agent: Option<String>, client_address: Option<IpAddr>,
  trace_id: Option<String>, route: &'static str }`; `fn
  request_context(headers: &HeaderMap, trusted: &[IpNet], route:
  &'static str) -> RequestContext` (peer from `x-sekisho-peer`, then
  `sekisho_core::client_address::client_address` with
  `x-forwarded-for`; the trace ID from a well-formed `traceparent`).

- [ ] **Step 1: Write the failing tests.** `parse_tool`: each tool's
  User-Agent from the note gives its version; Qwen Code's `claude-cli/…`
  with `x-sekisho-tool: qwen-code` is Qwen Code; no header is `unknown`, a
  foreign value `other`; a 40-character version is none; a session with a
  newline is none. `clean_user_agent` cuts to 256 and drops control bytes.
  `request_context`: a trusted proxy's `x-forwarded-for` is used, an
  untrusted one isn't. Render snapshot: the three route kinds carry Task
  2's headers and metadata.
- [ ] **Step 2: Run** `cargo test -p sekisho-core -p sekisho-hooks -p
  sekisho-gateway`. Expected: FAIL.
- [ ] **Step 3: Implement**; run `validate.sh` on a rendered config.
- [ ] **Step 4: e2e** `the_tool_header_reaches_the_hook_and_not_the_provider`
  (the mock sees no `x-sekisho-*` header; a client's forged
  `x-sekisho-peer` is overwritten; the hook saw `claude-code` and the
  version). Run e2e `models` once. PASS.
- [ ] **Step 5: Docs** as listed. `cargo test --workspace`. Ask, then
  commit `feat(hooks): the coding tool, User-Agent and client address
  reach the hooks (D227, D228, D229)`.

---

