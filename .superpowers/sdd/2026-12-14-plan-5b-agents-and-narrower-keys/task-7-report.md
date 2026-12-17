# Plan 5b Task 7 report: keys narrower than their environment (D337, D338)

Status: DONE_WITH_CONCERNS (everything the brief asks for is built and passes; the concerns are listed at the end).

I did not commit, push or stash. When I finished, `git status` was clean and `git log` showed `0285277 wip(keys): keys narrower than their environment (plan 5b task 7, D337, D338)`: someone else committed my working tree while I worked. The final files are all in that commit (the tree was clean after my last edit and run).

## What was built, per brief step

1. Render tests (RED first): `crates/sekisho-gateway/tests/render_mcp.rs`, `render_a2a.rs`: the one `require` rule first on every inner route, the allow rules after it, the header on the public route, the header removed from every target and from the A2A route.
2. Hook tests (RED first): `crates/sekisho-hooks/tests/limits.rs` (16 tests) and `tests/cache.rs`.
3. Store tests (RED first): `crates/sekisho-store/tests/key_limits.rs` (13 tests).
4. RED runs seen in WSL2 before any implementation (stubs panicked `unimplemented!`):
   - `cargo test --locked -p sekisho-gateway --test render_mcp --test render_a2a`: render_a2a 10 passed / 1 FAILED (`the_clients_credentials_and_sekisho_headers_never_reach_the_agent`: the tools header missing from the removed list); render_mcp 12 passed / 6 FAILED (`the_require_rule_appears_on_no_other_route`, `an_environment_has_a_public_and_an_inner_route`, `every_kind_of_target`, `every_inner_route_has_the_one_require_rule_beside_the_allow_rules`, `the_require_rule_names_no_key_and_reads_only_the_header`, `the_route_removes_the_clients_credentials_for_every_target`). Reason: no require rule and no header existed yet.
   - `cargo test --locked -p sekisho-store --test key_limits`: 0 passed / 13 FAILED, panic `unimplemented!("D337")` in the store's `key_limits.rs`.
   - `cargo test --locked -p sekisho-hooks --test limits`: 0 passed / 16 FAILED, panics at the core and store `unimplemented!` stubs.
