# Task 6 review: Call, the A2A link and the caller token (D341)

### Spec Compliance

✅ overall, with one gap in the "always gets the token" binding (Important 1 below).

- ✅ One helper, `AuthCache::may_call` (`crates/sekisho-hooks/src/cache.rs:343`). It returns true for an unlinked entry. Otherwise it fails closed for a caller the cache doesn't know, refuses any agent principal (`user.agent.is_some()`) before `held()` is consulted, and applies `is_admin` with the admin groups. Task 5's carried item ("`held()` doesn't exclude agents") is closed, and two tests cover it: an agent in an admin group, and an agent in a group holding Call (`crates/sekisho-hooks/tests/a2a.rs` `an_agent_key_cannot_call_a_linked_agent`; mcp `an_agent_key_is_offered_and_can_call_no_linked_agent`).
- ✅ Every caller-facing path uses it:
  - `admit` (`crates/sekisho-hooks/src/a2a.rs:147`) checks it after the lookup and before the size check and `inspect`.
  - The card (`crates/sekisho-hooks/src/authz.rs:510`).
  - `A2aStream::ended` (`crates/sekisho-hooks/src/a2a_guard.rs:97`).
  - `Tools::agents()`, which both lists and dispatches `ask_*`, `agent_result`, MCP `tasks/get` and `tasks/cancel` (`crates/sekisho-mcp/src/tasks.rs:180` goes through `agents()`).
  - `Tools::lost()` (`crates/sekisho-mcp/src/tools.rs:537`).
  - The `Via` transport goes through `admit` again, so the tool path is checked twice.
  - I checked the other `a2a_agent`/`env_agents` users. `extproc.rs:388` runs only after extAuthz has admitted the request. `snapshot.rs` builds gateway config and faces no caller. Neither is a path for a caller.
- ✅ No oracle on the route, card or tools. `decide_a2a`'s method check and `Body::TooLarge` come before any agent lookup, so they answer the same for any agent. Inside `admit`, a missing agent, an uncallable one and a caller without Call all get `NotFound`. `Unavailable` (user not in the cache) can only happen after `may_call` has passed. Tests compare status, body and headers except `date` (hooks); status, body and content type through the real gateway (e2e); and blocks and structured content for `ask_*` (mcp). The tests also cover malformed and empty bodies. ⚠️ The delivery document still lists the entry (Minor 1).
- ✅ Unlinked entries keep environment-only access, and clearing the link reopens the entry (D347): `an_unlinked_entry_keeps_environment_access_only`.
- ⚠️/❌ "A linked agent ALWAYS gets the signed caller token": always true on the `ask_*` path (`Via`). On the gateway route it is false from the moment of linking until the config is re-rendered (Important 1).
- ✅ `CallerClaims` gains `kind` (no serde default, so a missing, unknown, `null` or wrongly cased value fails `verify` with `Invalid`: `a_token_without_a_kind_or_with_another_one_is_refused`). It also gains `act`, which is skipped when `None`, never produced, and read back correctly. There is still no email, name or groups. Every `CallerClaims::new` call site is updated (`crates/sekisho-auth/tests/exchange.rs`, core tests, `a2a.rs::sign`).
- ✅ A caller-sent `x-sekisho-caller` is always stripped or overwritten. Routes without caller identity remove it. Routes with it `set` it from `default(extauthz.caller, "")`, so the reverse window after an unlink sends an empty header, not a forged one. The tool path builds its headers from scratch.
- ✅ D290 holds with agents as callers (`a_task_started_by_one_caller_is_not_the_others`, both directions).
- ✅ Spend code is unchanged. The e2e test shows an agent key's model call charged to the agent's budget and Ana's to hers (Minor 6 on how much it proves).
- ✅ Audit: one `tracing` event with target `audit` per admitted A2A request, emitted after every check. The `key` field is `"none"` for a session, and the event holds no token or secret; the test checks every captured value against all credentials and caller tokens. Wording caveat in Minor 4.
- ✅ No new dependencies (`Cargo.lock` untouched in the diff).
- ✅ Docs: the "Nothing reads it yet" row is gone, and no other page or README line still says Call is unread (I grepped `docs/`, `README.md` and `crates/`). Nothing claims narrower keys, read-only tools or `--as` work. The anchors `agents.md#call`, `agents.md#the-a2a-link`, `a2a-agents.md#who-may-call-an-agent` and `#tasks-and-contexts-belong-to-a-person` exist. Some sentences are stale (Minor 2 and 3).
- ✅ `crates/sekisho-server/src/app.rs`: adding `ChangeKind::Agents` to `changes_config` is correct. `set_agent_link` notifies `Agents` (`crates/sekisho-store/src/agents.rs:313`), and `snapshot.rs` now reads `caller_identity()`, which depends on the link. Without the change, a link would reach the route only at the periodic republish. Other `Agents` notifications (grants, descriptions) now cost a render and compare, but saves are de-duplicated (`app.rs:421`), so this is cheap. Coverage: a unit test of the predicate, plus the e2e wait for a call that carries the token, which would time out (30 s) without it unless the periodic republish came sooner.
- ✅ SPECIAL ATTENTION 1 (the faulty perl edit). `git diff --stat` and the `tools.rs` hunk line count match the package. I read every hunk of `a2a_guard.rs`, `authz.rs` and `tools.rs` line by line:
  - `a2a_guard.rs`: the module doc sentence, `use crate::mcp_guard::Caller`, and `ended()`.
  - `authz.rs`: the `let caller` block moved above the card branch (the deleted lines are exactly the moved ones), plus the card check.
  - `tools.rs`: the `agents()` retain and `lost()`.

  Every hunk is intended. There is no stray text, no altered pattern, no doubled or dropped line and no unrelated change. `git diff --check` is clean, and all five changed or new source files have 0 CRs.

