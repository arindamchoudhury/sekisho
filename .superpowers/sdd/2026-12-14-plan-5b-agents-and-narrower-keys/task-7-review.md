# Plan 5b Task 7 review: keys narrower than their environment (D337, D338)

Reviewed: commit `0285277` against `c242660` (the review package diff, 39 files), with focused checks in the tree and in the fork worktree `../agentgateway-sekisho` (`ac3c24da`, tag `sekisho-v1.8.1-2`). Read-only. No cargo, no docker.

### Spec Compliance

Mostly ✅. One part of the brief was dropped without being mentioned (❌ 1), and one e2e claim is only partly backed by its test (❌ 2).

- ✅ Migration 0024 only (`crates/sekisho-store/migrations/0024_key_limits.sql`). `models text[]`, `entries uuid[]` and `tools_limited uuid[]` are NULL for "no limit". `env_key_tools` has the safe-name CHECK, `ON DELETE CASCADE` and the PK. `key_id` is `text` because `env_keys.id` is text. No `entry_id` FK, on purpose: a removed entry matches nothing.
- ✅ The `require` CEL (`crates/sekisho-gateway/src/render/mcp.rs:252-282`, asserted verbatim at `tests/render_mcp.rs:1539-1551`) is section 1.3's rule with `H` written as `default(request.headers[...], "")`. It sits on every inner route, comes first, and is identical across environments. The allow rules are unchanged.
- ✅ Header handling (checked in the fork):
  - `transformation_cel.rs` applies `set` (overwrite via `HeaderMap::insert`, which drops every duplicate) and then `remove`.
  - A `set` whose CEL fails or yields nothing removes the header (`http/mod.rs:173-176`).
  - An empty string is set as an empty value, which the rule reads as `""`, so only `sekisho` passes.
  - So a client copy never survives on the public MCP route, whether the hook sends a value or not. Dropping the header from the public route's `remove` list was correct.
  - The hook always writes a value on `Decision::Mcp`: `,*,` for sessions and for keys with models-only limits, and never empty. See `authz.rs` `set(&mut headers, "x-sekisho-mcp-tools", &tools)`.
  - It is removed at `own_target`, at every `target()`, and on the A2A call route.
  - Task 6's `x-sekisho-caller` is `set` only and is not in the A2A `remove` list, so it is not broken (`render/a2a.rs:119-147`).
- ✅ `require` semantics in the fork: `validate()` denies if any `require` is false (`http/authorization.rs:254-272`). `eval_bool` treats errors as false, so the rule fails closed.
- ✅ Spellings checked against the rule:
  - Tokens are comma-delimited on both sides, so prefix collisions (`a/b` vs `a/b2`, target `a` vs `a-x`) cannot match.
  - Tool names must match the safe set in both the store and the CEL, so `,` and `/` cannot be injected.
  - Targets are Sekisho's own names (`[a-z0-9-]`, `name-source`), and `sekisho` is always renamed away (`store/src/mcp/names.rs`).
  - `*` cannot be a target or a tool name, so `,*,` appears only for no limit.
  - Header names are case-insensitive, and the single value comes from `insert`.
- ✅ Backend `policies.http.version: "HTTP/1.1"` is valid for the fork: `types/backend.rs` `HTTP.version` uses `http_serde::option::version`, and the schema `HTTP.version` is a string. The live e2e loaded it, and an HTTP/2 client with a 60 KiB header got 200. The inner hop was already HTTP/1.1 for HTTP/1.1 clients, so streaming and the MCP session fixes see no change for them. The mcp, a2a, e2e and delivery suites passed on the final code.
- ✅ Intersection (`sekisho-core/src/key_limits.rs:497-570`):
  - A limit only narrows.
  - Unsafe names are skipped, and a tools-limited entry whose names are all unsafe, or have no overlap, is dropped.
  - Output is sorted through `BTreeMap`/`BTreeSet`.
  - `None` and `[]` are kept apart in the store, the API and the CLI JSON.
  - The store refuses tools for an A2A entry, or for an entry outside `entries`.
- ✅ Enforcement points:
  - Model route: `ModelNotAllowed` → 404 `model_not_found`, decided after access is proved.
  - A2A route and card: `may_call` (`cache.rs:348-358`) gives the same 404 body as an unknown agent.
  - `tools.rs` `agents()`, `agent_result` (through `agents()`), `lost()`, and `tasks/*` (through `gone` → `lost`) all go through the one `may_call`, and the key always comes from the subject.
  - `A2aStream::ended` now carries the key (`a2a_guard.rs:106-110`, `extproc.rs`). An unknown key fails closed.
  - Delivery narrows models, defaults, servers, agents and tools.
  - Kept instructions are filtered to the reached targets.
