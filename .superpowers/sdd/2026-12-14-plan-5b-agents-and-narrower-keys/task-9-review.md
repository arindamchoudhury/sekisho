# Task 9 review: Acting as an agent, `--as` (D342)

Reviewer: Opus, read-only. I worked from the review package diff and
checked code outside it, named below: `session_token.rs` (`pinned_key`,
`verify_for_resource`), `cache.rs` (`mcp_reach`, `may_call`,
`usable_servers`), `a2a.rs` (`admit`), `extproc.rs` (the stop loop),
`agents.rs` (`creator_keeps_key`, `held`), `access.rs` (`can_use`),
`oauth.rs` (`Params`), `budgets.rs` (`applicable_budgets`),
`commands.rs` (`Context::person`), and D342 in the design. I ran no cargo,
docker or git commands that change anything.

### Spec Compliance

- ✅ **`DelegatedClaims`** has exactly the briefed fields: `iss`, `aud`,
  `sub` (the agent), `act{sub}` (the person), `sid`, `env`, `iat`, `nbf`,
  `exp`, `jti`.
  - `deny_unknown_fields` is set.
  - The header `typ` is `sekisho-delegated+jwt`, and `issue` and `verify`
    match the briefed signatures.
  - `verify` pins `typ`, `kid` and the key's algorithm through the shared
    `pinned_key` (RFC 8725).
  - `aud` must be exactly the gateway URL, with `exp` checked at no leeway.
  - Lifetime: `exp - iat ≤ 3600`, `nbf ≤ exp`, and `nbf`/`iat` at most 5 s
    in the future.
  - `sub`, `act.sub` and `sid` must be UUIDs, and `sub != act.sub`.
  - `env` must be a valid name, and `jti` must not be empty.
  - `session_end` is an optional parameter, as Step 1 asks.
- ✅ **Core tests** cover each case Step 1 lists: the round trip, both
  cross-refusals, wrong `typ`, `iss` and `aud`, `exp` past the cap, `exp`
  past the session's end, missing or malformed `act`, `sub == act.sub`,
  EdDSA refused only once its key is unknown, swapped `alg`, and
  `alg: none`.
- ✅ **Exchange parameters.** `agent=` and `environment=` work on the
  existing RFC 8693 exchange, only for `sekisho-cli`, with a live subject
  (session live and person enabled, read from the store).
  - `resource`, `audience`, `scope` and actor tokens are refused alongside
    them.
  - A repeated parameter is refused by `Params::parse`.
  - A delegated token is never a subject, because `session_token::verify`
    pins `typ: JWT`.
  - `exp` is `min(now + 1 h, subject.exp)`.
- ✅ **One uniform refusal.** Every refusal is the same `invalid_target`
  body: an unknown agent, an unparsable name, a stranger, Call or
  Manage only, a missing environment, an environment either party may not
  use, and a disabled agent.
  - The tests compare whole bodies, both in-process and through the CLI.
  - An unauthenticated caller can't probe, because `live_subject` runs
    before any name is looked at.
- ✅ **`Authenticated::Delegated { agent, person, session, environment }`**
  is accepted on the model path (`decide`), the MCP path (`decide_mcp`)
  and the A2A path (`decide_a2a`), and in `ext_proc`.
  - `authenticate` is called only from the hooks (grep). `/api`, the
    session and endpoint-token verifiers and the caller-token verifier
    all pin a different `typ`.
  - `/api` answering 401 is shown in `as_agent.rs` and in the e2e.
- ⚠️ **A2A routes take the token, but D342 says they don't.** D342 says
  "only the model and MCP paths accept it". The code accepts it on A2A
  routes for entries that are not linked, when the agent has a fresh `*`
  grant, exactly as for the agent's own key. That is consistent with D341
  and D340. But it contradicts the decision text, and the public docs now
  say "model, MCP and A2A routes". See Important 1.
- ✅ **Checks on every request** (`credential::delegated`, then
  `delegated_environment`, then `AuthCache::delegation_refusal`):
  - the session is not ended (ended within 65 min, longer than any token
    lives);
  - the person is enabled;
  - the route's environment is the token's (`wrong_environment`, checked
    first, so it is no existence oracle);
  - the person holds Run, admin groups and the admin mark applied, through
    the new `may_run`. `key_refusal` now calls `may_run` too, so the rule
    is shared, not copied, as Step 5 asks;
  - both parties pass `can_use`, which also covers a disabled agent,
    `idp_refused` and a deleted environment.
