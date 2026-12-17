# Task 8 report: Agents start read-only (D339, D340, D346)

**Status: DONE_WITH_CONCERNS.** Everything in the brief is built and all the required checks pass in WSL2. The concerns are about process (I did not write the tests first), two things deliberately left open, and a few "our call" choices listed below. Nothing is committed, pushed or stashed; all changes are in the working tree.

## What was built

1. **Migration 0025 only** (`crates/sekisho-store/migrations/0025_tool_probes_and_grants.sql`): tables `mcp_tools` (name, digest, description, annotations, `read_only`, `ever_not_read_only` ratchet, `present`, `first_seen_at`), `mcp_tool_probes` (per entry: last probe time, probed URL, claim time) and `agent_tool_grants` (agent, entry, tool, state `requested|approved|refused`, digest approved, requester, decider, times). All foreign keys cascade, so a grant vanishes with its entry or agent. Migrations 0001-0024 are untouched. `Cargo.lock` is unchanged, no new dependency.
2. **Core** (`sekisho-core/src/tool_defs.rs`): `ToolDef`, `from_json`, `read_only(annotations)`, canonical SHA-256 digest of name, description, inputSchema and annotations (sorted keys). `key_limits.rs` gained `AgentReachable` and `agent_reach` (the default plus fresh grants, narrowed by the key's own limits). The 64 KiB `x-sekisho-mcp-tools` header is never cut; past it the request is refused with `limits_too_large`.
3. **Store** (`sekisho-store/src/tool_grants.rs`, `keys.rs`, `mcp/*`): `claim_tool_probes`, `record_probe`, `request_grants`, `approve_grant`, `refuse_grant`, `revoke_grant`, `grants`, `pending_grants`, `probed_tools`, `tool_access`, `entry_owner`. The auth snapshot carries `tool_access` so the hooks need no extra query. Audit events (tracing target `audit`): `tool.first_seen_read_only`, `tool_grant.requested|approved|refused|revoked|stale`, `tool_probe.failed`. No tool descriptions or secrets are logged.
4. **Probe** (`sekisho-mcp/src/probe.rs`, `sekisho-server/src/app.rs`, `main.rs`): `list_tools` (paged, at most 20 pages, 2000 tools, 1 MiB a page) and `probe_tools_due` run in the MCP upkeep tick; each entry is claimed at most once per 10 minutes. Probes send only the entry's own fixed catalog headers, never a person's credential. A failed, oversized or duplicate-named probe stores nothing and leaves the previous good result. Sign-in servers are never probed for agents, so agents get nothing from them. The e2e build has `SEKISHO_E2E_TOOL_PROBE_SECONDS` (5..=3600, feature-gated, in `e2e/docker-compose.yml`, documented in `docs/running.md`); the upkeep interval is `min(30 s, that)`.
5. **Hooks** (`sekisho-hooks/src/cache.rs`): an agent key reaches only default (read-only, never-ratcheted) tools of probed, non-sign-in servers, plus tools with a fresh approved grant (approved digest equals the current digest). A2A entries need a fresh `*` grant (approved digest equals the applied revision digest). A name the agent cannot reach is refused with the same answer as an unknown tool; an A2A entry it may not call answers like an agent that is not there, with no `ask_*` tool. An unknown user fails closed (treated as an agent, `may_call` false). People's keys and sessions are never affected.
6. **API** (`sekisho-server/src/api/agent_grants.rs`): `POST /agents/{name}/grants` (request), `GET /agents/{name}/grants`, `GET /grants/pending`, `POST /grants/{agent}/{kind}/{source}/{entry}/{tool}/approve|refuse`, `DELETE /agents/{name}/grants/{kind}/{source}/{entry}/{tool}`.
7. **CLI**: `sekisho agents grants request|list|revoke`, `sekisho grants pending|approve|refuse`.
8. **Docs** (same change): `docs/agents.md` (new section "What an agent may call", routes, audit), `docs/api.md`, `docs/cli.md` (new `## Grants`), `docs/mcp.md` ("Agents and a server's tools"), `docs/catalogs.md`, `docs/a2a-agents.md`, `docs/environments-and-keys.md`, `docs/running.md`.
9. **Test support**: mock MCP server (`crates/sekisho-testkit/src/mcp_server.rs`, `main.rs`) has modes `annotated`, `many-N-M`, `big-page` and a control endpoint `POST /mcp-tools/{name}` (answers 204) to change a tool's definition.

## Tests written

- `sekisho-core` unit tests for `tool_defs`: 119 passed in the lib run.
- `sekisho-store/tests/tool_grants.rs`: 19.
- `sekisho-mcp/tests/probe_tools.rs`: 8.
- `sekisho-hooks/tests/readonly.rs`: 8.
- `sekisho-server/tests/agent_grants.rs`: 9.
- `sekisho-cli/tests/grants.rs`: 2.
- e2e `sekisho-e2e/tests/agent_readonly.rs`: 2 (the default list and approval flow; a tool that once said it changes things never rejoins the default). The destructive tools `wipe` and `save` are checked with `/mcp-requests/{name}` never to have reached the mock.

## RED runs: not done as the brief asked

I wrote the implementation before the store, mcp, hooks, API and CLI tests, so there are no RED runs to report. Substitute: mutation checks. I applied each mutation to a copy of the tree in WSL (the Windows tree was never mutated), ran the relevant suites, and the copy was restored afterwards. Every mutation was caught by at least one test:

| Mutation | Failing tests |
|---|---|
| ratchet off (`ever_not_read_only` ignored) | store `a_tool_once_not_read_only_never_rejoins_the_default`. The hooks suite did not fail (8 passed): the ratchet lives in the store, so the hooks only see its result. |
| owner check off | store `a_grant_needs_the_owners_or_an_admins_approval`, `refusing_and_revoking_take_a_grant_away`; server `only_the_entrys_owner_or_an_admin_decides_and_others_get_not_found`, `requests_and_decisions_are_audited_without_secrets` |
| own-request check off | store `a_requester_cannot_approve_their_own_request`; server `nobody_but_an_admin_approves_their_own_request` |
| digest not checked | store `approval_stores_the_definition_seen_then_and_a_change_makes_it_stale_until_approved_again`; hooks `an_agent_key_reaches_only_read_only_tools_and_fresh_grants` |
| agents treated as people | 7 of 8 hooks `readonly` tests |
| revoke open to all | server `nobody_but_an_admin_approves_their_own_request`, `a_refused_request_can_be_asked_again_and_a_revoke_takes_any_grant` |
| A2A open to agents | hooks `an_agent_calls_another_agent_only_with_a_fresh_grant_and_otherwise_gets_the_answer_for_one_that_isnt_there`; store `an_a2a_grant_is_for_the_revision_approved` |

Earlier, tests I wrote and then found failing were fixed in code (see Problems below).

## Runs (all in WSL2 Ubuntu, copy of the checkout via rsync)

- `cargo fmt --all --check`: clean.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean (final run, after the last test edits; exit 0).
- `cargo test --workspace --locked --no-fail-fast` (final run after all edits): exit 0, 134 test suites, 1578 passed, 0 failed (ignored e2e tests excluded).
- e2e, stack from `docker compose -f e2e/docker-compose.yml up -d --build --wait`, each suite `-- --ignored --test-threads=1`, `down -v` after:
  - `key_limits` 7/7, `mcp` 30/30, `a2a` 18/18, `e2e` 28/28, `delivery` 13/13: passed in the first pass.
  - `agent_readonly` and `agents` failed in the first pass because of two mistakes in my new test code, not in the product: (a) the mock's `/mcp-tools` answers 204 and I expected 200; (b) in `agents.rs` I asserted nothing had ever reached `plain`, but `ana` had already called it, and I expected `sekisho_agent_result` to be listed for an agent with no grants (it lists nothing, as the mcp test already asserts). I fixed the tests and re-ran on fresh stacks: `agent_readonly` 2/2 passed, `agents` 2/2 passed (after a second fix for (b)). So these two suites ran more than once, only because the tests were wrong.
  - Not run, judged untouched: `catalogs`, `hosts`, `people`, `scale`, `tool_mcp`. This is a judgement, not a run: `tool_mcp` and `catalogs` do go through code I changed (probing and the catalog), so the reviewer may want them run.
- `bash .claude/skills/auditing-sekisho-docs/audit.sh`: exit 0, "347 of 347 decisions present everywhere expected", 0 public docs linking private files. The section 4 "PERSONAL DETAIL" lines for `/home/node` (e2e sources) and `/home/ada` (`docs/cli.md`) were there before and are not from my files.
- `git diff --stat Cargo.lock`: empty. 0 CRs in all changed and new `.rs`, `.sql`, `.md`, `.yml` files. Migrations: only 0025 added.
- Processes: no stray `until wsl`, `sleep` or cargo process; the only running container is an unrelated one (`agentic-ai-notes-docs`, not mine); the e2e stack is down.

## Problems met and how they ended

- A claim bug (an entry with a NULL probed URL counted as moved) fixed in code. The test `probes_are_claimed_once_per_interval` then failed intermittently because claim order is by random UUID; the test now sorts.
- `sqlx` with `format!` SQL does not compile (the repo builds SQL with literals); replaced with a `macro_rules!` inside `concat!`.
- clippy `large_enum_variant` on `Decided`: `Done(Box<Grant>)`.
- Because agent keys now start read-only, existing tests had to change: `sekisho-mcp/tests/tools.rs` (3 agent-key tests, helper `allow_a2a`), `sekisho-hooks/tests/a2a.rs` (`Rig::bot()` requests and approves `*` as admin), e2e `agents.rs` (the bot gets `*` on `plain` via the new API).
- Flaky, not mine: `a_verified_token_is_not_verified_twice` (`sekisho-hooks/tests/authz.rs`) failed once in a loaded batch run, then passed alone (2.66 s), in the full `authz` run (39/39) and in the final workspace run. `git_mode_applies_the_repository` did not fail in the final run.

## Deviations from the brief and "our call" items

- **Entry in API paths** is three segments, `{kind}/{source}/{entry}` (the brief wrote `{entry}`), since an entry is named `kind/source/name`. Request bodies take `entry` as the same string.
- **Extra schema**: `mcp_tools.present/description/first_seen_at` and the `mcp_tool_probes` table. `record_probe` takes the probed `url`; the default and grants count only if the probe's URL equals the server's current URL, and a URL move resets approved MCP grants to `requested` with a `tool_grant.stale` audit event. (our call)
- **Read-only is stricter than the brief**: `readOnlyHint == true` and `destructiveHint` absent or exactly `false`; a non-boolean hint means not read-only. Tool names are capped at 256 bytes and checked; descriptions are stripped of control characters and cut at 500 chars. Duplicate names in a probe make it a failed probe. (our call)
- **Audit names** use dots: `tool.first_seen_read_only` (the brief wrote `tool_first_seen_read_only`).
- **Validation on request** (422): tools already in the default, `*` on an MCP entry, unseen or absent tools, unsafe names; A2A takes only `["*"]` and is refused for an entry that is another agent's address.
- **Who may do what**: a requester cannot approve their own request unless admin (403 for the requester). Only the entry's owner or an admin decides; anyone else gets 404, so there is no existence oracle. Revoke is allowed to someone who can Manage the agent, the entry's owner or an admin, in any state. `GET /grants/pending` shows an owner only the entries they own (an admin sees all). Approval stores the digest seen then, and checks the 64 KiB cap at approval time.
- **Cap**: if a probe grows the default past 64 KiB, that agent key's MCP is refused with `limits_too_large` until narrowed; it is not added to `over_cap`. (our call)
- **Reused `ChangeKind::Agents`** for probes and grants (doc comment updated) rather than a new kind. (our call)
- **Upkeep tick** shortened to `min(30 s, tool_probe_every)`: only matters in the e2e build.
- The brief named a different mock path; the mock is `crates/sekisho-testkit/src/mcp_server.rs`, and the page for catalogs is `docs/catalogs.md`.

## Open items and concerns

- **Delivery narrowing for agents** (`api/delivery.rs`) is not done: a delivered config for an agent is not narrowed by the default. The gateway enforces it, so nothing is exposed, but the listing shown at delivery time can be wider than what the agent can use. Reported as open; Task 9 or 10 should decide.
- `api/me.rs` unchanged.
- No design docs edited and no new decision recorded; the "our call" items above may want an entry in design section 14 at the owner's discretion.
- RED-first not followed (above). The mutation table is the evidence in its place.
- `tool_mcp`, `catalogs`, `hosts`, `people`, `scale` e2e suites not run (above).
- Tool descriptions from servers are untrusted text and are stored; they are shown to owners for approval with control characters stripped and cut at 500 chars, but a human still has to read them.

## What Tasks 9 and 10 must know

- Task 9 (`--as`) can rely on: agents' keys, the default and the grants described above; the grant state is in `agent_tool_grants` and the access snapshot `AuthSnapshot.tool_access`. Nothing in the public docs says `--as` works.
- A call by an agent to an A2A entry needs a fresh `*` grant approved by the entry's owner or an admin; every test and e2e that has an agent call an agent must grant it first (see `allow_a2a` in `sekisho-mcp/tests/tools.rs` and `Rig::bot()` in `sekisho-hooks/tests/a2a.rs`).
- Mock MCP server: `http://mock-model:8000/mcp/{mock}/annotated`; change a tool with `POST {MOCK}/mcp-tools/{mock}` (204); check what reached it with `GET {MOCK}/mcp-requests/{mock}`. In the e2e stack probes run every 5 s.
- New CLI commands are in `docs/cli.md` under `## Grants`; routes in `docs/api.md`.

## Files changed

Created: `crates/sekisho-store/migrations/0025_tool_probes_and_grants.sql`, `crates/sekisho-core/src/tool_defs.rs`, `crates/sekisho-store/src/tool_grants.rs`, `crates/sekisho-server/src/api/agent_grants.rs`, `crates/sekisho-cli/src/commands/grants.rs`, tests `crates/sekisho-store/tests/tool_grants.rs`, `crates/sekisho-mcp/tests/probe_tools.rs`, `crates/sekisho-hooks/tests/readonly.rs`, `crates/sekisho-server/tests/agent_grants.rs`, `crates/sekisho-cli/tests/grants.rs`, `crates/sekisho-e2e/tests/agent_readonly.rs`.

Modified: `crates/sekisho-cli/src/commands.rs`, `crates/sekisho-core/src/{key_limits,lib}.rs`, `crates/sekisho-e2e/tests/agents.rs`, `crates/sekisho-hooks/src/cache.rs`, `crates/sekisho-hooks/tests/a2a.rs`, `crates/sekisho-mcp/src/probe.rs`, `crates/sekisho-mcp/tests/tools.rs`, `crates/sekisho-server/src/{api/mod,app,catalog/mod,config,main}.rs`, `crates/sekisho-store/src/{keys,lib,notify}.rs`, `crates/sekisho-store/src/mcp/{mod,servers}.rs`, `crates/sekisho-testkit/src/{main,mcp_server}.rs`, `e2e/docker-compose.yml`, `docs/{a2a-agents,agents,api,catalogs,cli,environments-and-keys,mcp,running}.md`.

## Fix round 1 (Opus review: no Critical, 1 Important, 9 minors)

Nothing committed, stashed or pushed; all in the working tree. Tests in WSL2 (`~/sekisho`, rsync from the checkout). Tests were written first for each fix with logic; the RED runs are listed, and where a fix could not be RED that is said.

### Found on the way: a stale build in WSL
After my earlier mutation checks, a rsync put the Windows files back with older mtimes than the mutated copies, so cargo kept a stale mutated build (`ToolAccess::may_call` always true) and the first assertion of the A2A test failed for no reason in the code. Fixed by touching every `*.rs` under `crates` once. **My earlier "final" results (workspace, e2e) may have run on a partly stale build.** Everything below is a complete re-run after `touch` of all sources (the full workspace run did not sync again, so the touch held).

### Important 1: A2A `*` grant going stale is announced
- Test first: `an_a2a_grant_is_for_the_revision_approved` (`sekisho-store/tests/tool_grants.rs`) now captures audit and asserts exactly one `tool_grant.stale` (tool `*`, entry, agent) after the 2.0.0 apply, none for an unchanged sync, one more when a fresh grant is changed again, none again for an already stale one. RED: `left: 0 right: 1` at the count. GREEN after the code.
- Code: `catalog/syncs.rs` `apply_in` returns the stale grants (`StaleGrant`) found by `tool_grants::a2a_gone_stale` (approved `*` grants whose approved digest differs from the new revision's), and the callers (sync auto-apply, `apply_source`) say them with `tool_grants::say_stale` after the commit.

### Minors
1. **Probes no longer share the upkeep loop.** New `start_tool_probes` (`sekisho-server/src/app.rs`, own task and timer, wired in `main.rs`); `probe_tools_due` (`sekisho-mcp/src/probe.rs`) claims, then probes up to 8 servers at once in a `JoinSet`; each is isolated (`probe_one`): any failure, including a store error from `record_probe`, becomes `tool_probe.failed` plus `probe_failed`, and the rest go on; only the claim error is returned. Test: `a_probe_pass_stores...` has a third server and asserts the counted failures; RED for the counting was `left: 0 right: 1`. (The audit events of spawned tasks are not captured by the thread-local test sink, so the failure counter is what the test checks.)
2. **`claim_tool_probes` selects only distinct remote MCP entries.** New `probe_candidates` (`sekisho-store/src/mcp/servers.rs`): one query for applied, not removed, not quarantined `mcp_server` entries that an environment lists directly or through an unquarantined toolkit's applied members. Test `only_servers_an_environment_uses_are_probed` is a characterisation: it passes before and after, so **not RED**. Scale below.
3. **docs/agents.md Audit section made true.** `tool.first_seen_read_only` carries entry and tool (no digest; the docs said the digest). Repeated approval is now a no-op that writes nothing (store: `approve_grant_seen` returns `Done` when the grant is approved with the current digest, no write, no notify, no event); repeated revoke is 404 and writes nothing. Tests: `approving_what_is_approved_and_fresh_changes_and_says_nothing`. RED with a stub: `approved_by` re-stamped.
4. **Approval bound to what the approver saw.** `Grant.digest` (hex) in grant listings and `GET /grants/pending`; `POST .../approve` accepts an optional `{"digest": "<hex>"}`: 409 `Decided::Changed` if the tool's digest is another, 422 on `digest` if it is not 64 hex digits, and with no body or no digest it approves what is current (documented). CLI: `sekisho grants approve <agent> <entry> <tool> --digest <hex>`; `grants pending` has a DIGEST column; `GrantRow.digest` in `--json`. Tests: store `an_approval_can_name_the_definition_the_owner_read`; server same name (RED only as a compile break at first: the new `Decided::Changed` arm); CLI `an_approval_can_name_the_definition_that_was_read` (the signature change was the RED; wrong digest and "abc" refused with nothing approved, the right digest approves).
5. **Hidden and format characters in tool descriptions.** The catalog scanner's classes moved to `sekisho-core/src/hidden_chars.rs` (`Class`, `classify`, `invisible_kind`, `is_hidden`, `plain`), reused by `sekisho-catalog/src/unicode.rs` (its tests are unchanged and pass: 27 + 23 + 24 ...). `tool_defs::shown`, the API body's `description` and the CLI's `plain()` replace control and hidden characters (bidi overrides and isolates, zero-width, tag characters, BOM, soft hyphen) with spaces. Tests: core unit `a_description_shows_no_control_or_hidden_characters` (RED: U+202E etc. kept), server `a_description_in_a_grant_has_no_control_or_hidden_characters`, CLI hidden-character assertions in `a_manager_asks_the_owner_approves_and_the_grant_is_listed` (these two were written after the code, **not seen RED**).
6. **64 KiB refusal for an agent key.** `authz.rs`: an agent's key gets reason `agent_tools_too_many` and a message about the agent's allowed tools (the read-only ones and its grants); the `key_limits.refused` event says the same and names the agent; a person's key keeps `limits_too_large`. Test: `an_agent_whose_tool_list_would_pass_64_kib_is_refused_never_cut` (reason, message and audit message; written before the code, I did not run it separately before the code, but its reason code could not have matched). Docs: `agents.md`, `gateway.md`, `environments-and-keys.md`.
7. **Back-off for a moved server.** `mcp_tool_probes.failures` (migration 0025 only, still uncommitted, 0001-0024 untouched); `probe_failed` raises it (capped at 20); a moved server is retried after `60 s * 2^failures` up to the usual interval (2, 4, 8, 10 minutes ...), and a good probe resets it. Test `a_moved_server_that_keeps_failing_is_asked_less_and_less_often`; RED with a no-op stub.
8. **Test gaps**: duplicate tool names fail a probe (`a_server_that_lists_a_name_twice_fails_the_probe`; testkit mock mode `duplicate`; **not RED**, it closes a gap); the oversized page now asserts `ToolsError::Unreachable`; `SEKISHO_E2E_TOOL_PROBE_SECONDS` refused outside an e2e build and held to 5..=3600 (config tests, one for each build mode, run both ways: default and `--features e2e`); hooks `a_user_the_cache_does_not_know_is_treated_as_an_agent_with_no_grants` (finding: an unknown user is **not** given nothing in `mcp_reach`; it is treated as an agent with no grant, so it gets the read-only tools of the usable servers and never `,*,`; `may_call` is false for it; my first assertion that it reaches nothing was wrong); `an_agent_key_is_offered_and_can_call_no_linked_agent` also checks that `ask_` on an ungranted, unlinked agent answers exactly as an unknown tool.
9. **Delivery not narrowed for agent keys**: left as is, for the ledger.

### Two e2e tests that my probes broke (found in the full e2e pass; fixed)
Sekisho now asks every `sign_in: none` MCP server for its tool list, which two older tests took for "nothing reached it": `mcp.rs` `nothing_is_asked_of_a_server_before_the_person_approves` (it counted the open server's requests) now counts only the gated server; `a2a.rs` `a_leaked_mcp_token_opens_only_its_own_endpoint` now asserts that the open server of another environment saw only probe traffic (no `tools/call`) instead of nothing, and the existing check that no request carried an Authorization header still holds. Both failed once, then passed on a fresh stack (mcp 30/30, a2a 18/18).

### Verification (final, after touching all sources)
- `cargo fmt --all --check`: clean. `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean (one `collapsible_if` in `syncs.rs` fixed on the way; clippy of `sekisho-e2e` re-run after the e2e edits).
- `cargo test --workspace --locked --no-fail-fast` in WSL2: 134 suites, **1589 passed, 0 failed**.
- `audit.sh`: "347 of 347 decisions present everywhere expected", exit 0.
- e2e, one fresh stack (`down -v` before and after), each suite once: agent_readonly 2/2, agents 2/2, key_limits 7/7, e2e 28/28, delivery 13/13, scale 1/1, tool_mcp 99/99 (4,300 s), catalogs 8/8, hosts 20/20, people 13/13; mcp 29/30 and a2a 17/18 on that run (the two tests above), then mcp 30/30 and a2a 18/18 on a second fresh stack after the fixes.
- `scale` (this suite is 300 environments, not the 3,000 of the ledger's 5.2 s median): a new environment live after save 2.26 s (model) / 2.29 s (MCP); the last of 300 live 2.73 s / 2.77 s; with 1,000 streams open 3.50 s / 3.54 s. A change is not slower for these changes; the 3,000-environment number was not re-measured.
- `Cargo.lock` unchanged; no CR characters in changed files; migrations 0001-0024 untouched (0025 edited, uncommitted); nothing of mine left running (`until wsl`/`sleep` empty); no stack of mine up (the one container up is the user's `agentic-ai-notes-docs`).

### Files touched in this round
`sekisho-core/src/{hidden_chars (new),tool_defs,lib}.rs`; `sekisho-catalog/src/unicode.rs`; `sekisho-store/{migrations/0025,src/tool_grants,src/catalog/syncs,src/mcp/{mod,servers}}.rs` and `tests/tool_grants.rs`; `sekisho-mcp/{src/probe,tests/probe_tools,tests/tools}.rs`; `sekisho-hooks/{src/authz,tests/readonly}.rs`; `sekisho-server/{src/app,src/main,src/config,src/api/agent_grants}.rs` and `tests/agent_grants.rs`; `sekisho-cli/{src/commands/grants,tests/grants}.rs`; `sekisho-testkit/src/mcp_server.rs`; `sekisho-e2e/tests/{mcp,a2a}.rs`; `docs/{agents,api,cli,gateway,environments-and-keys}.md`.
