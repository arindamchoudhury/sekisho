### Task 8: Agents start read-only (D339, D340, D346)

An agent key reaches only the environment's tools that are read-only, or
granted to the agent and approved. Read the key-limits note, sections 1.4
and 2, first.

**Files:**
- Create: `crates/sekisho-store/migrations/0025_tool_probes_and_grants.sql`,
  `crates/sekisho-store/src/tool_grants.rs`,
  `crates/sekisho-server/src/api/agent_grants.rs`,
  `crates/sekisho-e2e/tests/agent_readonly.rs`
- Modify: `crates/sekisho-mcp/src/{probe,check,tools}.rs`,
  `crates/sekisho-hooks/src/{cache,authz,mcp_guard,a2a}.rs`,
  `crates/sekisho-server/src/api/{mod,me}.rs`,
  `crates/sekisho-cli/src/commands/agents.rs`,
  `crates/sekisho-testkit/src/main.rs` (the mock MCP server's tools carry
  annotations: one read-only, one destructive, one with none, one that
  flips on request)
- Test: `crates/sekisho-store/tests/tool_grants.rs`,
  `crates/sekisho-mcp/tests/probe_tools.rs`,
  `crates/sekisho-hooks/tests/readonly.rs`
- Docs: `docs/agents.md` (read-only by default, grants, approval, what a
  changed definition does), `docs/mcp.md` (probes keep tool definitions;
  annotations on Sekisho's own tools), `docs/catalogs-and-toolkits.md`
  (owners approve grants), `docs/api.md`, `docs/cli.md`

**Interfaces:**
- Migration `0025`: `mcp_tools (entry_id uuid REFERENCES catalog_entries ON
  DELETE CASCADE, tool text, digest bytea, read_only boolean, ever_not_read_only
  boolean, seen_at timestamptz, PRIMARY KEY (entry_id, tool))`;
  `agent_tool_grants (agent_id uuid REFERENCES users, entry_id uuid, tool
  text, requested_by uuid, approved_by uuid, approved_digest bytea, state
  text CHECK (state IN ('requested','approved','refused')), PRIMARY KEY
  (agent_id, entry_id, tool))`. For an A2A entry the tool is the literal
  `*`.
- `sekisho_mcp::probe::list_tools(...) -> Result<Vec<ToolDef>>` follows
  `nextCursor` (at most 20 pages, 2,000 tools, 1 MiB per page; more is a
  failed probe, never a partial store); `ToolDef { name, digest: [u8; 32],
  read_only: bool }` where `digest` is SHA-256 of the canonical JSON of
  `name`, `description`, `inputSchema`, `annotations`, and `read_only` is
  `readOnlyHint == true && destructiveHint != true`.
- Store: `record_probe(entry: Uuid, tools: &[ToolDef], now)` (the
  ratchet: `ever_not_read_only |= !read_only`; a tool first seen read-only
  sets the default and emits an `audit` event `tool_first_seen_read_only`;
  a tool that vanished is kept but marked unseen and never granted
  access); `request_grant(agent, entry, tool, by)`, `approve_grant(agent,
  entry, tool, by)` (the approver must own the entry's source or be an
  admin; it stores the digest now seen), `refuse_grant`, `revoke_grant`,
  `grants(agent) -> Vec<Grant { …, stale: bool }>` (stale when the
  stored digest differs from `mcp_tools.digest`).
- Hooks: `CachedUser.kind`; for a key whose owner is an agent,
  `reach()` (Task 7) intersects the environment's tools with
  `default_read_only ∪ approved_fresh_grants`. A server with no probe
  result for an agent key reaches **no** tools; a server that needs sign-in
  (not probed) reaches none either; an A2A entry needs a fresh `*` grant.
  `sekisho`'s own tools: `connect` and `agent_result` stay (read-only), and
  `ask_*` are listed and called only when the agent holds the grant.
- API (Manage holders request, owners and admins decide):
  `POST /agents/{name}/grants {entry, tools: [string]}` (state `requested`);
  `GET /agents/{name}/grants`; `GET /grants/pending` (for an entry's
  owners and admins); `POST /grants/{agent}/{entry}/{tool}/approve|refuse`;
  `DELETE /agents/{name}/grants/{entry}/{tool}` (Manage, the entry's owner or an admin).
  CLI: `sekisho agents grants request|list|revoke`, `sekisho grants
  pending|approve|refuse`.

- [ ] **Step 1: Write the failing probe tests** (`sekisho-mcp`, against
  the testkit's mock MCP server): two pages are both stored; a 21st page,
  a 2,001st tool and an oversized page fail the probe and **store nothing**;
  `readOnlyHint` alone, `destructiveHint: true` with `readOnlyHint: true`
  (not read-only), no annotations (not read-only); the digest changes when
  the description changes and not when the field order does.
- [ ] **Step 2: Write the failing store tests:** the ratchet
  (`read-only, then not, then read-only again` stays out of the default;
  `first seen read-only` joins it and emits the event once);
  `a_grant_needs_the_owners_or_an_admins_approval`; `a_requester_cannot_
  approve_their_own_request` unless an admin; `a_changed_definition_makes_
  an_approved_grant_stale_until_approved_again`; `a_tool_that_vanished_
  cannot_be_granted`; `an_agent_without_a_grant_gets_nothing_beyond_the_
  default`; `a_person_is_never_affected_by_the_default`; `grants_are_
  removed_with_the_entry`.
- [ ] **Step 3: Write the failing hooks tests:** an agent key's header
  carries only read-only tools and fresh grants; a server never probed or
  needing sign-in reaches no tools for an agent and all for a person key;
  `ask_*` are hidden and refused without the grant (-32602 in `tools/call`);
  `a_toolkit_member_added_later_is_not_read_only_until_probed`;
  `a_stale_grant_is_not_in_the_header`.
- [ ] **Step 4: Run** in WSL2: FAIL.
- [ ] **Step 5: Implement** the migration, probes (the checker runs
  `list_tools` for every `sign_in: None` server and stores the result
  through `record_probe`), store, API, CLI and hooks. Anonymous probes
  see what an agent sees, since agents can't sign in (note section 1.4).
  Emit `audit` events for each request, approval, refusal, revocation and
  stale grant found (D345).
- [ ] **Step 6: e2e** (`agent_readonly.rs`, WSL2): an agent key lists only
  the read-only tools; calling a destructive one is refused by the gateway
  and **never reaches the mock server**; after the owner approves a grant it
  is listed and works; when the mock server changes that tool's definition,
  the next probe makes the grant stale and the call is refused; a person key
  in the same environment still sees every tool.
- [ ] **Step 7:** Docs as listed. fmt, clippy, `cargo test --workspace`.
  Ask, then commit `feat: agents start read-only, tools are granted and
  approved (D339, D340, D346)`.

---