- ✅ **The agent's rules apply.**
  - `payer.person = agent.id`, so `mcp_reach` takes the `agent_reach`
    branch: read-only default ∪ fresh grants.
  - `personal = false`, so sign-in servers and `connect` are dropped, and
    the services exchange refuses `Delegated` with `Grant`.
  - `may_call` uses the agent principal, so linked entries are never
    callable and unlinked ones need a `*` grant.
  - Budgets, rate limits and kept instructions are all keyed on the agent.
  - The hooks test proves that the person's own session reaches `*` while
    the delegated token reaches `,alpha/read,`: it narrows, never widens.
- ✅ **Spend** goes to `Payer{person: agent, key: None}`. The test shows a
  used-up person budget on Ada does not refuse the call and a person
  budget on the agent does (402 `agent-month`). The e2e checks this
  against real spend.
- ✅ **Audit.** `delegated_token.used` names the agent, person, session and
  environment, only on success, never the token. It is tested, including
  that a refused request and an agent key's request write none.
- ✅ **Verified-token cache.** `verified_delegated` is keyed on
  SHA-256(token).
  - An entry is filled only after a full verify, never kept past `exp`,
    and dropped when its `kid` is unpublished.
  - Session end and Run are re-checked live, so nothing outlives the
    session beyond the cache-reload window.
- ✅ **Running streams.** `ext_proc` `stopped()` and the `sekisho-mcp`
  `lost()` check for running `ask_*` calls both apply the same conditions
  to running streams and calls.
- ✅ **CLI.** `sekisho token --as <agent> [--env]` prints the token alone.
  `run --as` exchanges before the tool starts and serves only the token's
  environment. Both refuse a missing or ended session (exit 4) and a
  refusal (exit 3, with the server's words). The token is never shown in
  `Debug` or printed by `run`.
- ⚠️ **Step 3: "`sekisho run --as` sets the variables the tool reads and
  never prints the token".** It is tested only at the proxy level
  (`run::start` with `token_fn`). `run_tool` itself is not driven, so the
  never-printed claim rests on reading the code, which I confirmed.
- ⚠️ **Step 6 e2e.** It sends the exchange over HTTP instead of running
  `sekisho token --as` (a declared deviation). It covers everything else
  Step 6 asks for: spend on the agent, read-only works, destructive
  refused and never reaching the server, the Run group removed and the
  session revoked each failing within 5 s.
- ✅ **Docs.** `cli.md`, `people-and-sign-in.md`, `agents.md`, `api.md`
  and `gateway.md` are updated, with no link to `.private/`. The
  exchange's parameters are documented in `people-and-sign-in.md` and
  linked from `api.md`. Three factual errors are listed in Minor 1.

### Strengths

- The design is one judgment in one place.
  - `delegation_refusal` is shared by the exchange, the three decide
    paths, `ext_proc` and `sekisho-mcp`'s `lost()`.
  - `may_run` is extracted from `key_refusal`, not copied, so an agent key
    and a delegated token can't drift apart.
- **Token types can't be confused.**
  - Every verifier pins its own `typ`.
  - `authenticate` routes on the unverified header but never falls
    through: a delegated-typed token that fails verify is `InvalidToken`
    and is never tried as a session token.
  - The subject token carries the new `act` arm and refuses any other
    shape of `(sid, act, key, pc)`.
- **No escalation through `sub`/`act`.** `sub` must be an agent principal
  (`agent.agent.is_some()`). `act.sub` must hold Run, which an agent
  principal never does (`creator_keeps_key`). Both are signed together
  with `sid`.
- **No replay elsewhere.** `env` is pinned per route and `aud` is pinned
  to the gateway.
- **Fails closed.** An unknown user, environment or agent refuses, and so
  does a store error (`Unavailable` / 503).
- Tests check behaviour, not internals. They cover regaining Run, both
  admin paths, a deleted environment, and the token for `other` working
  only in `other`.

### Issues

#### Critical

None.

#### Important

1. **D342 says only the model and MCP paths take the token, but the code
   and docs also accept it on A2A routes.**
   - **Where:**
     - The design: `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md:2777-2787`,
       "only the model and MCP paths accept it".
     - The code: `crates/sekisho-hooks/src/authz.rs` `decide_a2a`, the
       `Authenticated::Delegated` arm (lines 633-652).
     - The docs: `docs/agents.md:214-234`, `docs/gateway.md:98`,
       `docs/people-and-sign-in.md`.
   - **What happens:** a person acting as `report-bot` sends an A2A
     request to an unlinked entry the agent holds a `*` grant on. Sekisho
     admits it and signs a caller token for the agent.
   - **Why it matters:** an operator who reads D342, or the auditing skill
     checking that the docs reflect each decision, finds the decision and
     the docs contradict each other. Rule 5 in `.claude/CLAUDE.md` says a
     changed decision is recorded in its design section and in section
     14, then audited. The report says no section 14 change was needed;
     that is not right here.
   - **Security:** not a hole. The token reaches only what the agent's own
     key reaches (`may_call` with the agent principal).
   - **Fix (prefer a):**
     - (a) Amend D342 as **(our call)** to "the model, MCP and A2A paths
       accept it; an A2A entry only as for the agent's own key, so never a
       linked one (D341)". Update the section 14 summary line (around
       line 3976) and run `auditing-sekisho-docs`.
     - (b) Refuse `Delegated` in `decide_a2a` and fix the three docs.

