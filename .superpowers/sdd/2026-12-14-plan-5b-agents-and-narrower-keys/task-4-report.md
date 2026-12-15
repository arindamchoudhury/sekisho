# Task 4 report: agent keys (D336, D345)

**Status: DONE_WITH_CONCERNS** (concerns at the end; none blocks). Nothing is committed or staged. `Cargo.lock` is unchanged, no dependency added. LF endings checked on every file I touched.

## Files

Created:
- `crates/sekisho-store/migrations/0023_agent_keys.sql`: `env_keys.created_by uuid REFERENCES users`, CHECK `env_keys_agent_key_rules` (a key with a creator has an expiry within 90 days of `created_at` and no personal connections), partial index on `created_by`.
- `crates/sekisho-store/src/agent_keys.rs`: `create_agent_key`, `rotate_agent_key`, `audit_revoked`.
- `crates/sekisho-store/tests/agent_keys.rs` (10 tests), `tests/offboarding.rs` (4), `tests/common/audit.rs` (audit capture helper).
- `crates/sekisho-hooks/tests/agent_keys.rs` (11 tests).

Modified:
- core: `agents.rs` (`AGENT_KEY_MAX_LIFE` = 90 days, `ROTATION_OVERLAP` = 24 h).
- store: `keys.rs` (`EnvKey.creator`, `AuthSnapshot.agent_grants`, `read_key`, `create_key_with` refuses an agent as owner, `revoke_key` audits), `agents.rs` (`lock_users` pub(crate), `grants_by_agent`, `grant`), `users.rs` (`UserAccess.agent`), `offboarding.rs` (`AgentCover`, `Offboarded.agent_keys`/`agents`), `lib.rs`, `tests/common/mod.rs`.
- hooks: `cache.rs` (`CachedKey.creator`, `CachedUser.agent`, agent grants, admin groups, `load_with_admin_groups`, `key_refusal`, `ChangeKind::Agents` in `changes_auth`), `authz.rs` (model, MCP and A2A paths call `key_refusal`; `agent_key.used` audit event in `check()`; broader `invalid` message), `extproc.rs` (`stopped()` uses `key_refusal`), `tests/cache.rs` (one literal).
- server: `main.rs` (cache built with `SEKISHO_ADMIN_GROUPS`), `api/keys.rs`, `api/users.rs`, `tests/people.rs`.
- docs: `environments-and-keys.md`, `people-and-sign-in.md`, `gateway.md` (the `invalid` row).

Beyond the brief's list (reasons): `server/src/main.rs` (the hooks need the admin groups); `server/src/api/users.rs` and `tests/people.rs` (offboard response must carry the new lists, or the docs claim is false); `store/src/agents.rs`, `users.rs`, `lib.rs`, `core/src/agents.rs` (support); `docs/gateway.md` (one clause); `hooks/src/extproc.rs` (streams must stop on the same judgment).

## RED