- ✅ Sessions stay unlimited. People's keys and agents' keys both take limits. Agent-key rotation copies them in the same transaction (`agent_keys.rs:296-300`). People's keys have no rotation, and the docs say "make a new key". Every key read path calls `fill_tools` (`keys_with_owners`, the auth snapshot), and a missed path would fail narrow, not wide.
- ✅ Store: each key and its tool rows are written in one transaction, with limits resolved after the insert, so an error rolls the key back (tested). All SQL is bound. Field errors are per index.
- ✅ Tool annotations: `tools.rs:336-348`. Sekisho's own tools are only `ask_*`, `agent_result` and `connect`, so no other tool is mislabelled.
- ✅ No new dependency, and the files changed include no `Cargo.toml`.
- ❌ **The 64 KiB refusal on an environment change** (brief: "when a key is created and when an environment's tool list changes, with an audit event"; e2e step: "an edit past 64 KiB is refused"; design 9.5: "an edit that would make the header past 64 KiB is refused"). Only key creation refuses (`store/src/key_limits.rs:236-258`). `header_size` is used nowhere else (grep: `MAX_TOOLS_HEADER` and `header_size` appear only in core, authz and store `key_limits`). See Important 1.
- ❌ **e2e "a resource or task on a tool-limited server is refused"** is not really exercised. See Important 2.
- ⚠️ I couldn't verify `validate.sh`: the report doesn't say it was run. The live e2e load is stronger evidence. The missing-header case on the inner route is covered only by render tests. That is acceptable, because the inner port is private and the default and fail-closed behaviour is verified above from source.

### Strengths

- The two live findings are real and well handled:
  - agentgateway's set-then-remove order: dropping the header from the public route's `remove` would otherwise have deleted the hook's answer.
  - The plaintext HTTP/2 inner hop's 16 KiB header cap: fixed with a backend version pin, proven with a curl HTTP/2 client and recorded in docs and in the hand-off notes for tasks 8-10.
- It fails closed everywhere I looked:
  - an unknown key in `may_call`;
  - a failed `set`;
  - a missing header;
  - an unsafe name;
  - an empty overlap;
  - over-cap at request time (refused and audited, never truncated);
  - a missing `fill_tools`, which only narrows.
- One helper (`may_call`) serves the route, the card, the tools, `lost`, tasks and running streams. One `mcp_reach` serves the endpoint.
- The tests bite:
  - The render tests assert the exact CEL.
  - The hook tests cover `null` vs `[]`, removed and re-added entries, and the same-name entry from another source.
  - The e2e "hidden tool never reaches the server" check proves the escaped-JSON log format with a positive `echo` assertion, so its negatives are not vacuous.
  - The header-strip e2e reads both the server's own `whoami` and the mock's request log.
- The CLI test fix at `env_and_keys.rs:251` is right: key IDs are base32 with no `_`, while the secret is base64url and may contain `_`.

### Issues

#### Critical

None.

#### Important

1. **An environment edit that pushes a key past 64 KiB is not refused** (`crates/sekisho-store/src/key_limits.rs:109-118, 236-258`; the environment write paths are unchanged).
   - **What's wrong:** The brief, the design (9.5) and research 1.2 ("checked when a key, grant or allow-list changes and refused there") all require refusing the edit, with an audit event.
   - **How the size can grow:** A key's header grows after creation when:
     - an environment drops a server's `tools` allow-list (creation measured the header with that list applied, so `header_size`'s "the most of any time" comment is wrong);
     - an environment adds servers (each adds `<target>/*,` for a key with tools limited and no `entries`).
   - **What happens today:** The only guard is the request-time 403 `limits_too_large`. It fails closed and never truncates, so there is no security hole. But an admin's environment edit silently breaks limited keys at their next MCP request with no warning. The report doesn't list this as a deviation and says only "creation past 64 KiB is 422".
   - **Fix:** In `upsert_environment` (and Git-mode apply, which writes environments), recompute `header_size` for every limited key of the environment against the new server list. Refuse with a 422 naming the cap and the number of keys affected, and emit `audit` `key_limits.refused`. Add the e2e "an edit past 64 KiB is refused" step. Alternatively, get the user's ruling to accept the request-time refusal instead, then record it in design 9.5 and section 14 and in the docs.