5. Implementation:
   - Migration `crates/sekisho-store/migrations/0024_key_limits.sql` (only; 0001-0023 untouched): `env_keys.models text[]`, `entries uuid[]`, `tools_limited uuid[]`, and table `env_key_tools`. NULL means no limit, an empty list means nothing.
   - Core `crates/sekisho-core/src/key_limits.rs`: `TOOLS_HEADER`, `MAX_TOOLS_HEADER` (64 KiB), `safe_tool_name`, `KeyLimits`, `reach` (intersection only: a limit never widens an environment), `tools_header` (`,*,` / `,<target>/*,<target>/<tool>,...,` sorted / `,,`).
   - Store `key_limits.rs` plus `keys.rs` / `agent_keys.rs`: `create_key_limited`, `create_agent_key_limited`, `limits_views`; rotation copies limits; stored tool names are the server's own; a removed catalog entry matches nothing and is shown as `removed`.
   - API: `me/keys` and agent keys take `limits {models, entries, tools}` (unknown fields refused; unreadable entries refused at parse time, then the store's checks, 422 with `limits.*` fields); admin key list shows them; delivery document narrows models, servers, agents, tools and defaults by the key's limits.
   - CLI: `sekisho keys create` and `sekisho agents keys create` take `--models`, `--servers`, `--tools path=t1,t2` (repeatable); `--json` shows `limits`; rotate copies.
   - Hooks: `CachedKey.limits` (boxed, see below), `AuthCache::may_call` (A2A route, card, `ask_*`, `agent_result`, `lost` follow the key), `mcp_reach`, `Decision::ModelNotAllowed` (404 `model_not_found`, "this key may not use model X"), `limits_too_large` (403, audit `key_limits.refused`) over 64 KiB, never truncating.
   - Render (`render/mcp.rs`, `render/a2a.rs`): require rule first on every inner route; the header sent by the hook becomes metadata and is set on the request to the inner route; stripped from every target and from the A2A route.
   - `sekisho-mcp/src/tools.rs`: `sekisho_connect` and `sekisho_agent_result` `readOnlyHint: true`; ask tools `readOnlyHint: false, openWorldHint: true`.
6. e2e `crates/sekisho-e2e/tests/key_limits.rs` (7 tests): see results. The missing-header case (the inner route reached without the header) is NOT tested live: the inner port is private to the agentgateway container. It is covered by render tests only (the rule reads `default(header, "")`, so a missing header leaves only `sekisho`).
7. Docs: `docs/environments-and-keys.md` (new "Narrower keys"), `gateway.md`, `mcp.md`, `api.md`, `cli.md`, `agents.md`. No decision numbers, no private notes.

## Bugs the live e2e found and I fixed (the unit and render tests had all passed)

1. The tools header was in both `remove` and `set` of the public route's transformation. agentgateway applies `set` and then `remove` (`transformation_cel.rs`), so the hook's answer was deleted and every non-Sekisho tool disappeared (`tools/list` returned `200 []`; mcp suite 7+ failures, a2a 1). Fix: the header is no longer in the public MCP route's removed list; the `set` overwrites whatever a client sent. The A2A route keeps it in `remove` (it sets nothing). Render tests updated (`REMOVED` is now 11 entries in `render_mcp.rs`).
2. Inner hop and HTTP/2 (see the finding below): fixed by pinning the inner hop to HTTP/1.1.

## The inner-hop protocol finding

- With the first render, the public route logged `http.version=HTTP/2.0 http.status=431 endpoint=127.0.0.1:3001` for a curl `--http2-prior-knowledge` client and a 60 KiB header, while an HTTP/1.1 client (reqwest) with the same 60 KiB header worked. agentgateway's `backend.rs` (`HTTP::apply`) trusts the client's HTTP version on the upstream hop for a plaintext listener (it forces HTTP/1.1 only behind an HTTPS listener), so an HTTP/2 client got an HTTP/2 inner hop, whose server caps header lists at 16 KiB, and was refused with 431.
- Fix: the public route's backend now carries `"policies": {"http": {"version": "HTTP/1.1"}}`, so the inner hop is always HTTP/1.1. Live check after the change: the same curl HTTP/2 client with a 60 KiB header gets 200 and the right tool list (`HTTPVERSION:2` on the client side, the test prints "the client's request went over HTTP/2").
- Docs state it (environments-and-keys.md). Render test `public["backends"]` asserts the policy.

## Runs (WSL2 Ubuntu, `cargo ... --locked`, final code)

- `cargo fmt --all --check`: exit 0.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: exit 0. Along the way clippy refused three things I fixed: the `Authenticated::Key` large enum variant (I boxed `CachedKey.limits`), and two `assert!` on constants (now `const { assert!(...) }`).
- `cargo test --workspace --locked --no-fail-fast`: 128 suites, 1523 passed, 0 failed, 240 ignored (the ignored are e2e). `git_mode_applies_the_repository` did not fail.
- Audit `bash .claude/skills/auditing-sekisho-docs/audit.sh`: exit 0, "347 of 347 decisions present everywhere expected" (no new decision; the PERSONAL DETAIL lines and the `.private` link lines it prints were there before).
- e2e, fresh stack (`docker compose -f e2e/docker-compose.yml up -d --build --wait`, which built fine in WSL, no offline vendor needed), each suite once on the final code, then `down -v`:

| Suite | Result |
|---|---|
| key_limits | 7 passed, 0 failed (7.83 s) |
| mcp | 30 passed (164.24 s) |
| agents | 2 passed |
| a2a | 18 passed (89.17 s) |
| e2e | 28 passed (198.05 s; includes `hooks_add_under_5ms_median`, passed) |
| delivery | 13 passed (439.74 s) |

  Earlier passes of the same suites on code before the HTTP/1.1 fix also passed (mcp 30, a2a 18, e2e 28, delivery 13, agents 2); the final run above is the one to trust.
- `git diff --stat Cargo.lock`: empty (no new dependency). No CRLF in any changed file. No stack, container or cargo process left running; I stopped the background waiters I had started by task id.

## What the key_limits e2e proves live

A limited key's `tools/list` shows only its tools; `tools/call` on a hidden tool is -32602 and the mock server's `/mcp-requests/{name}` shows it never arrived; a key limited to one server cannot call another server's tool (-32603, "failed to send message": the target is not routed at all; never reaches the upstream); a client-sent `x-sekisho-mcp-tools` is overwritten and never reaches an upstream; prompts, resources and tasks of a tool-limited server are left out of lists and `prompts/get`, `resources/read`, `tasks/*` never reach that server; a key limited to one model gets 404 `model_not_found` for another model of its environment while an unlimited key still reaches both; a key limited to one A2A agent cannot call another on the route or the card; a header of 574 names (60 KiB) works over HTTP/1.1 and HTTP/2; creation past 64 KiB is 422 with `limits.tools`.

## Deviations from the brief and why

- `resources/list` and `prompts/list` fan out to every server including a tool-limited one (agentgateway filters the answers). So "a prompt/resource/task on a tool-limited server refused" is proven for the calls that name one (`prompts/get`, `resources/read`, `tasks/*`) and for the lists' results, not for the list requests themselves reaching the server. mcp.md says exactly that.
- A server the key may not reach answers -32603, not -32602 (the unknown-tool code is for a tool of a listed server the key left out). Both are errors and neither reaches the server. gateway.md says so.
- Entries are shown in the order given (not sorted) in the create answer and the list; tests adjusted, docs say "in order".
- Boxed `CachedKey.limits` (clippy `large_enum_variant`).
- Changed `crates/sekisho-cli/tests/env_and_keys.rs` line 251: the test took `token.rsplit('_').next()` as the secret, but the secret is base64url and can itself hold `_` (about half of all keys), so the "listed does not contain the secret" assertion could hit a one- or zero-character string. It now takes the third `_` part. The same pattern remains in `crates/sekisho-cli/tests/agents.rs:174` (not mine, left alone; it can fail the same way, rarely).
- The e2e `limited_key` helper omits `limits` for a null value; the API itself does not accept `"limits": null` (400), by design of `LimitsInput` (absent means no limit).

## Concerns / not verified

- The missing-header live case is not tested (inner port is private); render tests cover the rule.
- The `a_task_still_working_is_fetched_with_agent_result_even_on_another_replica` mcp test failed once in an early run (body None) and passed in every later one: treat as flaky, not investigated.
- Task 6's "linked A2A agent listed without Call" was left alone, as instructed.
- The `$$` in the rendered regex (`{1,128}$$`) is the existing config escape; not changed.

## For tasks 8, 9, 10

- On agentgateway, `transformations.request` applies `set` before `remove`: never list a header you also set.
- A new header read by the inner route must be set on the public route and, if a coding tool or server should never see it, removed at every target (`requestHeaderModifier.remove` on each target, and on the A2A route's transformation); the public route's `remove` is for headers it does not set.
- Anything carried to the inner route in a header should stay under the 64 KiB cap logic (`MAX_TOOLS_HEADER`); the inner hop is now pinned to HTTP/1.1 in `render/mcp.rs` (public route backends).
- Limits are on the key, read from `CachedKey.limits` (boxed). `AuthCache::may_call` is the one A2A gate; `AuthCache::mcp_reach` is the one MCP gate; delivery narrows in `api/delivery.rs` (`narrowed`).
- `LimitsInput` has `deny_unknown_fields`; add a field there, in the store's `LimitsSpec`/`LimitsView`, and in the CLI's `LimitFlags`.
- e2e tests: create `mock-model-b` with `ensure("/api/v1/models", ...)` before using it; list requests fan out; `key_limits.rs` has a small MCP client and `curl_h2_tools_list` (curl `--http2-prior-knowledge`).

## Files

New: `crates/sekisho-core/src/key_limits.rs`, `crates/sekisho-store/migrations/0024_key_limits.sql`, `crates/sekisho-store/src/key_limits.rs`, `crates/sekisho-store/tests/key_limits.rs`, `crates/sekisho-hooks/tests/limits.rs`, `crates/sekisho-e2e/tests/key_limits.rs`.
Changed: `sekisho-cli` (`commands.rs`, `commands/agents.rs`, `commands/keys.rs`, `tests/env_and_keys.rs`), `sekisho-core/src/lib.rs`, `sekisho-gateway` (`render/a2a.rs`, `render/mcp.rs`, `tests/render_a2a.rs`, `tests/render_mcp.rs`), `sekisho-hooks` (`a2a_guard.rs`, `authz.rs`, `cache.rs`, `extproc.rs`, `tests/cache.rs`), `sekisho-mcp` (`src/tools.rs`, `tests/tools.rs`), `sekisho-server` (`api/agent_keys.rs`, `api/delivery.rs`, `api/keys.rs`, `api/me.rs`, `main.rs`, `tests/agents.rs`, `tests/delivery.rs`), `sekisho-store` (`agent_keys.rs`, `keys.rs`, `lib.rs`), `docs/` (`agents.md`, `api.md`, `cli.md`, `environments-and-keys.md`, `gateway.md`, `mcp.md`).

# Fix round 1 (Opus review: no Critical, two Important, ten minors)

Nothing was committed or staged; the tree is for the coordinator to commit.

## Important 1: an environment edit past 64 KiB is refused

What grows a limited key's header after the key is made: a server added to an environment (a key with no `entries` gets `<target>/*,` for it), a server's `tools` allow-list dropped (a key's longer list was cut by it), a toolkit version that brings servers, a removed server that comes back, a quarantine lifted. The wrong `header_size` comment ("the most of any time ... only cut it") is rewritten to say this.

Built (store, `crates/sekisho-store/src/key_limits.rs`): `over_cap(conn, environments)` loads the live (non-revoked) keys that limit servers or tools, their tool lists, the environment's servers as delivered now, and counts keys whose header would pass `MAX_TOOLS_HEADER`; `environments_listing(conn, entry)` finds the environments that list an entry directly or through a toolkit's applied version; `refused(&over)` writes the audit event `key_limits.refused` (environment, keys, limit) and the message ("this would make the list of tools of 1 key of team more than the 64 KiB a key's tools may take; narrow those keys' tool lists or revoke them first").

Every writer of environments and of entries that environments deliver, and what each now does:
- `upsert_environment` / `create_environment` / `apply_git_environment` (all `save_environment`): after the write, in the same transaction, `over_cap`; over: 422 `mcp_servers` with the message, rolled back. `check_environment` (Git mode's proposals before they reach GitHub) now goes as far as the write and rolls back, so it answers as a save would. Git mode's apply keeps its per-file refusal report: that file's environment is refused with the same field error and stays as it was; the others apply.
- `apply_in` (catalog sync apply, `catalog/syncs.rs`): a toolkit update, or a removed MCP server returning, that would take a live key over keeps its last version (or stays removed) and is listed in `refused` with the same reason plus "the last version stays" (the pattern of the instructions limit).
- `lift_quarantine` (`catalog/entries.rs`): for a server or toolkit, refused 422 on `quarantine`; the entry stays quarantined.
- Not writers that can grow it: `set_git_paths_missing`, `set_environment_owner`, `delete_environment`, source deletion (they only shrink or don't touch servers/tools).
The request-time 403 `limits_too_large` stays as the fail-closed backstop.

RED (before the fix, the three source files `environments.rs`, `catalog/syncs.rs`, `catalog/entries.rs` restored to HEAD): `cargo test -p sekisho-store --locked --test key_limits` in WSL2: 13 passed, 5 failed, the five new ones (`a_save_that_adds_a_server_past_a_keys_cap_is_refused`, `a_save_that_drops_a_tool_list_past_a_keys_cap_is_refused`, `a_toolkit_version_that_takes_a_key_past_its_cap_keeps_the_last`, `a_server_that_returns_past_a_keys_cap_stays_away`, `a_server_whose_quarantine_is_lifted_past_a_keys_cap_stays_quarantined`), each failing on "expected an error, got Ok" or "not refused" (log `~/logs/fix1-red-store.log` in WSL). GREEN after: 18 of 18. The e2e step was written with the fix already in; its RED was not run separately (the store RED covers the logic; the e2e proves the API answer and that the environment is unchanged).
e2e step "an edit past 64 KiB is refused" is in `a_60_kib_header_works_and_one_past_64_kib_is_refused`: a key 4 bytes under the cap with `alpha` and `beta`; adding `gamma` (PUT) is 422 naming `mcp_servers`, 64 KiB and "1 key of <env>"; the environment still doesn't list `gamma`.
Docs: `environments-and-keys.md` (the three places the cap is kept, what each edit does), `catalogs.md` (apply and quarantine), nothing about decision numbers.

## Important 2: resources, prompts and tasks of a tool-limited server

`prompts_resources_and_tasks_of_a_tool_limited_server_are_refused` is rewritten. An unlimited key of the same person lists resources (`alpha+mock://readme`, `beta+mock://readme`), reads alpha's, gets alpha's prompt and subscribes; the limited key reads beta's resource (control) but its `prompts/get`, `resources/read` and `resources/subscribe` for alpha are errors with no result. Alpha's request log has exactly one `prompts/get`, exactly one `resources/read` (the unlimited key's), `resources/subscribe` only as many as the unlimited key sent, and no `tasks/`.
Tasks: not made real. The mock makes an MCP task only for a client of 2026-07-28 (the `io.modelcontextprotocol/tasks` extension), and the gateway does not pass that era to a server in a session, so there is no real alpha task id to try; `tasks/get` of an id the gateway can't route is -32603 even for the unlimited key. The test comment says so and names the render test (`render_mcp.rs`, the `mcp.task` rule needing `<target>/*,`) as what holds the task claim. mcp.md says tasks are refused by name; coverage for tasks is by render test only.

## Minors

1. `rsplit('_')` secrets: fixed in `sekisho-cli/tests/agents.rs`, `sekisho-hooks/tests/agent_keys.rs`, `sekisho-server/tests/agents.rs` (two) and `people.rs`; all now `splitn(3, '_').nth(2)`. No `rsplit('_')` remains in the repo.
2. `"limits": null`: `limits` is `Option<LimitsInput>` in `api/me.rs` and `api/agent_keys.rs`; null or absent is no limit. Tested in `delivery.rs` (`limits_on_a_key_are_checked_shown_and_marked_removed`, a key made with `"limits": null` shows all three kinds null). The e2e `limited_key` helper still omits the field for Null (harmless).
3. `narrowed` (`api/delivery.rs`) returns `None` for a tool-limited server with no tool in common with the environment's (and for an empty tool list), so the delivery leaves it out as the hook does, and `endpoint()` no longer counts it. The old test that expected "delivered with none" is replaced by tests for: left out and endpoint still there because of `issues`, empty list, and no endpoint when it was the only server.
4. docs/mcp.md and docs/environments-and-keys.md now say a tool of a listed server the key left out is -32602, a server outside `entries` is -32603, and `prompts/list` / `resources/list` still fan out to a tool-limited server with the answers cut down; gateway.md has the list sentence too.
5. Undeclared deviations, recorded here: (a) the over-cap error is `limits_too_large` (403) at request time, and a 422 on `limits.tools` at creation (the brief said `invalid`-style for creation; the field names the cause); (b) answer shapes: `entries` is `[{entry, removed?}]` and `tools` is `[{entry, tools, removed?}]` (the request takes strings and a map); (c) `limits.tools[i]` indexed the sorted keys of a JSON object. Changed (small): field names are now `limits.tools[<path>]` and `limits.tools[<path>].tools[j]`, in the API parse errors, the store's errors, tests and docs. `limits.entries[i]` and `limits.models[i]` stay indexed (arrays, given order).
6. CLI empty lists: `--models none` and `--servers none` (alone) are the empty list; beside other names `none` is a name. `--tools <path>=` was already an empty tool list. Tested (`env_and_keys.rs`: JSON, a key made, shown as `[]`, and the mixed case); cli.md updated; the same flags serve `agents keys create`.
7. Accepted by the brief (an `entries` key that lists a server the environment later drops stays listed as removed); no change.
8. No change.
9. environments-and-keys.md: "how many tools fit depends on their names and the servers' names: about 610 tools with 100-character names fit on a server whose name is 5 characters long". The old "about 570" was off.
10. The commit message is the coordinator's.

## Verification (all in WSL2 `Ubuntu`)

- `cargo fmt --all --check`: clean. `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean (one `type_complexity` fixed with a type alias).
- `cargo test --workspace --locked --no-fail-fast`: 128 suites, 1528 passed, 0 failed, 240 ignored (the first run had one failure, my own new `"limits": null` test reusing a key name; fixed, the delivery suite then passed 13/13; every other suite passed in that run).
- `bash .claude/skills/auditing-sekisho-docs/audit.sh`: exit 0, "347 of 347 decisions present everywhere expected".
- e2e on one fresh stack, each suite once, then `down -v`: key_limits 7/7, mcp 30/30, agents 2/2, a2a 18/18, e2e 28/28, delivery 13/13. e2e and delivery were run although the fix does not touch their paths (they build on the same stack and the delivery `narrowed` change touches the delivery document).
- `Cargo.lock` unchanged, no new dependency, no CRLF, no migration (0024 stays the last).
- Left behind: nothing. No wait loops, no background tasks, no compose stack; `ps -ef | grep -E "until wsl|sleep"` is empty. Docker Desktop was not running when I started this round (the WSL socket was missing): I started it (the app, no container of the user's touched; `agentic-ai-notes-docs` is the user's and is still running).

## Files changed in this round

`crates/sekisho-store/src/{key_limits,environments}.rs`, `crates/sekisho-store/src/catalog/{syncs,entries}.rs`, `crates/sekisho-store/tests/key_limits.rs`, `crates/sekisho-server/src/api/{me,agent_keys,keys,delivery}.rs`, `crates/sekisho-server/src/main.rs`, `crates/sekisho-server/tests/{delivery,agents,people}.rs`, `crates/sekisho-cli/src/commands/keys.rs`, `crates/sekisho-cli/tests/{env_and_keys,agents}.rs`, `crates/sekisho-hooks/tests/agent_keys.rs`, `crates/sekisho-e2e/tests/key_limits.rs`, `docs/{catalogs,cli,environments-and-keys,gateway,mcp}.md`.