Store (WSL2): all 10 `agent_keys` tests failed on the `not implemented` stub; `offboarding` failed on empty `agents`/`agent_keys` (the rest of it on the stub). Hooks: honest gap: I wrote the hooks implementation before running the hooks tests, so there was no RED run for them. Instead I did a mutation check: with the creator test in `key_refusal` disabled (`None`), 9 of 11 hooks tests fail (the two that stay green only test revocation and spend, which don't depend on it). Restored afterwards.

## GREEN (WSL2, Ubuntu, `~/sekisho`)

- `cargo test -p sekisho-store -p sekisho-hooks --no-fail-fast`: every binary ok. store `agent_keys` 10, `offboarding` 4, hooks `agent_keys` 11, `authz` 39, `cache` 14, `extproc` 16, `a2a` 19, and the rest.
- `cargo test --workspace --no-fail-fast` (before the last helper change): 1259 passed, 1 failed, 231 ignored (the e2e). The 1 failure was my own store audit test (see Fixes); nothing else failed.
- `cargo test -p sekisho-server --test people`: 16 ok (includes the new server test).
- `cargo fmt --all --check`: ok. `cargo clippy --workspace --all-targets -- -D warnings`: clean (it caught two `type_complexity` and one `cloned_ref_to_slice_refs`, fixed).
- Audit tests looped 5 times with offboarding and hooks suites: 15/15.
- Not run: e2e suites (told not to), and a workspace run after the last test-helper change (only test helpers changed after it; store and hooks were re-run in full, and the server `people` suite earlier).

## Fixes along the way

The audit capture test failed 6 of 8 loops with a scoped per-test subscriber (`set_default`): `tracing` caches call-site interest across threads, so events were lost while other tests ran. The helpers (store `common/audit.rs`, hooks `tests/agent_keys.rs`) now install one global subscriber and route each event to a thread-local sink. Stable since.

## Rulings and choices

1. **Run is judged in the hooks, not the store.** The store has no admin groups, so `create_agent_key`/`rotate_agent_key` check only: agent enabled and able to use the environment, creator a person who can use it, expiry within (now, now + 90 days]. They do not check that the creator holds Run. **Task 5's API must check Run** (with admin groups) before calling them; the hooks make a key invalid anyway if it is violated.
2. `key_refusal(key, owner, env, now)` is one function on `AuthCache`. Fail closed: an agent-owned key with no creator, or a person's key with a creator, is `invalid`; the creator must exist, not be an agent, may use the environment, and hold Run. `held` gives nothing to a disabled or IdP-refused person.
3. **Agents never hold agent levels and are never admin** (carried from Task 3): `CachedUser.agent` comes from the store snapshot; a creator that is an agent is refused even in an admin group or a group holding Run/Call. Tested by writing `created_by` with raw SQL.
4. `create_key_with` (the person-key path) refuses an owner of kind agent, so no creator-less agent key can exist.
5. Offboarding: the leaver's agent keys are revoked (not just invalid). `agents` covers every agent on which the leaver held any level, directly or by a group they are in, listing the other Run/Manage subjects. `admins_only` is literally "no Run and no Manage subject remains". Their `agent_access` rows are left (they hold nothing while disabled).
6. `created_at` of an agent key is the application's `now`, so the DB CHECK and the application's 90-day check agree. The "no key without expiry" case is proved by the CHECK with raw SQL, since the API takes a non-optional `expires_at`.
7. Rotation: the new key's creator is the person rotating; the old key's `expires_at` becomes the earlier of its own and now + 24 h. Limits copying waits for Task 7, as the brief says. A person's key is refused with field `id`; a revoked key with Conflict.
8. Audit events (target `audit`, never a secret): `agent_key.created`, `agent_key.rotated`, `agent_key.revoked` (reason `revoked` or `offboarded`, only on the first revocation), `agent_key.used` (fields agent, key, creator, environment; on each allowed model, MCP and A2A decision, not on refusals).
9. API surface (display only, no create/rotate routes): the admin key list gives an agent's key `agent` (name) with `owner_email` null, plus `creator` and `creator_email`; the offboard response gains `revoked_agent_keys` (`[{key, agent}]`) and `agents` (`[{agent, run, manage, admins_only}]`, subjects as `{"user": id}` / `{"group": name}`). `emails()` still lists people only, as an agent has no email.
10. The `invalid` 403 message now reads "this key may not be used: its owner, or the person who made it, may not use this environment". No test asserted the old text.
11. Docs say only what is true: agent-key rules, listing fields, offboarding response; they say no API route or CLI command makes agent keys yet.

## Concerns

- No hooks RED run (see RED); mitigated by the mutation check.
- `extproc::stopped()` now goes through `key_refusal`, but I added no stream-level test for an agent key (the function is private and the extproc tests need heavy setup). Covered indirectly: it is the same function the three routes use.
- `docs/environments-and-keys.md` describes rotation and the 90-day rule, which exist in the store but not yet in any route; the text says so.
- Pre-existing flaky tests named in `CLAUDE.local.md` did not fail in my runs.

## Fix round 1

Status: DONE_WITH_CONCERNS (one unidentified flake, below). Everything is uncommitted in the same working tree; no new dependencies, `Cargo.lock` untouched (every run used `--locked`).

### What changed

**Important 1: `Tools::lost` (sekisho-mcp).** The key arm now loads the key, its owner and the environment from the cache and returns "The key can no longer be used." unless `AuthCache::key_refusal(..)` is `None`. Any missing piece (key, owner, environment) fails closed. The same function serves `ask_<agent>` calls and MCP task polling (`tasks.rs`).

**Important 2: one shared helper.** `sekisho_core::agents::creator_keeps_key(grants, creator, creator_is_agent, access, admin_marked, admin_groups, environment_groups)` sits next to `held`. Rule: the creator is not an agent, can use the environment (`can_use`, checked even for admins), and holds `Run` through `held()` with `is_admin(..)` (so a disabled or IdP-refused creator holds nothing). Used by:
- the hooks (`AuthCache::key_refusal`; the old private `holds_run` is gone),
- the server's `key_caller` through a new `auth::creator_standing(state, &key)`, so the machines routes (`/me/environments/{name}/delivery`, `/blobs`, `/me/spend`, `/check/references`) refuse such a key with 401. `creator_standing` fails closed: a person's key must have no creator; an agent's key needs a creator, the creator's row, the agent's grants and the environment, and a NotFound on any gives false,
- the admin key list (`api/keys.rs`): `state` is `invalid` when the creator no longer stands, even if the key itself is `active`. One store read per agent key (admin-only list, accepted).

**Minors.**
1. `rotate_agent_key` keeps its signature but the parameter is `_now` (ignored); it uses `OffsetDateTime::now_utc()` like `create_agent_key`. Documented in its doc comment.
2. `rotate_agent_key` reads `revoked` with `fetch_optional` and maps a missing row to `StoreError::NotFound`.
3. Fail-closed branch tested: an agent-owned key whose `created_by` was set NULL (the CHECK allows it) is refused (hooks `agent_keys`).
4. The agent-in-admin-group test now grants Run and Call (not only Run) and still refuses an agent creator.
5. Stream test added: `an_agent_keys_stream_is_cut_when_its_creator_loses_run` (hooks `extproc.rs`) opens a stream with an agent key, removes the creator from the group holding Run, and asserts the cut with "invalid". This covers `extproc::stopped`.
Review minors 6 and 7 left as they were.

**Docs.** `docs/environments-and-keys.md`: an agent key is `invalid` on the model, MCP and A2A routes, on the machines routes (delivery, spend, reference checks), in the admin key list (`state`), and for running streams and calls (including an agent call through Sekisho's own MCP server). `docs/people-and-sign-in.md` and `docs/gateway.md` needed no further edit.

### Files touched in this round
- `crates/sekisho-core/src/agents.rs` (helper)
- `crates/sekisho-hooks/src/cache.rs` (uses the helper)
- `crates/sekisho-mcp/src/tools.rs` (`lost`)
- `crates/sekisho-server/src/auth.rs` (`key_caller`, `creator_standing`, `found`), `crates/sekisho-server/src/api/keys.rs` (list `state`)
- `crates/sekisho-store/src/agent_keys.rs` (rotate)
- tests: `crates/sekisho-mcp/tests/tools.rs`, `crates/sekisho-server/tests/people.rs`, `crates/sekisho-hooks/tests/agent_keys.rs`, `crates/sekisho-hooks/tests/extproc.rs`
- `docs/environments-and-keys.md`

### Tests added
- mcp `tools`: `an_agents_key_call_ends_when_its_creator_loses_run`, `an_agents_key_call_ends_when_its_creator_is_disabled` (call ends within 2.5 s with "key can no longer").
- server `people`: `an_agent_key_follows_its_creators_standing_in_the_server_too` (200/401 on `/api/v1/me/spend` and the listed `state` as Run is revoked and restored, the creator disabled and re-enabled, the environment's `access_groups` cut, and an admin creator with no grant still works).
- hooks `agent_keys`: NULL-creator refusal and Run+Call coverage added to `an_agent_holds_no_agent_levels_and_is_never_admin`.
- hooks `extproc`: the stream cut above.

### Results seen (WSL2, checkout rsynced first)
- `cargo fmt --all --check`: ok.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- `cargo test --workspace --locked --no-fail-fast`: 1264 passed, 0 failed, 231 ignored (e2e).
- Per crate (`cargo test -p <crate> --locked --no-fail-fast`): core 120 passed; store 234 passed; hooks 212 passed; server 143 passed; mcp 102 passed, 1 failed in that run: `a_server_that_never_answers_changes_nothing_and_the_check_ends` (a 12 s timing test, unrelated to this round). It passed in the workspace run and 3 of 3 times alone, so I classify it as load flakiness.
- Flake loops of the audit-capture suites: store `agent_keys` 10 of 10 runs passed (10 tests each). Hooks `agent_keys` 9 of 10 passed; run 2 had 10 passed, 1 failed, and I could not see which test (my loop only kept the summary line). I then ran the hooks suite 40 more times and 70 more times with the full output kept on failure: no failure in those 110 runs. So 1 failure in 120 runs, unexplained and not reproduced; it is probably a timing wait (cache refresh) under load, but I did not see it, so I do not claim a cause. Worth a look if it shows up again.
- Not run: e2e suites (told not to).
- LF only: no CR in any changed file.

### Concerns
- The one unidentified hooks `agent_keys` failure above.
- The key list now makes one creator lookup per agent key (user, grants, environment). Fine for an admin list; a batch query is possible if lists grow.
