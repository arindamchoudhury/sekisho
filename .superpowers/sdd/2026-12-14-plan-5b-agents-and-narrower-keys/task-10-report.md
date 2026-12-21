# Task 10 report: Acceptance (Steps 1-5)

Status: DONE_WITH_CONCERNS (concerns are all "not proven end to end", listed below; nothing failed).
Nothing committed, pushed or stashed. Everything is in the working tree.

## Files changed (uncommitted)

- `crates/sekisho-e2e/tests/agents_acceptance.rs` (new, 4 tests, rustfmt-clean)
- `docs/README.md`, `README.md` (status paragraph)
- `docs/testing-on-linux.md`, `docs/testing-on-linux-by-hand.md`, `Makefile` (stale counts and times only: workspace tests "about 614" -> "about 1,640"; e2e "77 passed" -> "245 passed"; run times; `make help` time)
- This report. (`progress.md` was already modified before I started; I did not touch it.)

## Step 1: row by row

| Row | Earlier test that proves it | New test | Result |
|---|---|---|---|
| 9.1 / D327 ES384, JWKS | people.rs `jwks_publishes_an_ec_p384_key`; sekisho-auth unit tests | `s9_1_d327_tokens_are_es384_and_a_forged_one_never_passes`: real token header is ES384, the discovery doc's `jwks_uri` key verifies it, it works at the gateway and `/api/v1/me`; alg `none`, HS256 keyed with the JWK `x`, attacker ES384 key with the real kid, attacker EdDSA key with the real kid, and a tampered `exp` all get 401 at the gateway and the API | pass |
| 9.1 EdDSA token from before the switch verifies | sekisho-auth `a_session_started_before_the_switch_keeps_working` (in process only) | none | NOT PROVEN end to end (see below) |
| D331 hybrid key exchange | hosts.rs `the_gateway_offers_the_hybrid_key_exchange_first` (the recorder sees the group first with a key share) | none | offer proven; negotiation NOT proven (the mock does not speak it) |
| 9.14 whole life | agents.rs, agent_readonly.rs, key_limits.rs cover parts | `s9_14_d334_d336_a_group_gives_run_the_key_follows_it_and_offboarding_revokes_it`: admin makes agent and group; Ana (by group) and Bea (direct) hold Run; a stranger gets 404; Ana makes a key; model call 200; MCP sees only read-only `alpha_echo`/`alpha_whoami`, `alpha_wipe` refused and never reaches the server; Ana leaves the group: key `invalid` and 403 within 5 s on model and MCP; rejoins: works; offboard Ana: `revoked_agent_keys` names key and agent, `agents` names Bea in `run`, `admins_only` false, key then 403 `revoked` | pass |
| 9.14 / D300 Call | agents.rs `only_those_who_hold_call_can_call_an_agent_that_is_anothers_address` (stranger 404, holder works); `a_linked_agents_own_key_is_charged_to_the_agent_and_a_persons_key_to_the_person` (spend) | none needed | pass (earlier tests) |
| 9.5 / D337 | key_limits.rs (tools, servers, `entries: []`, one model, A2A agent, 60/64 KiB) | `s9_5_d337_a_limited_key_reaches_only_its_limits_and_empty_and_removed_reach_nothing`: one model + one server + one tool together reach only those; `models: []`, `entries: []` and `tools: {alpha: []}` reach nothing; when the environment drops the entry and model the limited key reaches nothing (no widening) and the key listing shows `removed: true` | pass |
| D306, D339, D340 | agent_readonly.rs (both tests: read-only default, grant needs approval, changed definition makes it stale) | none needed | pass (earlier tests) |
| D342 `--as` works, ends with session and with Run | act_as.rs `a_run_holder_works_as_the_agent_and_loses_it_with_run_or_the_session` | none needed | pass (earlier test) |
| D342 refused on other paths | none | `d342_a_delegated_token_is_refused_everywhere_but_the_model_and_mcp_routes`: works on the model route; A2A route and card 401 `invalid_token`; `/api/v1/me` and `/api/v1/agents/{agent}` 401; re-exchange with a delegated token as subject is a 4xx with no token; another environment's route 403 | pass |

