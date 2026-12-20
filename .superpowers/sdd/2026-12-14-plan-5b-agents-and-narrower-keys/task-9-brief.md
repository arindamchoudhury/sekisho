### Task 9: Acting as an agent, `--as` (D342)

A person who may Run an agent can work as it for up to an hour, without a
key. The agent's rules apply, never the person's wider ones.

**Files:**
- Create: `crates/sekisho-core/src/delegated_token.rs`,
  `crates/sekisho-cli/src/commands/as_agent.rs`,
  `crates/sekisho-e2e/tests/act_as.rs`
- Modify: `crates/sekisho-auth/src/exchange.rs` (the `agent` parameter),
  `crates/sekisho-server/src/api/exchange.rs`,
  `crates/sekisho-hooks/src/{credential,authz,cache,a2a}.rs`,
  `crates/sekisho-core/src/{session_token,lib}.rs`,
  `crates/sekisho-cli/src/commands/{token,run}.rs`
- Test: `crates/sekisho-core/tests/delegated_token.rs`,
  `crates/sekisho-hooks/tests/delegated.rs`,
  `crates/sekisho-server/tests/exchange_agent.rs`,
  `crates/sekisho-cli/tests/as_agent.rs`
- Docs: `docs/cli.md` (`--as`), `docs/people-and-sign-in.md` (what the
  token is, when it ends), `docs/agents.md` (acting as an agent, what
  to expect in spend and audit), `docs/api.md` (the exchange's `agent`
  parameter), `docs/gateway.md` (which paths accept it)

**Interfaces:**
- `DelegatedClaims { iss, aud, sub (the agent's user ID), act: Actor { sub
  (the person) }, sid (the person's session), env (one environment),
  typ: "sekisho-delegated+jwt", iat, nbf, exp, jti }`; `issue(signer,
  claims) -> String`; `verify(keys, token, now) -> Result<DelegatedClaims>`
  using ES384 keys (Task 1), the token's `typ` pinned, `aud` the
  gateway's, lifetime at most 3,600 s, and never after the session's end.
- The exchange (`POST /oauth/token`, RFC 8693, as plan 5b's `sekisho mcp`
  uses it) accepts `agent=<name>` and `environment=<name>` with the
  person's session token as the subject: answers a delegated token when the
  person holds Run on the agent, both may use the environment, the agent
  isn't disabled; a refusal says nothing about whether the agent exists.
- `Authenticated::Delegated { agent, person, session, environment }`. The
  hooks accept it only on the model, MCP and A2A paths **that opt in**
  (the model and MCP paths; not the A2A path's *linked* agents because an
  agent holds no Call (D341), not `/api`); every other verifier rejects the
  `typ`. Each request checks: the session still lives; the person still
  holds Run (admin groups applied); both the person and the agent may use
  the environment; the agent's disabled flag, limits, read-only default and
  grants (Tasks 7, 8) apply as for an agent key. Spend is charged to the
  agent (`Payer.person` = the agent, `key` = none); `audit` events name both.
- CLI: `sekisho token --as <agent> [--env <env>]` prints the token;
  `sekisho run --as <agent> [--env <env>] -- <command>` delivers as `run`
  does but sets the agent's token; both refuse when the person has no
  session or the answer is a refusal, with the server's message.

- [ ] **Step 1: Write the failing core tests:** a round trip;
  `a_delegated_token_is_refused_as_a_session_token_and_as_a_caller_token`
  and the reverse; wrong `typ`, wrong `aud`, `exp` past the cap, `exp`
  past the session's end (the exchange clamps it; a forged one fails
  verify only if the verifier is given the session end, so verify takes
  it), missing `act`, `sub == act.sub`; an EdDSA-signed one is refused once
  the active algorithm is ES384 only if its key is unknown (unchanged
  rule from Task 1).
- [ ] **Step 2: Write the failing hooks tests:**
  `the_person_losing_run_stops_the_next_request`,
  `the_session_ending_stops_the_next_request`,
  `the_agents_other_environments_are_refused` (the token's `env`),
  `a_linked_agent_is_refused_even_for_an_admin` (an agent principal has no
  Call),
  `a_model_the_agent_cannot_use_is_refused`,
  `the_agents_limits_and_read_only_default_apply`,
  `spend_is_charged_to_the_agent_and_a_person_budget_on_the_agent_counts_
  it`, `other_paths_reject_the_delegated_typ` (every verifier: the
  session-token path, `/api`, the caller-token verifier, the MCP endpoint
  token), `a_disabled_agent_stops_it`.
- [ ] **Step 3: Write the failing exchange and CLI tests:** a Run holder
  gets a token; a stranger and a Call-only holder get the same refusal as
  an unknown agent; `--as` without `--env` uses the person's current
  environment; `sekisho run --as` sets the variables the tool reads and
  never prints the token.
- [ ] **Step 4: Run** in WSL2: FAIL.
- [ ] **Step 5: Implement** `delegated_token.rs`, the exchange parameter,
  `Authenticated::Delegated` and the one `key_refusal`-style helper
  `delegated_refusal(...)` the three decide paths call (with `key_refusal`
  from Task 4 for the agent rules, not a copy), and the CLI. Cache verified
  delegated tokens like the others (Task 1's cache), but never past the
  session's end.
- [ ] **Step 6: e2e** (`act_as.rs`, WSL2): sign in through Dex, `sekisho
  token --as` and a model call as the agent (spend lands on the agent);
  an MCP read-only tool works and a destructive one is refused; remove
  the person from the group giving them Run: the next call fails within
  5 s; log out: the next call fails.
- [ ] **Step 7:** Docs as listed. fmt, clippy, `cargo test --workspace`.
  Ask, then commit `feat: act as an agent with a delegated token (D342)`.

---

