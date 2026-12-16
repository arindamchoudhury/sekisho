### Task 6: Call, the A2A link and the caller token (D341)

A linked A2A entry serves only callers with Call, and its agent always gets
the signed caller token.

**Files:**
- Modify: `crates/sekisho-core/src/caller_token.rs`,
  `crates/sekisho-store/src/mcp/agents.rs` (`EnvAgent.linked: Option<Uuid>`),
  `crates/sekisho-hooks/src/{a2a,authz,cache}.rs`,
  `crates/sekisho-mcp/src/tools.rs` (`ask_*` listing and dispatch),
  `crates/sekisho-testkit/src/a2a_agent.rs`
- Test: `crates/sekisho-hooks/tests/a2a.rs`, `crates/sekisho-mcp/tests/`,
  `crates/sekisho-core/tests/`, `crates/sekisho-e2e/tests/agents.rs` (new)
- Docs: `docs/a2a-agents.md` (Call, the link, the caller token's `kind`,
  what an agent builder must do: keep each caller's memory and tasks apart
  by the token's caller, and never answer one caller with another's data
  (D301)), `docs/agents.md`, `docs/mcp.md` (`ask_*` shows only agents the
  caller may call)

**Interfaces:**
- `CallerClaims` gains `kind: CallerKind` (`person` | `agent`, claim
  `kind`) and `act: Option<Actor>` (`{ "sub": "<person>" }`, unused until
  Task 9). Existing claims (D266) stay. `CachedUser` gains `kind`.
- `AuthCache::may_call(&self, caller: &Caller, entry: &EnvAgent) -> bool`:
  true when the entry is unlinked, or the caller is a person who holds Call
  on the linked agent (admin groups applied). An agent (a key owned by one)
  never does.
- `EnvAgent.caller_identity()` is true when the catalog says so or the
  entry is linked.

- [ ] **Step 1: Write the failing tests.** Hooks: `a_caller_without_call_
  gets_no_such_agent_on_the_route_the_card_and_the_tool` (the same 404 as
  an unknown agent, for the route, the card and `ask_*` in `tools/list` and
  `tools/call`), `an_unlinked_entry_keeps_environment_access_only`,
  `an_admin_holds_call`, `an_agent_key_cannot_call_a_linked_agent`,
  `a_linked_agent_always_gets_the_caller_token`, `the_token_names_the_
  callers_kind`, `a_task_started_by_one_caller_is_not_the_others` (D290
  still holds with agents as callers), `a_group_grant_follows_membership`
  (removing the caller from the group stops the call at the next reload).
  Core: `caller_claims_carry_kind_and_no_email_name_or_groups`.
- [ ] **Step 2: Run** in WSL2: FAIL.
- [ ] **Step 3: Implement.** The check sits in `decide_a2a`, in
  `a2a::admit` and wherever `tools.rs` lists and dispatches `ask_*`, all
  through `may_call`; one helper, not three copies. Emit an `audit` event
  per call naming the caller, its kind, the key and the agent called
  (D345).
- [ ] **Step 4: e2e** (`agents.rs`, WSL2): a linked mock agent receives the
  token with the caller's `kind` and verifies it against the JWKS (ES384);
  a caller without Call gets 404 on the route and no `ask_*` tool; with
  Call the call works and is **charged**: the agent's own model calls
  appear in the agent's spend, the caller's in theirs.
- [ ] **Step 5:** Docs as listed. fmt, clippy, `cargo test -p
  sekisho-hooks -p sekisho-mcp -p sekisho-core`, e2e `agents` and `a2a`
  once. Ask, then commit `feat: Call access on linked agents and callers
  that say what they are (D341)`.

---

