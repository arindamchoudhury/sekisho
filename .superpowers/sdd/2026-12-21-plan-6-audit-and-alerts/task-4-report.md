# Plan 6, Task 4: what extAuthz sees

Model: `claude-sonnet-5-6` (Sonnet 5.6). BASE `b3c690e`, branch `main`. Nothing committed, staged or pushed.

## What was built

- `sekisho_core::coding_tool`: `parse_tool` (name, version by that tool's User-Agent pattern, session) and `clean_user_agent`.
- `sekisho_core`: `PEER_HEADER`, `TOOL_VERSION_HEADER`, `SESSION_HEADER`.
- `sekisho_hooks::context` (new): `RequestContext` and `request_context` (tool, User-Agent, client address through trusted proxies, trace ID, route).
- `extAuthz` hook: builds the context for every request; an allowed answer carries `x-sekisho-tool`, and `-tool-version` and `-session` when known. One `debug` line with tool, version, client address and route, on the target `sekisho_hooks::context`, enabled only in the `e2e` feature build. No test-only endpoint.
- `HooksState.trusted_proxies`, from `SEKISHO_TRUSTED_PROXIES`.
- Renderer (model, MCP public, A2A call and card): `addRequestHeaders x-sekisho-peer: source.address`; the six client headers in `includeRequestHeaders`; `extauthz.tool`, `tool_version`, `session` metadata (the last two `default(..., "")`, because agentgateway logs an error for a metadata expression that fails); `x-sekisho-peer`, `-tool`, `-tool-version`, `-session` in the `remove` lists of the model, MCP public and A2A call routes.

## TDD evidence (WSL2)

RED, before the implementation, `cargo test <package or test> --no-fail-fast`:

- core `coding_tool`: `error[E0432]: unresolved imports sekisho_core::coding_tool::clean_user_agent, parse_tool`
- hooks `context`: `error[E0432]: unresolved import sekisho_hooks::context` (and `ipnet`)
- hooks `authz`, `a2a`: `error[E0560]: struct HooksState has no field named trusted_proxies`
- gateway `render`: 27 passed, 3 failed (`client_headers_never_choose_the_environment`, `client_credentials_are_removed_before_the_provider`, `spend_is_charged_to_the_key_extauthz_verified`); `render_a2a`: 10 passed, 2 failed; `render_mcp`: `an_environment_has_a_public_and_an_inner_route` failed

GREEN, `cargo test -p sekisho-core -p sekisho-hooks -p sekisho-gateway -p sekisho-mcp --no-fail-fast`: exit 0, 621 passed, 0 failed, 1 ignored. (A first GREEN attempt failed only in database tests because Docker Desktop was stopped; I started it and reran.)

The e2e tests had no separate RED run.

## A bug of my own, found by e2e and fixed

First e2e run: `hosts` 20/21 and `mcp` 29/30 failed with "the hook logged no ... request of Claude Code"; `a2a` 18/18 passed. The cause was not the headers: of 5 probe requests answered by the hook, the server logged 3 (the gateway's log showed all 5 as `ExtAuth`). I had moved `main.rs` from `fmt().with_max_level(INFO)` to a per-layer `Targets` filter (`with_filter`). With the filter global (`registry().with(fmt::layer()).with(levels)`), 6 of 6 probes and then all suites were logged. My inference, not verified: per-layer filter state is disturbed by a dependency's `enabled()` probe. If so, the first version could also have lost `info` lines in release builds. Nothing shipped with it.

## Checks

| Check | Result |
|---|---|
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy -p sekisho-server --all-targets --features e2e -- -D warnings` | clean |
| `cargo test --workspace` | 1682 passed, 0 failed, 251 ignored |
| `validate.sh` v1.8.1, golden `basic.yaml` | VALID |
| `validate.sh` v1.8.1, the e2e stack's live config (model, MCP, A2A routes) | VALID; with `addRequestHeaders` misspelled: ERROR (the check bites) |
| e2e `hosts`, final code, fresh stack | 21 passed |
| e2e `mcp`, final code | 30 passed |
| e2e `a2a`, final code | 18 passed |
| Gateway log: expression errors for `tool`, `tool_version`, `session` | none |

There is no e2e suite named `models`; `hosts` owns the model route (D227), so the model assertion is there. After the final e2e run the only source change is the wording of one comment in `main.rs`. The stack was brought down with `down -v`.

I started Docker Desktop (it was stopped) and left it running.

## Files changed

- `crates/sekisho-core/src/{coding_tool.rs, lib.rs}`, `tests/coding_tool.rs` (new)
- `crates/sekisho-hooks/src/{context.rs (new), authz.rs, lib.rs}`, `Cargo.toml` (`ipnet`), `tests/{context.rs (new), authz.rs, a2a.rs, agent_keys.rs, delegated.rs, limits.rs, readonly.rs}`
- `crates/sekisho-gateway/src/render/{mod.rs, mcp.rs, a2a.rs}`, `tests/{render.rs, render_mcp.rs, render_a2a.rs, golden/basic.yaml}`
- `crates/sekisho-server/src/main.rs`
- `crates/sekisho-mcp/tests/common/world.rs`
- `crates/sekisho-e2e/{src/lib.rs, tests/hosts.rs, tests/mcp.rs, tests/a2a.rs}`
- `Cargo.lock` (one line: `ipnet` for `sekisho-hooks`; no new package)

No change to `a2a_mcp` or `mcp_guard` hooks was needed: the `extAuthz` answer for every route is built in `authz.rs`, so the plan's `a2a` and `mcp_guard` files are untouched.

## Docs

- `docs/gateway.md`: the headers removed before the provider, MCP server or agent; what the hook reads and from where; the tool never decides access, budgets or prices; nothing is recorded yet.
- `docs/running.md`: `SEKISHO_TRUSTED_PROXIES` also applies to requests through the gateway.

## Self-review

- The hook decides nothing from the context; tool headers are only answered on 2xx.
- The log line holds no credential, User-Agent, session or other header. The server log had no key or session value on those lines.
- No CRLF in the changed files.
- A header sent twice says nothing (`X-Forwarded-For` excepted); a tool header sent twice is `other`.
- The session is taken from whichever of the two session headers is well formed, whatever the tool (my reading of D228).

## Concerns

1. **Codex versions are not read from `codex exec` or, probably, the TUI.** `codex exec` 0.169.0 in the tools image sent `User-Agent: codex_exec/0.169.0 (...)`, captured on a local listener; the binary also holds `codex-tui`. The brief's pattern is only `codex_cli_rs/`, so the version is none. Suggested: accept `codex_exec/` and `codex-tui/` for `codex` too (one match arm, one test, the docs' example). I did not change it: the brief's values are to be used verbatim. `QwenCode/<version>` is confirmed in Qwen Code's package.
2. Pre-existing, not changed: the model route does not remove a client's own `x-sekisho-key`, `-person` or `-subject` before the provider; no route can remove an `x-sekisho-*` name Sekisho doesn't use, though `docs/a2a-agents.md` says every `x-sekisho-*` header is removed.
3. Pre-existing: agentgateway logs an `error` for every A2A call whose hook answer has no `x-sekisho-caller` (the `caller` metadata expression, 44 in the e2e run).
4. Pre-existing, relevant to D357: agentgateway's own access log records the query string, so a key sent as `?key=sek_...` (refused by Sekisho) is written there in full.

## Fix round 1

Model: `claude-sonnet-5-6`. Nothing committed or staged; HEAD is still `b3c690e`.
Concerns 1 and 2 above are fixed by this round.

### What changed

1. **Every `X-Forwarded-For` line reaches the hook.** Checked at tag
   `sekisho-v1.8.1-2`: `includeRequestHeaders` copies with `headers().get`
   (the first line only, `ext_authz.rs` about 784-798, `http/mod.rs` about
   441-452). `addRequestHeaders` removes the header when its expression fails
   (`apply_header` with `None`), and does not log it. `request.headers.join()`
   joins with `,`; `raw_values` is `None` for an absent header or a line that
   isn't UTF-8 (`cel/types.rs` about 2035-2053). So every hook route (model,
   MCP public, A2A call and card) now adds
   `x-forwarded-for: request.headers.join()["x-forwarded-for"]`
   (`with_client_address`), and the header left `includeRequestHeaders`.
2. **Found while doing 1, and fixed.** Once the lines are one value, the hook's
   `to_str` per line meant one non-ASCII byte in a client's own entry made the
   whole value unreadable, so the address recorded was the proxy's. The hook now
   reads the value lossily, so only that entry is bad (`context.rs`, test in
   `tests/context.rs`).
3. **Codex versions:** `codex_exec`, `codex-tui` and `codex_cli_rs` are
   accepted. Test rows, the `docs/gateway.md` example, and the Codex row of
   section 3 in `.private/research/coding-tool-attribution.md`.
4. **`request_context` doc comment:** says the gateway passes on only the first
   line of a repeated header, and `X-Forwarded-For` with all its lines.
5. **One list of Sekisho's header names** (`SEKISHO_HEADERS`, 13 names) and
   `removed_headers(others, sets)` for the model, MCP public and A2A call
   routes. Each route leaves out only what it sets itself: the model route
   `-env`; MCP `-subject`, `-mcp`, `-instructions`, `-mcp-tools`; A2A
   `-caller`. The docs now say Sekisho's own headers, not every `x-sekisho-*`.
6. **E2E:** `hosts` sends all 13 names and its doc comment says what that
   shows. `FORGED_CONTEXT` now has two `X-Forwarded-For` lines, and
   `hook_saw_claude_code` asserts `client=203.0.113.9` (the second line).
   `e2e/docker-compose.yml` sets `SEKISHO_TRUSTED_PROXIES` to the RFC 1918
   ranges, so the gateway's peer counts as a proxy.

### RED (WSL2, before the implementation)

| Command | Result |
|---|---|
| `cargo test -p sekisho-core --test coding_tool` | 5 passed, 1 failed (`each_tool_gives_its_version_from_its_own_user_agent`) |
| `cargo test -p sekisho-gateway --test render` | 27 passed, 3 failed (`client_headers_never_choose_the_environment`, `client_credentials_are_removed_before_the_provider`, `spend_is_charged_to_the_key_extauthz_verified`) |
| `cargo test -p sekisho-gateway --test render_a2a` | 10 passed, 2 failed (`the_hook_reads_the_coding_tool_on_both_routes`, `the_clients_credentials_and_sekisho_headers_never_reach_the_agent`) |
| `cargo test -p sekisho-gateway --test render_mcp` | 16 passed, 2 failed (`an_environment_has_a_public_and_an_inner_route`, `the_route_removes_the_clients_credentials_for_every_target`) |
| `cargo test -p sekisho-hooks --test context` (change 2) | 6 passed, 1 failed: `Some(10.0.0.1)` for `Some(203.0.113.9)` |

The new e2e address check was not run against the old renderer (each suite runs
once). By construction it tells the cases apart: first line only gives
`7.7.7.7`, the forged peer gives `6.6.6.6`.

### GREEN and checks (WSL2)

| Check | Result |
|---|---|
| `cargo test -p sekisho-core -p sekisho-hooks -p sekisho-gateway -p sekisho-mcp --no-fail-fast` | 620 passed, 1 failed (the flaky test below), 1 ignored |
| `cargo test -p sekisho-hooks --test authz a_verified_token_is_not_verified_twice`, 5 runs | passed 5 of 5 |
| `cargo test -p sekisho-hooks --test context` (after change 2) | 7 passed |
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings`, and `-p sekisho-server --features e2e` | clean |
| `cargo test --workspace --no-fail-fast` | 1682 passed, 0 failed, 251 ignored |
| `validate.sh` on the golden and the live e2e config | VALID both; `addRequestHeadersX` in a copy errors |
| `cargo test -p sekisho-e2e --test hosts -- --ignored --test-threads=1` (fresh stack) | 21 passed |
| the same for `mcp` | 30 passed |
| the same for `a2a` | 18 passed |
| gateway log after e2e | no line names `x-forwarded-for`; the only expression errors are the 44 earlier `No such key: x-sekisho-caller` |

The stack is down (`down -v`).

### Concerns

1. **A flaky test from plan 5b, not changed.** `a_verified_token_is_not_verified_twice`
   (`sekisho-hooks/tests/authz.rs`) forges a token by replacing its last
   character with `x`. An ES384 signature's last character already is `x` about
   1 time in 64, and the "forged" token then gets 200. Failed once here. Fix:
   use another character when the last one is `x`.
2. **A line that isn't UTF-8 still drops the whole header** at the gateway, so
   the hook records the connected address (the proxy's, behind a trusted one).
   A client can hide its own address that way, not choose another. The docs say
   so.
3. Concerns 3 and 4 of the first round (the `caller` metadata error lines, and
   keys in query strings in agentgateway's access log) still stand.