### Strengths

- The judgment is in one place, used everywhere, and placed so that nothing about the request (size, JSON shape, method) is read before Call is decided.
- The same-answer tests are strict: whole bodies plus headers in process, and status, body and content type through agentgateway. They cover malformed and empty bodies, the card, `tools/list` and `tools/call`, and the agent principal. The e2e control (`nobody` versus `echo`) shows the catch-all 404 really is identical through the gateway.
- Renaming the field to `catalog_caller_identity` made the compiler find every stale read, which is a good defence against a silent miss.
- The "missing `kind` fails closed" rule is tested with hand-signed bodies (missing, `"service"`, `"Person"`, `null`, `1`), not only through `new`.
- The implementer ran a mutation check (`may_call` forced to true): 7 hooks and 4 mcp tests fail for the right reason. So the tests bite.
- `losing_call_ends_*` tests the guard and the tool path separately.

### Issues

#### Critical

None.

#### Important

**1. A linked agent does not "always" get the caller token on the gateway route. For a few seconds after a link (indefinitely if publishing fails), Call holders' calls reach it without one, and `ListTasks` is admitted for them.**

Where: `crates/sekisho-hooks/src/a2a.rs:156,175` versus `crates/sekisho-gateway/src/render/a2a.rs:143-148`. The docs claim it in `docs/a2a-agents.md:188-190` ("a linked agent always gets it").

What happens:
- The hooks see the link at the next cache reload. From then on `caller_identity()` is true: they enforce Call, sign a token, and let `ListTasks` through `inspect`.
- The route keeps removing `x-sekisho-caller` until the server re-renders and the gateway loads the new config. That took long enough in e2e that the test had to wait for it.
- During that window the agent gets calls with no token, including `ListTasks`, which the docs say "arrives only for an agent that was given this".
- If the config publish fails (invalid render, gateway agent down), the window has no end, while the hooks keep enforcing the new link.

Why it matters:
- Access stays closed: only Call holders get through. So this is not a hole in Call.
- It does break the binding the brief calls "ALWAYS" and a statement in the docs.
- An agent author who trusts the docs may treat "no token" as a legacy anonymous caller and serve shared memory to whoever calls during the window.
- `ListTasks` sent without a token to a lax agent can list every caller's tasks. The guard does 502 IDs owned by others, but IDs nobody holds, including another caller's after 30 idle days, become the lister's.

What I would do (preferred): stop making the route depend on the link.
- Render every A2A call route with `set: x-sekisho-caller: extauthz.caller` and always ask for the `caller` metadata. The metadata is already `default(..., "")`.
- The hooks then decide alone. An agent without caller identity gets an empty header (or none, if agentgateway drops empty values; check this with the `working-with-agentgateway` skill), and a linked one gets the token from the first admitted call.
- `changes_config(Agents)` becomes unnecessary.
- The docs sentence "Without either the agent sees only Sekisho" then needs adjusting.

Minimum acceptable alternative: keep the design, but record the window as a decision (our call) in the design's section 9.14 and section 14 (rule 5), and document it in `docs/a2a-agents.md`:
- for a few seconds after a link is set, calls on the A2A route may arrive without the token;
- an agent must refuse any call without a valid token;
- and either accept the `ListTasks` exposure explicitly, or have the hooks pass `ListTasks` only when `catalog_caller_identity` is set until the plan can prove the route has the header.