2. **The e2e `prompts_resources_and_tasks_of_a_tool_limited_server_are_refused` asserts nothing for resources, and little for tasks** (`crates/sekisho-e2e/tests/key_limits.rs:1029-1050`).
   - **Resources:** The test never sends `resources/read` or `resources/subscribe`, so the check that neither reached alpha passes vacuously.
   - **Tasks:** `tasks/get` with the made-up ID `t-1` would fail for any caller, so it proves nothing about the tool-limited target.
   - **The claim:** The report states `resources/read` and `tasks/*` "never reach that server".
   - **Risk:** The real-world risk is low. The CEL is asserted verbatim, and the prompt case, which uses the same `has(mcp.prompt) && contains(target/*)` shape, is proven live. But the brief's e2e line is unproven for two of its three kinds.
   - **Fix:** Take alpha's resource URI from an unlimited key's `resources/list`. Show that the unlimited key can read it and the limited key is refused, and that alpha's log shows a single `resources/read`. For tasks, use a real alpha task ID (for example from a task-augmented call by an unlimited key of the same person), or say in the test that task coverage is by render test only.

#### Minor

1. **Flaky secret check in another test** (`crates/sekisho-cli/tests/agents.rs:174`). It still uses `token.rsplit('_').next()`, which can yield a 0-2 character fragment and fail spuriously. Use the same `splitn(3, '_').nth(2)` fix.
2. **`"limits": null` returns 400** (`crates/sekisho-server/src/api/keys.rs` `LimitsInput`, used non-optionally in `me.rs` and `agent_keys.rs`). The docs say "Left out or `null` is no limit", which a reader will apply to `limits` itself. Make the field `Option<LimitsInput>` with `null` meaning no limit, or document that `limits` itself must be an object.
3. **Delivery still lists a server the gateway drops** (`crates/sekisho-server/src/api/delivery.rs` `narrowed`). A tool-limited server whose key tools don't overlap the environment's is delivered with `tools: []` and still counts toward the `mcp` endpoint, while the hook drops it from `x-sekisho-mcp`. The gateway still enforces, so nothing leaks, but the document lists a server the key can't reach. Return `None` when the overlap is empty, to match the hook.
4. **Docs contradict each other on the error code.** `docs/mcp.md` and `docs/environments-and-keys.md` say any tool the key can't see is -32602. A server outside `entries` gets -32603, as `gateway.md` correctly says.
   - Also, contrary to the report, `mcp.md` does not say that `prompts/list` and `resources/list` still fan out to a tool-limited server (with the answers filtered).
   - This matches the existing environment-level D258 behaviour, so the exposure is acceptable, but state it in one sentence.
5. **Undeclared deviations from the brief.** All are reasonable choices, but record them:
   - The over-cap reason is `limits_too_large` where the brief said `invalid`.
   - Answers show `entries` as `[{entry, removed?}]` and `tools` as `[{entry, tools, removed?}]`, not the input's shape.
   - `limits.tools[i]` indexes the sorted keys of a JSON object, which the client did not order. `limits.tools["<path>"]` would be clearer.
6. **The CLI can't express an empty list** for models or servers: `--models ""` sends `[""]` and gets a 422. `null` vs `[]` is central to the feature. Consider an explicit form such as `--models none`, or document that empty lists need the API.
7. **The model 404 names the reason** ("this key may not use model X" vs "this environment has no model named X"). This tells a limited key's holder which models the environment lists. The brief and research 1.6 chose this message, so it is acceptable. Note it in section 14 if it should stay.
8. **The model route forwards a client-sent `x-sekisho-mcp-tools`** to the provider. This was already true of every `x-sekisho-*` header there, and it has no effect on limits. Optionally strip `x-sekisho-*` on the LLM route.
9. **Small doc nit:** "About 570 tools with 100-character names fit" is the 60 KiB figure for a 5-character target; it is roughly 610 at 64 KiB. Say "depending on the server's name".
10. **The commit message must be replaced before push.** Commit `0285277` says "The tree does not build yet and none of it is reviewed or tested". Use the brief's `feat: keys narrower than their environment (D337, D338)` (amend or fixup, at the user's yes).

### Assessment

**Needs fixes.** The enforcement is sound and fails closed. I found no way past a limit, no surviving client header and no oracle on the A2A or MCP paths. Two things remain:

- the brief's and design's "refuse an environment edit past 64 KiB" was silently dropped: implement it, or get the user's ruling and record it;
- the e2e resource and task claims need real requests behind them.
