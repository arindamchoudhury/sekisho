# Task 4 review: agent keys (D336, D345)

### Spec Compliance

- ✅ Migration `0023`: `env_keys.created_by uuid REFERENCES users`, CHECK `env_keys_agent_key_rules` exactly as the brief's interface, plus a partial index (`crates/sekisho-store/migrations/0023_agent_keys.sql:7-19`). Migrations 0001-0022 untouched; no Cargo changes.
- ✅ `EnvKey.creator` (`sekisho-store/src/keys.rs:43-47`), read in `select_keys!`/`from_row`.
- ✅ `create_agent_key` / `rotate_agent_key` with the brief's signatures and refusals (`sekisho-store/src/agent_keys.rs:140-261`): agent disabled or can't use the env, creator missing / an agent / can't use the env, expiry not in `(now, now+90d]`; rotation sets the old key to `least(own, now+24h)` (`agent_keys.rs:232-238`), refuses a revoked key (Conflict) and a person's key (Validation `id`).
- ✅ `create_key_with` refuses an agent owner, so no creator-less agent key can be made (`keys.rs:825-841`).
- ✅ `Offboarded.agent_keys` and `agents: Vec<AgentCover>` (`offboarding.rs:31-63`, `agent_covers` at `:1051-1084` of the diff). Group grants the leaver is only a member of stay in `run`/`manage`; only `Subject::User(leaver)` is removed. Revocation is a real `revoked_at`, so a returning person doesn't revive the key.
- ✅ Hooks: `AuthSnapshot.agent_grants`, `CachedKey.creator`, `CachedUser.agent`, admin groups on `AuthCache` (`load_with_admin_groups`, wired in `sekisho-server/src/main.rs:568-578`), `key_refusal` (`sekisho-hooks/src/cache.rs:364-399`); the model, MCP and A2A paths in `authz.rs` (`:340`, `:467`, `:563`) and `extproc::stopped` call it.
- ✅ Carried from Task 3: `kind` reaches the cache (`CachedUser.agent`), an agent creator is refused even in an admin group holding Run (test `an_agent_holds_no_agent_levels_and_is_never_admin`); `changes_auth` lists `ChangeKind::Agents` (`cache.rs:191`); the admin key list shows `agent`, `creator`, `creator_email` for an agent's key (`api/keys.rs:398-414`).
- ✅ Audit events, target `audit`, no secret: `agent_key.created` / `rotated` / `revoked` (first revocation only, both `revoke_key` and offboarding) / `used` (allowed decisions only). Server logs at INFO for every target, so they appear.
- ✅ All brief test names present (store 10 + offboarding 4, hooks 11, one server test).
- ❌ "`key_refusal` is the one place a key is judged": two other paths still judge keys without the creator check: `crates/sekisho-mcp/src/tools.rs:549-558` (running agent calls) and `crates/sekisho-server/src/auth.rs:131-158` (the machines routes). See Important 1 and 2.
- ❌ Docs: `docs/environments-and-keys.md` (new "Keys an agent owns", and the `invalid` row at line 411) says the key's `state` becomes `invalid` when its creator loses Run, is disabled or loses the environment. The `state` the API reports is the store's (`api/keys.rs:77`, `EnvKey::state` at `store/src/keys.rs:57-62`), which knows only the owner, so it still says `active`. See Important 2.
- ⚠️ Hooks tests had no RED run. The implementer's mutation check (creator check disabled: 9 of 11 fail) is a reasonable substitute. I didn't run it (read-only review).

### Strengths

- `key_refusal` fails closed on every combination it can see: an agent owner with no creator, a creator on a person's key, a creator that is an agent, and a missing creator are all `invalid`. Admin rights are worked out only after `creator.agent.is_none()` short-circuits, so an agent in an admin group never counts as an admin.
- The lock order is right. `create_agent_key` / `rotate_agent_key` take `FOR SHARE` on users (sorted by ID), then `environments FOR KEY SHARE`, then the key row `FOR UPDATE`. `offboard` takes the leaver's `users ... FOR UPDATE` before it touches `env_keys`. A create that races an offboard therefore waits, then sees the creator disabled and is refused. I found no lock cycle with `revoke_key`, which locks only the key row. A rotation can't revive a revoked key or renew a disabled agent's key (both tested).
- The 90-day and no-personal-connections rules are enforced twice: by the DB CHECK, with `created_at` set from the same `now` as the store's own check, and by the store. Raw-SQL tests cover no expiry, 91 days and `personal_connections = true`.
- The hooks tests bite. Each refusal is undone in the same test and the key works again. `the_same_judgment_on_models_mcp_and_a2a` asserts `reason = invalid` on all three routes for all three causes. The admin-group test shows the same key refused by a cache without the admin groups. The notification test shows `ChangeKind::Agents` reaches the cache within 2 s.
- The audit capture is sound: one global subscriber, installed once, routes each event to a thread-local sink, and `#[tokio::test]` is single-threaded, so events from the code under test land on the test's own thread. `set_global_default` rebuilds the call-site interest cache, so registration order doesn't matter.
- The Task 5 gap (the store can't check Run because it doesn't know the admin groups) is documented in `agent_keys.rs:1-13` and `:138-139`. Task 5's route table already says "Run or admin" for create and rotate (plan line 564-566), and the hooks refuse such a key anyway. That is acceptable for this task.