Either way, fix the "always" wording.

#### Minor

1. **The delivery document still names linked entries to callers without Call.** Where: `crates/sekisho-server/src/api/delivery.rs:86-115`.
   - The document lists every A2A entry with its full spec (description and the agent's `url`) to anyone who may use the environment or holds its key. `endpoint()` (`:59-64`) also offers the MCP endpoint whenever any A2A entry is listed.
   - So a person without Call sees `echo` in their delivery document but gets "no such agent" on the route. That hints at a linked entry, though "no usable interface" gives the same pair, so it is not a clean oracle.
   - This predates the task, and the design scopes Call to "tool and A2A route". But `docs/agents.md:45-47` ("so nothing tells them the agent exists") and `docs/a2a-agents.md:33,42` overstate it.
   - Fix: narrow the docs sentence to the route, card and tools, and note the delivery document. Or filter linked entries the principal may not call out of the delivery document with the same judgment (a store-side twin of `may_call`), recorded in the ledger for plan 6 or 8.
2. **Stale `ListTasks` wording in `docs/a2a-agents.md`.**
   - `docs/a2a-agents.md:108`: "(only with `caller_identity`)".
   - `docs/a2a-agents.md:137-139`: "passes only for an agent with `caller_identity`".

   Both should now say "or a linked one". Similarly, the module doc of `crates/sekisho-core/src/caller_token.rs:2` still says "only when the agent's entry has `caller_identity` on".
3. **Docs on `kind` and `act`.**
   - The table says "A token without [`kind`] doesn't verify" (`docs/a2a-agents.md:232`). That is true of Sekisho's own `verify`, but the Python sample an agent author copies (`:263-267`) doesn't require `kind`. Add `"kind"` to `options={"require": [...]}` and say what an agent should do with a token that lacks it.
   - `:240-242` ("may also hold `act` ... a caller that was not given it doesn't") is unclear, and doesn't say that nothing sends `act` today. Say plainly that `act` will name the person when one acts as the agent, and that Sekisho doesn't send it yet.
4. **The audit event is per A2A request, not per tool call.** Where: `crates/sekisho-hooks/src/a2a.rs:198`.
   - `Via::post` calls `admit` for every request. So one `ask_*` that polls `GetTask`, retries an unreachable agent, or later runs `agent_result` emits several `a2a.call` events.
   - It is also emitted before `Via` can still refuse with `may_connect`.
   - Acceptable for D345 (plan 6 owns real audit), but `docs/a2a-agents.md:48` "Each call Sekisho lets through is one event" should say "each request to the agent", or the tool path should be marked.
5. **`A2aStream` drops the key.** Where: `crates/sekisho-hooks/src/a2a_guard.rs:93-96`.
   - `ended` builds `Caller { key: None }`. That is sound today, because `may_call` ignores the key (concern 3 is right).
   - But Task 7 (key limits on A2A agents) will need the key here. `extproc.rs` already has it in `credential`; pass it into `A2aStream::new` now, or leave a note in the ledger for Task 7.
   - Also, the doc comment on `ended` (`:81-82`) doesn't mention Call.
6. **The spend e2e test proves attribution by key, not "work done when called".**
   - In `a_linked_agent_that_calls_through_its_own_key_is_charged_*` (`crates/sekisho-e2e/tests/agents.rs`), the agent's model call is made by the test with the agent's key, not by the agent while it answers Ana's call. The mock `echo` makes no model call.
   - It is the same mechanism, so this is acceptable for the brief. The name and comments could say so, so that nobody reads it as an end-to-end proof of D300's note.
   - Also, the first `spent(&ana_budget) == 0` right after the A2A call asserts nothing that could fail, because the A2A route is never charged.
7. **Cosmetic.**
   - `docs/agents.md:130` is an unwrapped long line (reflow).
   - `crates/sekisho-mcp/tests/tools.rs` (diff line 1494) has the comment "an agent that nobody's address" (missing "is").
   - `crates/sekisho-hooks/tests/a2a.rs`'s brief-named test `..._the_card_and_the_tool` is split across hooks and mcp under different names. That is fine, but the ledger should say where the tool half lives.

### Assessment

Needs fixes. The Call judgment is sound, in one place and well tested, and the faulty perl edit left no damage. But the "a linked agent always gets the caller token" binding and its docs claim are false on the gateway route between a link and the config re-render, which also lets `ListTasks` through without a token. Either make the route independent of the link (preferred) or record and document the window as a decision. Then fix Minors 1-3 in the docs.
