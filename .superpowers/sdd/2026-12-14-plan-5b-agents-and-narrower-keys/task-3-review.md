# Task 3 review: agents in the store (D334, D335)

### Spec Compliance

✅ **Matches the brief.** Every interface, migration clause and named test is present. Two things in the brief were checked differently than it says (see ⚠️).

- ✅ `AgentName` follows the group rule (`is_slug`, `SLUG_RULE`), and the SQL CHECK in `0022_agents.sql:30-31` uses the same regex (`crates/sekisho-core/src/names.rs:143-150`).
- ✅ `AgentLevel{Run,Call,Manage}` has `as_str` and `parse`. `Subject`, `AccessGrant` and `held()` have the brief's signatures, and admins hold all three levels (`crates/sekisho-core/src/agents.rs`).
- ✅ `held()` fails closed. A disabled or IdP-refused person holds nothing, admin or not, and group names must match exactly (`agents.rs:56-69`).
- ✅ Migration 0022:
  - `users.kind` with its CHECK.
  - `users_agent_is_no_person` (no Dex subject or connector, not local, no local Dex ID, not admin, `email = ''`, no IdP groups).
  - `agents`: the id is a FK to users, `name` UNIQUE with the slug CHECK, `entry_id` UNIQUE FK, `created_by` NOT NULL FK.
  - `agent_access`: the level CHECK, the user/group XOR CHECK, the two partial unique indexes, and `ON DELETE CASCADE`.

  Migrations 0001–0021 are untouched (`git status` shows only `0022` new). The files have LF endings (no CR in any new or changed file I counted). There is no `Cargo.toml` or `Cargo.lock` change.
- ✅ The store API matches the brief: `Agent { id, name, description, entry, created_by, disabled, created_at }`, plus `create_agent`, `agent`, `list_agents`, `update_agent`, `set_agent_link`, `set_agent_disabled`, `grant_access`, `revoke_access` and `agent_grants` (`crates/sekisho-store/src/agents.rs`). `create_agent` makes the `users` row and the `agents` row in one transaction.
- ✅ Lock order is users, then agents, then entries: `set_agent_link` takes users (`for no key update of u`), then `agents` (`for update`), then the entry (`for share`). `grant_access` locks users `for share` in ID order, then the agent (`for key share`).
- ✅ `ChangeKind::Agents` is announced on every write that changes something (`notify.rs`, `ALL` is now 12).
- ✅ Each refusal is a Validation error that names the field:
  - `set_admin`: `admin`
  - environments (save, create, check, Git apply, `set_environment_owner`): `owner`
  - `set_entry_owner`: `owner`
  - `add_source`: `added_by`
  - `enable_git_mode`: `enabled_by`
  - `offboard` of an agent: `user`; an agent as the new owner: `new_owner`
  - `grant_access`: `user` or `granted_by`
  - `create_setup_link`: `user`
