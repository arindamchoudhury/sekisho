# Task 6 report: Call, the A2A link and the caller token

Status: DONE_WITH_CONCERNS (concerns at the end). Nothing is committed or staged.

## What was built

- `AuthCache::may_call(&Caller, &EnvAgent) -> bool` (`crates/sekisho-hooks/src/cache.rs`),
  the one helper. Unlinked entry: true. Linked: the caller must be a known
  person (an agent principal is refused explicitly, whatever its groups hold;
  an unknown caller fails closed) who holds Call on the linked agent
  (`held()` with admin groups applied through `is_admin`).
- Used in `a2a::admit` (before the body-size check and `inspect`, so a
  malformed body gets the same answer as for an unknown agent), `decide_a2a`
  (the card), `A2aStream::ended` (a running stream ends with `agent_removed`),
  and `tools.rs` (`agents()` lists only callable agents, `ask_*` and
  `agent_result` answer `NO_AGENT`, identical to an unknown agent; `lost()` ends
  a running call with the "no longer available" text).
- `CallerClaims` gained `kind: CallerKind` (`person`|`agent`) and
  `act: Option<Actor>` (parsed, serialised only when `Some`, never produced
  here). `CallerClaims::new` takes `kind` after `user`. `CachedUser::kind()` is
  derived from `agent` (no new stored field).
- `EnvAgent.linked: Option<Uuid>`; the field `caller_identity` was renamed
  `catalog_caller_identity` and `EnvAgent::caller_identity()` is
  `catalog || linked.is_some()`. A linked agent always gets the token. The
  rename was deliberate so the compiler flagged every stale use.
- Audit: one `tracing` event, target `audit`, action `a2a.call`, fields
  `caller`, `kind`, `key` ("none" for a session), `environment`, `agent`
  (target), `sekisho_agent` (name or empty), emitted in `admit` after every
  check passes, so it covers both the A2A route and `ask_*`. No token or secret.
- Docs: `docs/agents.md` (the "Nothing reads it yet" row, new "Call" section,
  the A2A link paragraph now states the D347 fact plainly), `docs/a2a-agents.md`
  (Who may call an agent, link always gets the token, `kind`/`act` claims, what
  an agent builder must do per D301, streams end on losing Call, audit event),
  `docs/mcp.md` (ask tools and `agent_result` only for agents the caller may
  call), `docs/gateway.md` and `docs/catalogs.md` (one sentence each).

## Files

Modified: `crates/sekisho-core/src/caller_token.rs`,
`crates/sekisho-store/src/mcp/agents.rs`, `crates/sekisho-store/tests/a2a.rs`,
`crates/sekisho-hooks/src/{cache,a2a,a2a_guard,authz}.rs`,
`crates/sekisho-hooks/tests/a2a.rs`, `crates/sekisho-mcp/src/tools.rs`,
`crates/sekisho-mcp/tests/tools.rs`, `crates/sekisho-gateway/src/snapshot.rs`,
`docs/{agents,a2a-agents,mcp,gateway,catalogs}.md`.
Created: `crates/sekisho-core/tests/caller_token.rs`,
`crates/sekisho-e2e/tests/agents.rs`.

Beyond the brief's list (with reason):
- `crates/sekisho-server/src/app.rs`: `changes_config` now includes
  `ChangeKind::Agents`. The gateway route sets or removes the `x-sekisho-caller`
  header from `caller_identity`, which now depends on the link; without this a
  link change would not re-render the route. Unit test extended.
- `crates/sekisho-auth/tests/exchange.rs`: one call site of `CallerClaims::new`
  (new signature).
- `crates/sekisho-testkit/src/a2a_agent.rs` (named in the brief) needed no change.
- `docs/gateway.md`, `docs/catalogs.md`: one sentence each.

## RED

