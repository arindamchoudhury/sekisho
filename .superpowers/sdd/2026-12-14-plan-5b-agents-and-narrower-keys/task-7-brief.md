### Task 7: Keys narrower than their environment (D337, D338)

Any environment key can list the models, MCP servers, A2A agents and tools
it reaches; the lists intersect with the environment's. Read the key-limits
note, sections 1.1–1.3, 1.5 and 1.6, first.

**Files:**
- Create: `crates/sekisho-store/migrations/0024_key_limits.sql`,
  `crates/sekisho-store/src/key_limits.rs`, `crates/sekisho-e2e/tests/key_limits.rs`
- Modify: `crates/sekisho-store/src/{keys,agent_keys}.rs`,
  `crates/sekisho-hooks/src/{cache,authz,mcp_guard}.rs`,
  `crates/sekisho-gateway/src/render/mcp.rs`,
  `crates/sekisho-mcp/src/tools.rs`,
  `crates/sekisho-server/src/api/{me,agent_keys,delivery}.rs`,
  `crates/sekisho-cli/src/commands/{keys,agents}.rs`
- Test: `crates/sekisho-gateway/tests/render_mcp.rs`,
  `crates/sekisho-hooks/tests/limits.rs`, `crates/sekisho-store/tests/key_limits.rs`
- Docs: `docs/environments-and-keys.md` (limits, `null` versus `[]`, errors,
  the 64 KiB cap), `docs/gateway.md` (`model_not_found` for a key's models;
  the header; the `require` rule), `docs/mcp.md`, `docs/api.md`,
  `docs/cli.md` (`--models`, `--servers`, `--tools`)

**Interfaces:**
- Migration `0024`: `env_keys.models text[]` (`NULL` = no limit),
  `env_keys.entries uuid[]` (MCP and A2A entry IDs; `NULL` = no limit),
  `env_keys.tools_limited uuid[]` (entries whose tools the key limits) and
  `env_key_tools (key_id text REFERENCES env_keys ON DELETE CASCADE,
  entry_id uuid, tool text CHECK (tool ~ '^[A-Za-z0-9_.-]{1,128}$'),
  PRIMARY KEY (key_id, entry_id, tool))`. An entry in `tools_limited` with no
  rows reaches no tools; never "all".
- API (key creation, people's `POST /me/keys` and agents'): `limits:
  { models?: [string]|null, entries?: ["mcp-servers/<source>/<name>" |
  "a2a-agents/<source>/<name>"]|null, tools?: { "<mcp-servers/..>":
  ["tool"] }|null }`. A model or entry the environment doesn't have, or a
  tool name outside the safe set, is refused at creation with a field
  error. Answers show the same shape, with an entry that has since been
  removed marked `"removed": true`. A limit is fixed when the key is made
  (as `personal_connections` is); to change it, rotate.
- Hooks: `CachedKey` gains `models: Option<Vec<ModelName>>`, `entries:
  Option<Vec<Uuid>>`, `tools: Option<HashMap<Uuid, Vec<String>>>`;
  `fn reach(&self, key: &CachedKey, env) -> Reach` computes the effective
  servers and, per server, `Tools::{All, Only(set)}`;
  `fn tools_header(reach: &Reach) -> String` writes `,*,` (no limit),
  `,<target>/*,<target>/<tool>,…,`, or `,,`; the answer is refused as
  `invalid` (never truncated) past 64 KiB when a key is created and when
  an environment's tool list changes, with an `audit` event.
- Render: header const `TOOLS = "x-sekisho-mcp-tools"`; the public route
  sets it to the inner route like `x-sekisho-mcp`, lists it among the
  headers removed from clients, and every target's and `sekisho`'s
  `requestHeaderModifier.remove` includes it. `rules()` returns
  `{allow: …}` and `{require: …}` forms: today's allow rules unchanged and
  one `require` with the CEL of the note's section 1.3, identical on every
  inner route.

- [ ] **Step 1: Write the failing render tests:** the `require` rule's
  exact text is on every inner route beside today's `allow` rules and
  nowhere else; the header is in the public route's removed list and its
  transformation `set`, and in `own_target`'s and every target's `remove`
  list; the config doesn't change size with the number of keys.
- [ ] **Step 2: Write the failing hook tests:** header composition for a
  session (`,*,`), an unlimited key (`,*,`), a server list, a tool list, an
  empty server list (`,,`), unsafe tool names skipped, a target dropped from
  `x-sekisho-mcp` when its effective set is empty;
  `null_and_an_empty_list_are_different_for_models_entries_and_tools`;
  `a_model_outside_the_keys_list_is_404_model_not_found` (message: this key
  may not use model X); `an_a2a_agent_outside_the_list_is_404_no_such_
  agent_on_the_route_and_the_card`; `ask_tools_and_agent_result_follow_the_
  keys_scope` (Sekisho's own server applies the same scope, `agent_result`
  only for the caller's own tasks); `the_delivery_document_lists_only_the_
  keys_models_and_servers`; `a_removed_entry_matches_nothing`.
- [ ] **Step 3: Write the failing store tests:** each limit's validation,
  the 64 KiB cap, `rotate_copies_the_limits`.
- [ ] **Step 4: Run** in WSL2: FAIL.
- [ ] **Step 5: Implement** migration, store, API, hooks, render and
  `tools.rs`. Tool names stored are the server's own, never D257's
  prefixed names. Annotate Sekisho's own tools: `connect` and
  `agent_result` `readOnlyHint: true`, `ask_*` `readOnlyHint: false,
  openWorldHint: true`.
- [ ] **Step 6: e2e** (`key_limits.rs`, WSL2, a fresh stack): a limited
  key's `tools/list` hides tools and a `tools/call` on a hidden one is
  -32602 and **never reaches the mock server**; a client-sent
  `x-sekisho-mcp-tools` is stripped and never reaches an upstream; a
  missing header leaves only `sekisho`; a prompt, resource or task on a
  tool-limited server is refused; a key limited to one A2A agent can't call
  another on either route; a 60 KiB header works and an edit past 64 KiB is
  refused. Check the inner hop's protocol (HTTP/2 would cap headers at
  16 KiB) and record it.
- [ ] **Step 7:** Docs as listed. fmt, clippy, `cargo test --workspace`.
  Ask, then commit `feat: keys narrower than their environment (D337, D338)`.


