# Task 9 report: acting as an agent, `--as` (D342)

**Status: DONE_WITH_CONCERNS** (concerns are small and listed at the end). Nothing is committed, staged or stashed; the work is in the working tree.

## What was built

- **Core** `sekisho-core/src/delegated_token.rs` (new): `DelegatedClaims {iss, aud, sub (agent), act{sub (person)}, sid, env, iat, nbf, exp, jti}`, `typ` header `sekisho-delegated+jwt`, ES384 through `pinned_key` (typ, kid and algorithm pinned, RFC 8725), `deny_unknown_fields`, life at most 3600 s and never past the session end, `issue`, `verify`, `is_delegated` (unverified header check, only to route a token to a verifier), `unverified_expiry` (for the CLI's timing only). The session, caller, MCP-endpoint and `/api` verifiers pin `typ` and refuse it.
- **Subject token** (hooks to services, HS256, 60 s): new `act` claim and `SubjectCredential::Delegated {session, person}`. No personal MCP connections for it; `connect` is not offered.
- **Exchange** `sekisho-auth/src/exchange.rs`: `agent` and `environment` parameters on the existing RFC 8693 exchange. Gives a token only if the person holds Run (admin groups applied), the person and the agent may use the environment, and the agent is enabled. Every refusal is one `invalid_target` answer with the same words (stranger, Call-only, unknown agent, bad environment, disabled agent). `exp = min(now + 1 h, the subject access token's exp)`. Shared `live_subject` check (CLI client, session live, person enabled) also serves the MCP-resource path.
- **Hooks** (`credential.rs`, `authz.rs`, `cache.rs`, `extproc.rs`): `Authenticated::Delegated {agent, person, session, environment}` on the model, MCP and A2A paths. Every request re-checks session live, person not disabled, Run, both may use the environment, agent enabled (`AuthCache::delegation_refusal`, one helper `may_run` shared with key checks). Refusals: 401 `session_ended`, 403 `delegation_refused`, 403 `wrong_environment` (route differs from the token's environment; checked first so it is no existence oracle). A linked agent is refused even for an admin (D341); an unlinked A2A entry needs a `*` grant. Spend: `Payer{person: agent, key: None}`, so budgets on the agent apply. The agent's read-only default and grants apply. Audit event `delegated_token.used` names agent, person, session, environment. Verified-token cache covers delegated tokens, never past `exp`. The ext_proc stream watcher (`extproc.rs`) cuts a delegated stream when the same conditions stop holding. `sekisho-mcp` (`tools.rs`, `exchange.rs`, `services.rs`): the same stop conditions for running `ask_*` calls; no connected accounts.
- **CLI**: `sekisho token --as <agent> [--env <env>]`; `sekisho run --as <agent> [--env <env>] <tool> [-- args]`. New `sekisho-cli/src/act_as.rs` (exchange, error mapping, a `TokenFn` that keeps the delegated token in memory and re-exchanges 5 minutes before it ends), `commands/act_as.rs` (`token_as`, `current_env`, `session_of`), `commands/run.rs`, `endpoint_token.rs` (a delegated token inside a run is sent to the MCP endpoint as it is, so `sekisho mcp` inside `run --as` works), `sekisho-server/src/main.rs` (clap).
- **Docs**: `docs/cli.md`, `docs/people-and-sign-in.md` (new section "A token for an agent"), `docs/agents.md` ("Acting as an agent"), `docs/gateway.md` ("Working as an agent" and the 403 row), `docs/api.md` (the token is refused on `/api`). No link to `.private/`.

## Decision carried from Task 8: does delegated delivery need anything extra?

No. A delegated token has no key limits and the hooks and gateway enforce the agent's own rules, so `run --as` fetches the delivery document as the person (their models for the tool's configuration) and sends the agent's token. A model the agent may not use is refused at the gateway ("a model the agent cannot use is refused" test). The run serves only the one environment the token is for.

## Tests, with RED evidence

All run in WSL2 (Ubuntu), never judged from a Windows run.

| Test file | Tests | RED | GREEN |
|---|---|---|---|
| `sekisho-core/tests/delegated_token.rs` | 12 | 12 failed against a stub | 12 passed |
| `sekisho-hooks/tests/delegated.rs` | 15 | before any hook code: 2 passed (vacuously: `a_disabled_person_ends_it_for_good` and `other_paths_reject_the_delegated_typ` expect 401, which an unrecognised token also gives), 13 failed with 401 `invalid_token` or the wrong status | 15 passed |
| `sekisho-auth/tests/exchange_agent.rs` | 8 | the `agent`/`environment` branch disabled with `if false &&`: 8 failed | 8 passed (branch restored) |
| `sekisho-cli/tests/as_agent.rs` | 8 | same disabled branch: 6 failed, 2 passed vacuously (`without_env_it_needs_one_environment_to_mean` and `no_session_or_an_ended_one...` fail before any exchange) | 8 passed |
| `sekisho-e2e/tests/act_as.rs` | 1 | not run RED (needs the whole stack; the unit-level RED above covers each rule) | 1 passed |

- hooks tests: the model/MCP/A2A paths, Run lost, Call or Manage only, admin through group or mark, session ended, person disabled, agent disabled, either party may not use the environment, other environment's route, linked agent refused even for an admin, a model the agent may not use, read-only default and grants, spend on the agent with a person budget on the agent (402 `agent-month`), audit event, other verifiers reject the typ.
- `as_agent.rs` also checks `/api` answers the delegated token 401, the proxy sends the agent's token to the gateway and does not serve another environment, and `for_endpoint` sends a delegated token as it is.
- e2e `act_as` (a real stack: Dex sign-in, the exchange over HTTP as the CLI sends it, a model call as the agent with spend on the agent and none on the person, MCP read-only tool works and a destructive one is refused and never reaches the server, leaving the Run group makes the next call fail with 403 within 5 s, rejoining restores it, revoking the session makes it fail with 401 within 5 s). Per-test statuses of the e2e: see below.

## Commands run and results

- `cargo test -p sekisho-core --test delegated_token`: 12 passed.
- `cargo test -p sekisho-hooks --test delegated`: 15 passed.
- `cargo test -p sekisho-auth --test exchange_agent`: 8 passed.
- `cargo test -p sekisho-cli --test as_agent`: 8 passed.
- `cargo check --workspace --all-targets`: clean.
- `docker compose -f e2e/docker-compose.yml build` then `up -d --no-build --wait` in WSL2: built without the offline recipe (cached layers); all 12 containers healthy.
- e2e, each once on that stack: `act_as` 1/1; `people` 13/13; `a2a` 18/18; `mcp` 30/30; `agent_readonly` 2/2; `e2e` 28/28; `key_limits` 7/7; also `agents` 2/2 and `delivery` 13/13 (the `sekisho mcp`/run CLI paths). `tool_mcp` was not run: nothing on its path changed except `endpoint_token::for_endpoint`'s delegated branch, which only fires for a delegated token (the bridge test in `delivery` covers the normal path).
- Stack torn down with `down -v`.
- `cargo fmt --all` (run on the Windows tree; `--check` clean), `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean after two fixes (`result_large_err` in `delegated_environment`, now returning the reason string, and in `live_subject`, now `Box<Response>`).
- `cargo test --workspace --locked --no-fail-fast` in WSL2: see "Final workspace run" below.
- `Cargo.lock` did not change; no new dependency, so `pin-versions.sh` was not needed.

## Deviations from the brief

- The exchange lives in `sekisho-auth/src/exchange.rs` and its tests in `sekisho-auth/tests/exchange_agent.rs`: there is no `sekisho-server/src/api/exchange.rs`, and `sekisho-auth` has the OAuth test fixtures.
- `sekisho-cli/src/commands/as_agent.rs` is `commands/act_as.rs`, and the `token` command stays in `commands.rs` (it was never in `commands/token.rs`). The clap flags are in `sekisho-server/src/main.rs`.
- The e2e makes the exchange request over HTTP, as the CLI sends it, instead of running the `sekisho` binary in the tools container: signing in the binary needs the device flow (as in `delivery.rs`), a lot of machinery for the same wire request. The command itself is tested against the real server in `as_agent.rs`.
- The e2e does not run a coding tool through `run --as`; the proxy is tested in `as_agent.rs`.
- The `act_as.rs` e2e test did not get a separate RED run; see the table.
- The retired `wrong_environment` text for keys changed to "this key or token is not for this environment" (no test asserted the old words).

## Our calls (new, task-level; none added to design section 14, so no audit was needed)

1. `run --as` and `token --as`: flags go before the tool (`sekisho run --as bot [--env pay] gemini-cli -- args`) because of `trailing_var_arg`.
2. "Current environment" for `token --as` with no `--env`: the only environment installed here (folder lock, else global), else the one every tool takes its models from; otherwise a usage error asking for `--env`. For `run --as`: the tool's model environment, which must be installed for the tool.
3. One uniform `invalid_target` answer for every refusal (a simplification of the plan's more specific messages: it removes an existence oracle).
4. The exchange uses the hooks cache for Run and environment checks; the session and person are read live from the store. The hooks re-check live on each request, so a stale cache at exchange time costs a token that stops working at once.
5. `aud` is the gateway URL; `typ` is a header; a 5 s `nbf`/`iat` skew is allowed; the hooks pass `session_end = None` to `verify` and check `session_ended` live instead.
6. The delegated token's `exp` is clamped to the subject access token's `exp` (the access token never outlives its session) rather than to the session's idle expiry.
7. `SEKISHO_KEY` set, or a token that is already delegated, refuses `--as` (usage error).
8. Inside `run --as`, `sekisho token` and `sekisho mcp` give the agent's token (the proxy holds it).
9. Audit action name `delegated_token.used`.

## Carried items and concerns

- File sizes: `authz.rs` 929 to 1062 lines (+133), `cache.rs` 790 to 887, `tools.rs` 1033 to 1048, `exchange.rs` (auth) 137 to 249. `authz.rs` is the largest and is past what the plan intended; the delegated branches could move into their own module (for example `hooks/src/delegated.rs`) in a later cleanup.
- Re-exchange near expiry (`token_fn` renewing 5 minutes before the end) has no automated test: the real clock makes it an hour long, and the fields are private. The reuse path (same token on a second call) is tested.
- The e2e does not exercise a destructive MCP tool that the person could call but the agent cannot, beyond `wipe`; the hooks tests cover grants and approvals.
- `.superpowers/.../progress.md` shows as modified in `git status`; that change was not mine.
- The design document's section 14 was not changed (D342 already records the feature); the choices above could be recorded there if the owner wants them as decisions, followed by the `auditing-sekisho-docs` skill.
- Windows may mangle the `mcp-protocol-version` header (known): all runs were in WSL2.

## Final workspace run

`cargo test --workspace --locked --no-fail-fast` in WSL2: every suite passed except one test,
`sekisho-mcp` `tests/tools.rs` `a_task_still_working_is_fetched_with_agent_result_even_on_another_replica`
(panicked at `tools.rs:192` on an `Option::unwrap()`, 33 passed and 1 failed in that file). It passes
alone: `cargo test -p sekisho-mcp --test tools` gives 34/34. It is a timing test (another replica) and the
workspace run was loaded; I did not find a link to this task's change (the Delegated arms of `who()` and
`lost()` are not on its path), but I did not prove the test flaky beyond the single clean rerun, so I
list it here as a concern.

## Fix round 1 (the Opus review: 0 Critical, 1 Important, 10 Minor)

The ruling on the Important: D342 binds, so the delegated token is taken on the model and MCP paths only. D342 and section 14 are unchanged, so no audit run was needed.

### What changed

- **Important 1, A2A refuses the token.** `authenticate` has a new parameter, `Delegation::{Accepted, Refused}` (`credential.rs`), which also settles the review's Minor 2 (the coordinator's item 4): a path opts in, and a delegated-typed token on a path that doesn't is `Refusal::InvalidToken`. `decide` and `decide_mcp` pass `Accepted`; `decide_a2a` passes `Refused`; `ext_proc` passes `Refused` when the route is an A2A one. The A2A `Delegated` arm in `decide_a2a` and its `acting` parameter are gone (the match arm that remains only keeps the match exhaustive and answers `invalid_token` too). The answer is **401 `invalid_token`, the body of any token that isn't valid** on that route (card or message, an agent that exists or not, another environment's), so nothing about agents shows. This is our call: the instruction said "the same answer an unknown principal gets"; a token a path doesn't take is, everywhere else in Sekisho, `invalid_token` (401), and a 404 before access is proved would have been a second kind of answer for the same token. Say so if a 404 is wanted instead.
- **Minor 1 (docs).** `agents.md`: spend counts against the agent's own budgets (all environments or one) and the environment's, not group budgets. `cli.md`: `token --as` with `SEKISHO_KEY` is exit 4 (not signed in), `run --as` with it exit 2, an already-agent token exit 2. The module doc of `sekisho-auth/src/exchange.rs` now describes both exchanges and says what a stolen CLI token can do with a delegated token (spend the agent's budgets rather than the person's; at most an hour; audited).
- **The three docs** (`agents.md`, `gateway.md`, `people-and-sign-in.md`) and `api.md` say model and MCP only; A2A routes answer 401 `invalid_token`.
- **Minor 3, `--as` after the tool.** The tool's arguments are now `#[arg(last = true)]`, so everything after `--` is the tool's and every flag before it is Sekisho's, wherever it stands: `sekisho run gemini-cli --as bot` now acts as the agent (before, `--as bot` was handed to the tool and it started as the person). A tool argument with no `--` is a usage error (exit 2). Every example in `docs/` already uses `--`. `cli.md` says so. Three unit tests in `main.rs`.
- **Minor 4, audit.** `delegated_token.used` now carries `jti` (`Authenticated::Delegated` has a `jti` field); the exchange writes `delegated_token.issued` (agent, person, session, environment, `jti`, `expires_at`; never the token), only on success. `agents.md` documents both.
- **Minor 7 (shared conversations).** One bullet in `agents.md` "Acting as an agent".
- **Minor 8, sweep.** `remember_delegated` sweeps expired entries at most once a second when full, on its own clock, and counts in `token_sweeps()`; `remembered_delegated()` added. (The reload drop on an unpublished key was already there.)
- Test fixes: the A2A acceptance cases of `delegated.rs` assert 401 `invalid_token` and no `delegated_token.used` event; the old model/MCP/A2A status triple is a model/MCP pair; the e2e comment says model and MCP.

Left to the ledger, as told: no test for re-exchange near expiry; `authz.rs` growth (it is now 1065 lines: the jti and the `Delegation` argument added more than the A2A arm removed). Not done: the two weak assertions of the type-pin test and the missing admin-group case at the exchange (review Minor 5).

### RED evidence (WSL2, before the changes)

`cargo test -p sekisho-hooks --test delegated`: 3 failed, 13 passed:

```
test each_use_names_both_the_agent_and_the_person ... FAILED          (no `jti` in the event, delegated.rs:956)
test a_delegated_token_is_refused_on_a2a_routes ... FAILED            (see the note below)
test a_linked_agent_is_refused_even_for_an_admin ... FAILED
  left: (404, "")   right: (401, "invalid_token")   -- the old code took the token on A2A and answered 404
```

Note on the second: its first assertion used a junk token that read as malformed (a 401 with no `reason`), so it failed on that line, not on the old behaviour. I changed the junk token to a three-part one starting `eyJ`, and did not run the test against the old code again. The old behaviour for the same A2A assertions is shown by the third failure.

`cargo test -p sekisho-auth --test exchange_agent`: 1 failed, 8 passed: `issuing_a_delegated_token_is_audited_and_a_refusal_is_not` (`left: 0, right: 1`: no `delegated_token.issued` event).

`cargo test -p sekisho-server --bin sekisho` (Minor 3): 1 failed, 2 passed. The first test asserted that `run gemini-cli --as report-bot` is refused; the old code (`trailing_var_arg`) accepted it, passing `--as report-bot` to the tool. I then switched to `last = true`, which does not refuse either: clap reads the late `--as` as Sekisho's own flag, so the run acts as the agent. That is the better outcome than a refusal, so I rewrote the test to assert it (4 tests, all green); the rewritten tests had no separate RED run.

`cargo test -p sekisho-hooks --test cache`: did not compile (`no method named remembered_delegated`), which is the RED for the sweep test.

### Commands run and results (WSL2, after)

- `cargo fmt --all -- --check`: clean. `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- hooks `delegated` 16/16, `cache` 15/15, `authz` 39/39, `agent_keys` 11/11; auth `exchange_agent` 9/9, `exchange` 8/8; cli `as_agent` 8/8; core `delegated_token` 12/12; server bin `sekisho` 4/4.
- `cargo test --workspace --locked --no-fail-fast`: **1639 passed, 0 failed**. The `sekisho-mcp` `tools.rs` timing test did not fail this time (it failed once in the first workspace run and passed alone), so it is still one failure in two workspace runs: a flaky test under load, with no link I could find to this task. It belongs on the known-flaky list in `CLAUDE.local.md` if the owner agrees.
- `Cargo.lock` did not change.
- e2e on one fresh stack (WSL2, built and brought up once, `down -v` after): `people` 13/13, `mcp` 30/30, `agent_readonly` 2/2, `e2e` 28/28, `key_limits` 7/7, `agents` 2/2, `delivery` 13/13 on the first pass; `a2a` 17/18 and `act_as` not run on that pass (my suite list was stale). Then, on the same stack, `act_as` 1/1 and `a2a` 18/18 after the fix below.
- **A flaky e2e that is not from this task.** `a2a.rs` `a_leaked_mcp_token_opens_only_its_own_endpoint` failed (1 pass in 4 tries alone, failed in the suite): its whitelist of what another environment's open server may have seen (added in Task 8 after Sekisho began probing `sign_in: none` servers) lists `initialize`, `tools/list` and `initialized`, but the probe's first request is `server/discover` (`probe.rs` `begin`). Whether the check sees that request depends on whether the probe has landed by then. I added `|| body.contains("server/discover")` to the whitelist (one line, `crates/sekisho-e2e/tests/a2a.rs`); after it, `a2a` 18/18. Nothing in this task touches the probe.
- Nothing of mine is left running; the stack is down (`docker ps` shows only the user's `agentic-ai-notes-docs`).

### Files changed in this round

`sekisho-hooks`: `src/{authz,credential,extproc,cache}.rs`, `tests/{delegated,cache}.rs`; `sekisho-auth`: `src/exchange.rs`, `tests/{exchange,exchange_agent}.rs`; `sekisho-server/src/main.rs` (clap `last = true`, three unit tests); `sekisho-e2e/tests/{act_as,a2a}.rs` (a comment; the one-line whitelist); docs `agents.md`, `api.md`, `cli.md`, `gateway.md`, `people-and-sign-in.md`.

### New our calls

10. A2A answers a delegated token with 401 `invalid_token` (not 404, not 403), in `decide_a2a` and in `ext_proc`.
11. `authenticate` takes a `Delegation` argument (a path opts in).
12. `sekisho run` takes the tool's own arguments only after `--` (`#[arg(last = true)]`); Sekisho's flags work before or after the tool's name. A tool argument without `--` is a usage error. This changes what `sekisho run <tool> <args>` without `--` did; every example in `docs/` already used `--`.
13. Audit actions: `delegated_token.issued` (new), and `jti` on `delegated_token.used`.