Tests were written first (hooks `a2a.rs`, mcp `tools.rs`, core `caller_token.rs`),
but the first compile attempt came after most implementation, so I did not
watch a pre-implementation RED run. I did a mutation check afterwards: with
`may_call` forced to `true` in the WSL copy only (restored afterwards), the
new tests failed for the right reason (callers without Call, agent keys and
revoked Call got through): hooks `a2a` 7 failed (22 passed): `an_admin_holds_call`,
`a_caller_without_call_gets_no_such_agent_on_the_route_and_the_card`,
`a_group_grant_follows_membership`, `an_agent_key_cannot_call_a_linked_agent`,
`an_unlinked_entry_keeps_environment_access_only`,
`each_call_is_audited_once_naming_the_caller_and_never_a_token`,
`losing_call_ends_a_running_answer`; mcp `tools` 4 failed (28 passed):
`an_admin_is_offered_a_linked_agent_without_a_grant`,
`a_caller_without_call_gets_no_ask_tool_and_the_answer_for_an_unknown_agent`,
`an_agent_key_is_offered_and_can_call_no_linked_agent`,
`losing_call_ends_a_running_call_within_two_seconds`.

## GREEN (all in WSL2 Ubuntu, `~/sekisho`, rsynced)

- `cargo fmt --all --check`: clean.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- `Cargo.lock` unchanged; no dependency added.
- `cargo test --workspace --locked --no-fail-fast` (once, at the end): 1485
  passed, 0 failed, 233 ignored (the e2e suites), 125 targets. That includes
  core (115 unit, 8 `agents`, 1 new `caller_token`), hooks `a2a` (29 in the
  suite, 10 of them new), mcp `tools` (32 in the focused run, 5 of them new),
  store, auth, gateway, server. I did not extract per-suite counts for the
  final workspace run beyond the total.
  Note: an earlier focused run had one failure of mine
  (`a_task_started_by_one_caller_is_not_the_others`: two bots made keys both
  named "bot", a store Conflict); fixed by naming the key after the agent.
- e2e on a fresh stack (`down -v`, `up --build --wait`; image built with
  `sekisho-server/e2e`, no offline vendoring needed):
  - `agents`: first run 1 passed, 1 failed (my test: the gateway takes a few
    seconds longer than the hooks to add the token header after a link
    change; the test now waits for a call that carries it). After the fix, on a
    fresh stack (`down -v`, `up --no-build`): 2 passed, 0 failed. So the
    `agents` suite ran twice in total, the first time with a test bug.
  - `a2a`: 18 passed, 0 failed (fresh stack, once).
  - Stack taken down (`down -v`) at the end.

## Rulings and choices

- Missing or unknown `kind` in a caller token: fail closed (`TokenError::Invalid`
  from deserialisation). `act` stays optional.
- Kind of the caller comes from the cache's user (`CachedUser::kind()`), not
  stored; if the caller is unknown to the cache at `admit`, answer
  `Unavailable` (fail closed) after `may_call` has already said no for unknown users.
- `may_call` placed before the size check and `inspect` in `admit`, so an
  oversized or malformed request from a caller without Call is the 404 for an
  unknown agent, not a 413/403.
- The card uses `may_call` with the caller built from the payer (key included).
- The e2e `plain` agent has `caller_identity: true` so the agent kind appears
  in a token (an agent key calling an unlinked agent): kind `agent`, `sub` the
  agent's ID, `key` the key's ID, no `act`.