#### Minor

1. **Three false statements in the public docs.**
   - `docs/agents.md:225`: "counts against its budgets and the budgets on
     its groups". There are no group budgets. `applicable_budgets`
     (`sekisho-store/src/budgets.rs:259-281`) knows only the
     `environment`, `key` and `person` scopes. Environment budgets do
     apply, and the docs don't say so.
   - `docs/cli.md:129-130`: "an environment key (`SEKISHO_KEY`) can't ask
     for one … (exit 2)". For `token --as`, `Context::person`
     (`commands.rs:72-78`) refuses first with `not_signed_in`, which is
     exit 4. The CLI test asserts `Exit::NotSignedIn`. Only `run --as`
     gives exit 2.
   - `crates/sekisho-auth/src/exchange.rs:1-12`, the module doc, has two
     problems:
     - It still describes only the endpoint exchange.
     - It argues that a stolen CLI token "gains a thief nothing" because
       the result is always narrower. That is no longer true. A stolen
       access token held by a Run holder can be exchanged for a token
       that spends against the agent's budgets. This matters, for
       example, when the person's own budget is used up. The token lasts
       no longer, and the audit names the person, so it is not a hole.
       But the reasoning in the comment is wrong.

2. **`authenticate` ignores `Accept` for delegated tokens.**
   - Where: `crates/sekisho-hooks/src/credential.rs:133`. The token is
     routed to `delegated()` before `accept` is looked at.
   - Today all three callers want it, so this is correct.
   - But the brief's model is "paths that opt in", and any future hooks
     path that calls `authenticate` gets delegated tokens silently.
   - Suggest an `Accept` flag (for example `delegated: bool`, or a variant)
     that `decide`, `decide_mcp`, `decide_a2a` and `ext_proc` set
     explicitly.