Note: the brief says JWKS at `/.well-known/jwks.json`. The server publishes it at `/oauth/jwks`, advertised as `jwks_uri` in `/.well-known/oauth-authorization-server`; the test fetches it from the discovery document. The docs say the same.

Observation: the first exchange right after a Run grant can get 400 `invalid_target` for a few hundred milliseconds (the grant reaches the server's cache after a moment). The test retries up to 10 s. Not a bug found, but worth knowing.

## RED / sensitivity evidence

The behaviour existed before the tests, so there was no red against missing code. I checked that each assertion can fail by mutating the WSL copy of the test (original restored each time):

| Mutation | Failed how |
|---|---|
| M1 a real token added to the forgeries | left 200, right 401 (line 355) |
| M2 the test never removes Ana from the group | "still answers 200 OK" after 5 s |
| M3 a wrong "other holder" id | assertion on `run.contains` |
| M4 key created with no limits | MODEL_B got 200, expected 404 |
| M5 environment keeps `alpha` | "never had []: [alpha_ask ... alpha_whoami]" after 78 s |
| M6 key used instead of the delegated token on A2A | left 200, right 401 |

## Step 2: commands and counts (WSL2 Ubuntu, `~/sekisho`, fresh stack, each suite once)

Stack: `docker compose -f e2e/docker-compose.yml build`, then `up -d --no-build --wait`, all healthy; image pinned `agentgateway-sekisho:1.8.1-2@sha256:60c48ac6...1de5` (fork branch `sekisho/v1.8.1` and tag `sekisho-v1.8.1-2` both pushed at `ac3c24da`, checked with `git ls-remote`).

New suite first, alone: 3 passed, 1 failed (the `invalid_target` race above, fixed in the test); then 4 passed.

Full pass (one script, one fresh stack):

| Suite | Passed | Failed | Seconds |
|---|---|---|---|
| agents_acceptance (new) | 4 | 0 | 15 |
| a2a | 18 | 0 | 89 |
| act_as | 1 | 0 | 5 |
| agent_readonly | 2 | 0 | 34 |
| agents | 2 | 0 | 14 |
| catalogs | 8 | 0 | 83 |
| delivery | 13 | 0 | 427 |
| e2e | 28 | 0 | 199 |
| hosts | 20 | 0 | 120 |
| key_limits | 7 | 0 | 15 |
| mcp | 30 | 0 | 166 |
| people | 13 | 0 | 63 |
| tool_mcp | 99 | 0 | 4155 |
| scale (last, `ulimit -S -n 4096`) | 1 | 0 | 93 |
| SIGTERM check | `compose stop` exit 0, took 1 s, "shutting down" logged once | | |

Total: 245 passed in the suites plus scale 1; 0 failed. No test was repeated.

Scale numbers (this run): first environment live 0.94 s after saved; one environment: model 1.20 ms without hooks, 3.48 ms with, MCP call 9.70 ms; 300 added in 14.76 s, the last live after 3.69 s (model) / 3.73 s (MCP); with 300 more: model 1.76 / 4.50 ms, MCP 10.33 ms; a new environment live after 2.74 s (model) / 2.78 s (MCP); 1,000 streams opened in 14.3 s, none ended in 10 s, quietest got 9 chunks; with 1,000 streams: model 1.61 / 4.18 ms, MCP 10.96 ms; a new environment live after 4.24 s / 4.28 s; after reload 0 streams ended; gateway agent wrote 45 configs; config 6,441,679 bytes. CPU with 1,000 streams: agentgateway 30.0%, sekisho 24.4%. (The 3,000-environment 5 s target is the known open item; not run here.)

Stack removed with `down -v` afterwards.

## Step 3

- `make prereqs build lint test unix images` in WSL2: first run stopped at `lint`: `cargo fmt --check` found formatting in my new test file only. Fixed with `cargo fmt --all` (only that file changed); second run, exit 0 in 966 s:
  - prereqs: cargo 1.100.0, git 2.43.0, Docker 29.10.1, Compose v5.8.1
  - build ok; fmt and clippy clean
  - workspace: 1639 passed, 0 failed
  - unix: symlinks 1, git-links 1, executable-bit 1, config-0600 1, install 3, git-hardened 2, git-version 2, all passed
  - release image `sekisho 0.1.0`; e2e image git 2.47.3, uid 65532; tools image ok
  - The e2e target was not run again (Step 2 ran it).
- `bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since 6665edc`: 0 crates.io packages new since `6665edc`, 0 break the 14-day rule. Clean. (`Cargo.lock` changed by two dependency-list lines only: p384 for sekisho-core, rustls for testkit.)
- Flaky tests did not fail in this run.

## Step 4: docs

- `docs/README.md`: the list of what is not proven end to end now says agents and narrower keys are proven (agents, levels, keys that follow their creator, offboarding, Call, limits, read-only start, grants, `--as`), and adds what is not proven (below).
- `README.md`: status paragraph gains an "Agents:" sentence.
- `docs/testing-on-linux.md`, `docs/testing-on-linux-by-hand.md`, `Makefile` (`make help` line): stale numbers fixed (614 -> about 1,640 workspace tests; 77 -> 245 e2e tests; "about an hour" and "6 to 10 minutes" -> about 20 minutes for Steps 1-4 and about two hours for the e2e step; `make check` about two and a half hours).
- Checked against code as built: API routes, clap definitions (`token --as/--env`, agents list/keys/grants, grants pending/approve `--digest`/refuse, key limit flags), grant body fields, the admin-group 422, `SEKISHO_E2E_TOOL_PROBE_SECONDS` 5-3600, probe limits (8 at once, 20 pages, 2,000 tools, 1 MiB a page, 10 min), the 90-day key cap, the 24-hour rotation overlap, hook reasons (`wrong_environment`, `delegation_refused`, `session_ended`, `token_expired`, `limits_too_large`, `agent_tools_too_many`), the offboard response shape, the A2A and `/api` 401s of a delegated token (also proven by the new test). No errors found in those. Relative links and anchors across `docs/` and `README.md`: checked by script, 0 broken. No "EdDSA", "two fixes" or "1.8.1-1" left in the docs.
- No `.private/` link from `docs/` or `README.md` (audit: 0).

## Step 5: audit

`bash .claude/skills/auditing-sekisho-docs/audit.sh`: **348 of 348 decisions present everywhere expected**. No MISSING. Other sections: the five old broken links in `.private/environment-spec.md` (superseded note, as before); no old names; git hygiene shows only the new test file as untracked and 0 public docs linking private files. The PERSONAL DETAIL lines are all `/home/node/...` (the tools container's user) and `/home/ada/...` (an example path in `docs/cli.md`), as before. No private-design edits were needed.

## Not proven end to end (and why)

1. A provider negotiating the hybrid key exchange (D331/D344): the test sees the gateway offer it first; the mock does not speak it, so negotiation was never exercised. Also, the fork image is pinned by digest and pushed (checked).
2. An EdDSA token issued before the switch verifying through the gateway: proven in `sekisho-auth` only; in the stack every token is ES384 from the start. Mixed old and new replicas are not supported.
3. A delegated token re-exchanged a few minutes before its hour ends: no test waits that long.
4. Audit events (target `audit`, D345): checked in process by earlier tasks; no e2e test reads the server log back, and there is no stored record until plan 6.
5. Kubernetes service-account exchange for an agent: does not exist yet.

## Concerns for the controller

- `make build` checks that `sekisho --help` lists a fixed set of commands that lacks `agents` and `grants` (`Makefile` line 82). Adding them is a one-line change; I did not make it (outside the task's remit, and the run had already started).
- Ledger leftovers from Tasks 8-9 are the controller's, untouched.
- The new test file is untracked; `git add -A` would add it (audit says so). The README/docs/Makefile edits above are also uncommitted.
- Step 6 (independent review) and Step 7 (commit) are not done, by design.

## Fix round 1 (controller note)

The fix-round agent was stopped (2026-12-20) before it wrote this section. Checked afterwards: docs/running.md (stop every old replica; what an old replica does), Makefile and docs/testing-on-linux.md help lists, docs/README.md (render-test item), docs/agents.md (grant of an offboarded approver stays valid) and the D342 retry comment all landed. fmt --check and cargo check -p sekisho-e2e --tests pass in WSL2; no e2e rerun (comment-only change in a test).