- Spend: no accounting code changed. The e2e test proves: an agent key's own
  model call is charged to the agent's budget (Ana's person budget stays 0)
  and Ana's own call is charged to Ana's (the agent's budget unchanged).
- `sign` gained a `kind` argument and `#[allow(clippy::too_many_arguments)]`.

## Concerns

1. One corruption slip during the work: a mistaken Perl `s|...\|...|` edit
   inserted text into three files (`a2a_guard.rs`, `authz.rs`, `tools.rs`),
   which I repaired by hand with the edit tool (my `git show HEAD:` restore
   was refused by the permission classifier, correctly). The final diffs of
   those files are as intended and compile, fmt and clippy are clean, but a
   reviewer should read `git diff` of those three files.
2. Window after a link change: the hooks start enforcing Call at once, but the
   gateway route gets the `x-sekisho-caller` header only after the config
   re-renders (a few seconds); in that window a call to a newly linked entry
   reaches the agent without the token (Sekisho strips any caller-sent one).
   The agent should treat a missing token as "unknown caller". Not fixed here.
3. The `a2a` guard ends a stream by user only (`key: None`), which is enough
   because `may_call` doesn't use the key.
4. Counts: the focused `tools` run (before one hooks-test fix)
   showed 32 passed; the final workspace run passed everything with 0
   failures.

## Fix round 1

Important 1 (a linked agent always gets the caller token, also right after
the link): fixed. Checked agentgateway v1.8.1 first
(`http/transformation_cel.rs`, `http/mod.rs`, `http/ext_authz.rs`): a `set`
whose CEL expression fails removes the header ("a failed execution cannot
mean the user can set arbitrary headers"), a metadata expression that fails
is left out of `extauthz.*`, and `set` runs before `remove`. So instead of
`default(..., "")` (which would send an empty header to agents that get no
token) every call route now asks for `caller` metadata as
`response.headers["x-sekisho-caller"]` (no default) and always sets
`x-sekisho-caller: extauthz.caller`. A token the hooks signed is passed on; when
the hooks sign none the expression fails and the header is removed; a client's
copy never survives either way. No empty header exists, and the hooks alone
decide.
- `render/a2a.rs`: `metadata()` and `authz()` no longer take `with_caller`; the
  `removed.push(CALLER)` branch is gone.
- `A2aAgentRoute.caller_identity` removed (nothing else read it), from
  `snapshot.rs` and the tests.
- `ChangeKind::Agents` removed from `changes_config` (nothing else in the
  config reads agent rows); the unit test now asserts `!changes_config(Agents)`.
- Tests: render test `every_call_route_passes_the_caller_token_the_hooks_send_and_none_otherwise`
  (and the blind-agent render test now expects the set); e2e
  `only_those_who_hold_call_...` no longer waits for a re-render: the first call
  let through right after the link and the Call grant must carry the token.
- Docs: "always" now precise; an agent with neither gets no header at all;
  `gateway.md` says linking changes no gateway config.

Minors 1-7: all done. 1 narrowed to route, card and tools, with the delivery
document noted (agents.md, a2a-agents.md; `delivery.rs` untouched). 2 ListTasks
wording and the `caller_token.rs` module doc. 3 `kind` added to the Python
sample's `require`, with what an agent does without it; `act` paragraph says
Sekisho doesn't send it yet. 4 audit sentence rewritten after reading `admit`:
one event per request to the agent that passes every check, for linked and
unlinked agents (`sekisho_agent` empty when unlinked), emitted just before the
request is passed on (after the Call, size, inspect, ID and signing steps).
5 `ended` doc comment. 6 spend test renamed
`a_linked_agents_own_key_is_charged_to_the_agent_and_a_persons_key_to_the_person`,
the A2A call and the can't-fail assertion after it dropped, comment says it
proves attribution by key. 7 `agents.md` long line wrapped; mcp test comment
fixed.

Results (WSL2): fmt and clippy `--workspace --all-targets --locked -D warnings`
clean; `cargo test --workspace --locked --no-fail-fast`: 1485 passed, 0 failed,
233 ignored.
e2e on a fresh stack (torn down with `down -v` after): `agents` 2/2 (the
first call after the link carries the token with no wait), `a2a` 18/18
(the blind agent's call still has no `x-sekisho-caller`). Not re-run: other
suites. One earlier launch of the e2e script wrote its logs under a wrong name
(shell variable lost in quoting) and was discarded; the numbers above are from
the clean second run.