3. **`--as` after the tool's name is silently passed to the tool.**
   - Where: `crates/sekisho-server/src/main.rs:207`, the trailing
     argument list.
   - The flags must come before the tool (the implementer's call 1).
     `sekisho run gemini-cli --as report-bot` therefore starts the tool as
     the **person**: their wider access and their spend. `--as
     report-bot` goes to the tool as its own arguments.
   - This is no escalation, but it is the opposite of what the user meant.
   - Suggest: refuse when `args` begins with `--as` or `--env`, with a
     hint to move the flags before the tool.

4. **Issuing a token is not audited.**
   - The exchange logs nothing when it issues a delegated token. Only
     each use is audited.
   - A `delegated_token.issued` event (agent, person, session,
     environment, `jti`, `exp`) would put the start of a delegation on
     record.
   - With `jti` in both events, the uses could be traced back to the
     issue. The use events carry no `jti` today.

5. **Test quality.**
   - Two of the three assertions in `crates/sekisho-hooks/tests/delegated.rs:946`
     can't fail on removing the `typ` pin. They are `is_err()` on
     `session_token::verify` and `verify_for_resource`, and the token's
     `aud` (the gateway) already mismatches there.
   - The core test `a_delegated_token_is_refused_as_a_session_token_and_as_a_caller_token`
     (`crates/sekisho-core/tests/delegated_token.rs:175`) passes on claim
     shape too: `SessionClaims.client_id` is required and missing.
   - The pins themselves are proven elsewhere: the session token's by
     `session_token.rs` `a_token_of_another_type_is_refused`, the delegated
     token's by `the_header_type_issuer_and_audience_are_pinned`. So
     nothing is unprotected.
   - Still, assert `TokenError::Invalid` and add a forged token with valid
     session claims and the delegated `typ`, so these tests bite on their
     own.
   - The exchange tests build `AuthCache::load` with no admin groups
     (`exchange_agent.rs:33`), so an admin through a group is untested at
     the exchange. It is tested at the hooks.

6. **Re-exchange near expiry is untested.**
   - Where: `crates/sekisho-cli/src/act_as.rs:126-150`.
   - The logic is right as far as I can tell:
     - A refused re-exchange returns the error, never the old token.
     - The delegated `exp` and the session token's reuse margin end
       nearly together, which can cost a few extra exchanges for about a
       second. That is harmless.
   - It is testable without waiting an hour. A subject token issued with
     about 6 min left makes the server answer `expires_in ≈ 360`, so the
     margin is crossed within seconds. Alternatively, give `token_fn` a
     clock.
   - The lock is held across the network exchange, which serializes the
     proxy's requests during a renewal. Acceptable.

7. **Everyone acting as the agent shares its conversations and A2A
   contexts.**
   - `sekisho-mcp` scopes conversations and `agent_result` tasks by
     `caller.user`, which is the agent (`tools.rs:410,455,478`).
     `admit_a2a_ids` does the same with `caller.user = agent`.
   - So two Run holders acting as the agent, and the agent's keys, can
     read and continue each other's `ask_*` tasks and contexts.
   - This follows from "you are the agent" and matches agent keys. But it
     is worth one line in `docs/agents.md` "Acting as an agent".

8. **The delegated cache is never swept.**
   - Where: `cache.rs:577-630`.
   - Unlike the session-token cache, `verified_delegated` is only pruned
     when full (`VERIFIED_TOKENS`) or when an entry is read. Memory stays
     bounded, so this is cosmetic.
   - `remembered_tokens()` and the sweep counters ignore it.

9. **File growth.**
   - `authz.rs` grew from 929 to 1062 lines, `cache.rs` from 790 to 887.
   - The report suggests moving the delegated arms and `Acting` to
     `hooks/src/delegated.rs`. I agree; record it in the ledger for Task 10
     or a cleanup.

10. **The one failing test in the workspace run is unexplained.**
    - The test is `sekisho-mcp` `a_task_still_working_is_fetched_with_agent_result_even_on_another_replica`.
    - The task did touch `tools.rs` `lost()`. The Session and Key arms
      read the same as before the refactor, and the test's path doesn't
      reach the new `Delegated` arms (`who`/`lost`). So I see no causal
      link.
    - The test is not on the known-flaky list in `CLAUDE.local.md`. Run
      the workspace once more in WSL2 before committing. If it fails
      again, add it to the flaky list with evidence.

### Checks on the implementer's calls

- ✅ Uniform `invalid_target` is better than the plan's specific messages,
  because it removes an existence oracle. Only a tiny timing difference
  remains: one DB read either way, plus cache lookups for a known agent.
  That is negligible, and only a signed-in person can reach it.
- ✅ Flags before the tool: acceptable, but see Minor 3.
- ✅ "Current environment" from the lock (the only environment, else the
  only models environment, else a usage error): sensible and tested.
- ✅ Inside `run --as`, `sekisho token` and `sekisho mcp` give the agent's
  token. This is right: the endpoint takes it in its environment, and an
  outer `--as` blocks a nested `--as`.
- ✅ The audit name `delegated_token.used` matches `agent_key.used`.
- ✅ `exp` clamped to the subject access token rather than the session's
  idle expiry: safe, since the access token never outlives the session.
  The hooks pass `session_end = None` and check the session live, which
  is equivalent.
- ✅ Delivery needs nothing extra. The delivery document is the person's,
  but the gateway enforces the agent's reach. It over-promises, as Task 8
  already accepted for agent keys.
- ❌ "No new section 14 decisions": wrong for the A2A path (Important 1).
  The other calls are task-level and need no new decision.

### Assessment

**Needs fixes, small ones.** The security core is sound:

- no token-type confusion;
- no escalation past the agent's reach;
- no cross-environment or cross-audience replay;
- no fail-open path;
- the token can't outlive logout or Run loss beyond the cache window.

Before committing:

- Fix Important 1 (amend D342 and section 14, then run the audit) and the
  three false doc statements (Minor 1).
- Run the workspace once more in WSL2 (Minor 10).

The rest can go to the ledger.