- ✅ `list_users` filters on `kind = 'person'`. The users API answers 404 to GET, PATCH and offboard for an agent's ID (`crates/sekisho-server/src/api/users.rs:86-89, 118-120, 178-180`).
- ✅ All brief tests exist: the core four (plus four more) and the store eleven (plus four more). The server test `users_api_leaves_agents_out` covers the API.
- ⚠️ **"The offboarding picker":** no such component exists in the codebase. The only person listings are `list_users`, used by `GET /users` and `api/keys.rs::emails`, and both now leave agents out. Satisfied as far as it can be checked.
- ⚠️ **Review Focus 6, "a member of an admin group":** the store lets an agent join any group (the brief's `an_agent_may_join_a_group`). The plan assigns the admin-group refusal to Task 5's groups route (`an_agent_cannot_be_added_to_an_admin_group`). This is consistent with the brief, but see Minor 1.

### Strengths

- **Defence in depth.** The single-table invariants are DB CHECKs, so even raw SQL can't give an agent an identity or the admin mark. The tests try raw `UPDATE`s to prove it (`tests/agents.rs` "the database refuses each").
- **The extra refusals are well found:**
  - `add_source` (entries a sync makes take the source's `added_by` as owner, `syncs.rs:434-435`).
  - `enable_git_mode` (its actor owns the environments Git mode creates).
  - `create_setup_link`.
  - `delete_source` answers `InUse` while an agent links one of its entries. Without that, a raw FK error, or a silent un-gating if the FK were `SET NULL`.
- **I checked every writer of `users`** (`sign_in`, `confirm_identity`, `set_admin`, `set_disabled`, `create_local_user`, the Dex-token sweeps, `sessions.rs`, offboarding):
  - None can reach an agent's identity columns. `sign_in` matches only by `dex_subject` or `local_dex_user_id`, both NULL for an agent by CHECK. `claim_idp_checks` needs a `dex_tokens` row.
  - The CHECK would stop any that tried, so a miss fails closed.
- **Owner columns are all covered.** I checked them across the migrations: `environments.owner_id`, `catalog_entries.owner_id`, `catalog_sources.added_by`, `git_mode.enabled_by`. Each is refused for an agent on every path that writes it, offboarding's reassignment included.
- **Admin status:** the server computes `is_admin` only for session-token callers (`auth.rs:94`), and the hooks never do. An agent's group membership therefore can't make it an admin today.
- **The tests bite.** For example:
  - Removing the `set_admin` refusal turns the error into a raw DB error, and `fields()` panics on a non-Validation error.
  - Removing the API 404 turns PATCH `disabled` into a success and PATCH `admin` and offboard into 400s.
  - Removing a `notify` makes `saw()` time out.
  - The RED run recorded failing assertions in core and `not implemented` in the store.

### Issues

**Critical:** none.

**Important:** none.

**Minor**

1. **`held()` and `is_admin()` cannot tell an agent from a person** (`crates/sekisho-core/src/agents.rs:48-69`, `access.rs:56`).
   - **What's wrong:** an agent that is a member of a group named in a grant, or in `SEKISHO_ADMIN_GROUPS`, would get levels or admin if either function were called for it. That can happen even without Task 5's API, if an admin later adds a group the agent is already in to `SEKISHO_ADMIN_GROUPS`. Today nothing calls them for an agent, and the doc comment says callers must not.
   - **Why it matters:** the D334/D341 guarantee then rests on every future caller (Tasks 4, 6, 9) remembering.
   - **Fix:** in Task 4 or 6, carry `kind` into `CachedUser` (Task 6 already plans it). Add one hooks test where an agent is in an admin group and in a group holding Run and Call, and still holds nothing and is not admin. Optionally, make the server's `caller()` refuse a `user.agent` outright.
2. **Cross-table invariants are store-only, and `kind` can change** (`0022_agents.sql`).
   - **What's wrong:** raw SQL can turn an agent back into a person (`kind = 'person'` passes the CHECK). After that, `set_admin` and the ownership paths would accept it. No code path does this; the report's concern 5 notes it.
   - **Why it matters:** this is cheap hardening, not a present hole.
   - **Fix (cheap):**
     - Add `UNIQUE (id, kind)` on `users`.
     - Give `agents` a constant column `kind text NOT NULL DEFAULT 'agent' CHECK (kind = 'agent')` with FK `(id, kind) REFERENCES users (id, kind)`. That freezes an agent's kind.
     - The same pattern on `agent_access` (`user_kind = 'person'`) would make "holds no access to agents" a database rule.
3. **`delete_source` racing `set_agent_link`** (`catalog/sources.rs:274-283`).
   - **What's wrong:** the agents check is an unlocked read. A link committed between that check and the `delete from catalog_entries` makes the delete fail on the `agents.entry_id` FK, a raw database error (500) instead of `InUse`.
   - **Why it matters:** it fails closed, so nothing is lost; only the answer is wrong.
   - **Fix (optional):** lock the source's linked entries before the check, or map the FK violation to `InUse`.
4. **`an_agent_cannot_sign_in`'s Dex half passes trivially** (`tests/agents.rs`, the stranger and local `SignIn` cases).
   - **What's wrong:** a stranger can never match an agent that has a NULL subject, so these asserts pass with no implementation.
   - **Why it matters:** little. The CHECK and setup-link parts of the same test do bite, and the brief's "a Dex sign-in never matches it" is structural.
   - **Fix:** none needed; optionally drop the trivial asserts or add a comment.
5. **`enable_git_mode`'s kind check is separate from validation** (`catalog/git_mode.rs:57-65`).
   - **What's wrong:** the check runs outside any transaction and before the token validation, so an agent actor with a bad token gets only the `enabled_by` error.
   - **Why it matters:** cosmetic. `kind` never changes, so there is no race.
6. **Report count:** the report says the store's `agents` suite has 16 tests; the file has 15 (the 16th is presumably the server test). Bookkeeping only.

### Assessment

**Approved.** Every requirement in the brief is met, and every path that could make an agent an admin, an owner, a new owner, a grantee or a signed-in person is refused, in the store and where possible in the database. The tests fail when the refusals are removed. Minor 1 should be picked up as a test in Task 4 or 6, where `held()` gets its first callers.