### Issues

#### Critical

None.

#### Important

1. **Running agent calls through Sekisho's own MCP server don't use `key_refusal`.** `crates/sekisho-mcp/src/tools.rs:549-558` (`Tools::lost`) checks a key itself: revoked, suspended, expiry. It checks the caller (the owner) with `can_use`, but never the creator. A long `ask_<agent>` call or MCP task (D319) started with an agent key keeps running, and is charged to the agent, after its creator loses Run, is disabled or loses the environment. That contradicts the brief ("the one place a key is judged") and the docs ("`invalid` ... for streams already running"). **Fix:** for `SubjectCredential::Key`, look up the key, its owner (`cache.user(&key.owner)`) and the environment, then return the "can no longer be used" message when `cache.key_refusal(&key, &owner, &env, now)` is `Some`. Missing pieces fail closed. Add a test in `sekisho-mcp`'s `lost` tests (or a unit test) that a key whose creator lost Run is "lost".

2. **The server's view of an agent key ignores the creator: a false docs claim, and a fail-open on the machines routes.**
   - `docs/environments-and-keys.md` (new section, and the `invalid` row at line 411) tells operators that the key's `state` turns `invalid` when the creator loses Run, the environment or their account. `GET /api/v1/environments/{name}/keys` computes `state` from `EnvKey::state` (`crates/sekisho-server/src/api/keys.rs:77`), which uses only `owner_can_use`, so it shows `active` for a key the hooks refuse. An operator reading the list would wrongly conclude the key works.
   - `crates/sekisho-server/src/auth.rs:131-158` (`key_caller`, used by `require_person_or_key` for `/api/v1/me/environments/{name}/delivery`, `/blobs/{sha}`, `/api/v1/me/spend` and `/api/v1/check/references`) accepts any key whose store `state` is `Active`. An agent key whose creator was disabled or lost Run or the environment still reads the environment's delivery document and spend. That is a key accepted without the creator check.

   **Fix:** give the store's `EnvKey` a `creator_can_use` flag (creator exists, is a person, `can_use` the environment), filled in `with_owners` the same way `owner_can_use` is. Fold it into `state()` for keys with a creator (fail closed when `creator` is `Some` and the row is missing or is an agent). In the server, which has `admin_groups()`, also require Run, using `agents::held` and the store's grants, both in `key_caller` and when computing the listed `state`. A shared helper in `sekisho-core` would keep the hooks and the server in agreement. If you'd rather leave the Run part to Task 5's `GET /agents/{name}/keys`, still fix `key_caller` and reword the docs so they say exactly what the listing shows, and record the remainder in the ledger for Task 5.

#### Minor

1. `rotate_agent_key` takes the caller's `now` (per the brief), while `create_agent_key` uses the wall clock. `created_at`, the 90-day check, the CHECK and the old key's `now + 24h` all follow that parameter, so a skewed `now` moves all of them together (a future `now` both lengthens the new key's real life and doesn't shorten the old one's). Task 5 should pass the wall clock. Consider using `OffsetDateTime::now_utc()` inside the store, as `create_agent_key` does (`agent_keys.rs:184-192`).
2. `rotate_agent_key` reads the key unlocked (`agent_keys.rs:195-203`), then later runs `fetch_one ... for update` (`:214-218`). If the row disappears in between (for example, its environment is deleted), the second read is a raw `RowNotFound`, so a 500 rather than `NotFound`. Use `fetch_optional` and map it to `NotFound`.
3. No test covers the fail-closed branch for an agent-owned key with `created_by` NULL (`cache.rs:388`, the `_ => Some("invalid")` arm for `(Some(agent), None)`). The CHECK permits NULL for any owner, and a key made through `create_key_with` before this change could have had an agent owner. One raw-SQL `update env_keys set created_by = null` in `an_agent_holds_no_agent_levels_and_is_never_admin` would cover it.
4. No stream-level test that `extproc::stopped` cuts an agent key's stream (the implementer named this). The code change is a straightforward delegation (`extproc.rs:117-122`), but `stopped` still calls `refusal` and then `key_refusal`, which calls it again (harmless duplication).
5. Task 3 carried "an agent in an admin group *and in a group holding Run and Call*". The test grants Run only. Call isn't consulted anywhere yet, so this is cosmetic. Add the Call grant when Task 6/9 starts reading it.
6. `AgentCover.admins_only` is "no Run and no Manage subject remains". The design's wording (section 4, "an agent whose only Manager leaves stays with the admins") could also be read as "no Manager remains". The docs match the code, so this is fine as an (our call). Also, a group grant whose only member was the leaver still counts as cover. The docs' "who still hold that level" is slightly generous there.
7. `key_refusal` reads `self.data()` separately for the key (already fetched by the caller), the creator and the grants. A reload in between can mix two consecutive snapshots for one decision. Each snapshot is consistent and the next request corrects it. Not worth changing unless it is trivially threaded through.

### Assessment

**Needs fixes.** The store, the offboarding work, the hooks' `key_refusal`, the audit events and the tests are well built and fail closed where they apply. But two key-judging paths outside `authz.rs` (running calls in `sekisho-mcp::tools::lost`, and the server's `key_caller` and listed `state`) still ignore the creator, and the docs claim the listed `state` reflects it. Fix both Important findings, or scope the docs and record the remainder for Task 5, before committing.
