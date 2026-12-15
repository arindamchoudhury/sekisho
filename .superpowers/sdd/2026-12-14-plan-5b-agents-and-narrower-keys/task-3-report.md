# Task 3 report: agents in the store (D334, D335)

**Status: DONE_WITH_CONCERNS** (concerns are follow-ups for later tasks and a
few choices to confirm; nothing failed). Nothing committed, staged or stashed.

## Files

Created:
- `crates/sekisho-store/migrations/0022_agents.sql`
- `crates/sekisho-store/src/agents.rs`
- `crates/sekisho-core/src/agents.rs`
- `crates/sekisho-store/tests/agents.rs` (16 tests)
- `crates/sekisho-core/tests/agents.rs` (8 tests; the directory is new)

Modified, in the brief's list: `sekisho-core/src/{lib,names}.rs`,
`sekisho-store/src/{lib,users,offboarding,environments,notify}.rs`,
`sekisho-store/src/catalog/entries.rs`, `sekisho-server/src/api/users.rs`.
(`groups.rs` needed no change: the store allows an agent in a group.)

Modified beyond the brief's list, with the reason:
- `sekisho-store/src/notify.rs`: `ChangeKind::Agents` (`"agents"`, `ALL` is 12).
- `sekisho-store/src/catalog/sources.rs`: `add_source` refuses an agent as the
  adder (field `added_by`), and `delete_source` now answers `InUse("agent
  <name>")` while an agent's address is in the source. Without that the FK
  would make the delete a raw database error, and `ON DELETE SET NULL` would
  silently un-gate a Call-restricted entry if the source came back (fail
  open). Test: `a_source_holding_an_agents_address_cannot_be_deleted`.
- `sekisho-store/src/catalog/git_mode.rs`: `enable_git_mode` refuses an agent
  actor (field `enabled_by`); the actor owns the environments Git mode makes.
- `sekisho-store/src/setup_links.rs`: `create_setup_link` refuses an agent
  (field `user`): a link makes a local account, and an agent can't sign in.
- `sekisho-server/tests/people.rs`: one test, `users_api_leaves_agents_out`.

No `Cargo.toml`/`Cargo.lock` change. No docs changed (see concerns).

## RED (step 2)

Written with stubs so tests failed on behaviour, not compilation: core
`held()` returned an empty set; the store's agent functions were
`unimplemented!()` and `User.agent` was a constant `false`.
- Core: 4 of 8 failed on assertions (`left: {}`, `right: {Run}` and so on):
  `a_grant_to_the_person_counts`, `a_group_grant_counts_for_a_member_of_that_group_only`,
  `admins_hold_every_level`, `an_idp_group_grant_matches_the_connector_name`.
  The other 4 (the negative cases) passed on the stub, as expected.
- Store: 13 of 14 failed with `not implemented` at the first agent call.
  `the_users_and_agents_migration_checks_an_agent_row` passed vacuously in RED
  because the `kind` column didn't exist, so its updates errored; it is a
  real check once migration 0022 exists. Later-added tests
  (`a_source_holding_...`, and the server test) went straight against the
  implementation.

## GREEN (WSL2 Ubuntu, `rsync` of the checkout, `DOCKER_CONFIG=~/dockercfg`)

- `cargo test -p sekisho-core -p sekisho-store`: all ok. Core unit 112, core
  `agents` 8; store `agents` 16 (after the last additions; 15 at the first
  green run), people 31, catalog 32, plus the other store suites, 0 failed.
- `cargo fmt --check`: OK. `cargo clippy --workspace --all-targets -- -D
  warnings`: clean.
- `cargo test -p sekisho-server -p sekisho-hooks -p sekisho-gateway -p
  sekisho-auth`: all ok, 0 failed (server: unit 24, a2a_api 4, api 31,
  catalog_api 19, catalog_sync 16, cli_environment 5, connections 4,
  delivery 11, git_mode 10, mcp_process 2, people 15 incl. the new one;
  hooks 48 + 19 + 39 + 14 + 16 + 9 + 25 + 30; gateway 11 + 30 + 11 + 15 + 6;
  auth 16 + 15 + 11 + 8 + 16 + 9 + 10 + 27). Hooks were run a second time
  to see past a `head` that had truncated the first listing.
- e2e suites not run (as instructed). `User` gained a field and `ChangeKind`
  a variant; the workspace compiles (clippy `--all-targets`), and every match
  on `ChangeKind` elsewhere uses `matches!`, so no arms were needed.

## What was built

- Migration 0022: `users.kind` (`person`/`agent`, default `person`) and
  `users_agent_is_no_person` CHECK (no `dex_subject`, `dex_connector`,
  `local_dex_user_id`; not `local`, not `admin`; `email = ''`; no
  `idp_groups`). `agents` (id = users.id, unique `name` with the slug CHECK,
  description, `entry_id` UNIQUE FK, `created_by`, `created_at`);
  `agent_access` with the XOR CHECK, `level` CHECK, two partial unique
  indexes, `ON DELETE CASCADE` from agents.
- Core: `AgentName` (group rule), `AgentLevel` (`ALL`, `as_str`, `parse`),
  `Subject`, `AccessGrant`, `held()`.
- Store: `Agent`; `create_agent`, `agent`, `list_agents`, `update_agent`,
  `set_agent_link`, `set_agent_disabled`, `grant_access`, `revoke_access`,
  `agent_grants`; `User.agent: bool`.
- Refusals (all `Validation` naming the field unless noted): `set_admin` ->
  `admin`; `create_setup_link` -> `user`; environments (`upsert`, `create`,
  `check`, `apply_git_environment`, `set_environment_owner`) -> `owner`;
  `set_entry_owner` -> `owner`; `add_source` -> `added_by`;
  `enable_git_mode` -> `enabled_by`; `offboard(agent, ..)` -> `user`;
  `offboard(.., Some(agent))` -> `new_owner`; `grant_access` -> `user` (agent
  or unknown subject), `granted_by` (agent or unknown), `group` (not a group
  reference); `create_agent` -> `created_by` (agent or unknown),
  `description`. Name and entry clashes are `Conflict`. `list_users` leaves
  agents out; the users API returns 404 for `GET`, `PATCH` and `POST
  .../offboard` on an agent's ID.
- Lock order: users (`for share`/`for no key update`), then `agents`, then
  the entry (`for share`).
- Notifications: `Agents` on every write that changes something (create,
  update, link, disable, grant if a row was added, revoke if a row went).
  `create_agent` and `set_agent_disabled` also notify `Users`, because the
  auth cache holds the users' rows (disabled state).

## Rulings and choices (the brief was silent)

- Return types: `update_agent`, `set_agent_link`, `set_agent_disabled` return
  `Result<Agent>`; `grant_access` and `revoke_access` return `Result<()>`.
  `set_agent_disabled` takes no `now` (the brief's signature); SQL `now()`.
- Unknown agent name is `NotFound`; an unknown or wrong-kind link entry is
  `Validation` on `entry`; a taken entry or name is `Conflict`. Granting what
  is held and revoking what isn't held are fine (no notification).
- Description: at most 500 characters, no control characters except newline.
- `held()` returns an empty set for a person who is `disabled` **or
  `idp_refused`**, admin or not (fail closed, matching `can_use`; the brief
  only named disabled).
- The CHECK also requires `idp_groups` to be empty for an agent (not in the
  brief; fail closed).
- Agent group names (`Subject::Group`) are checked with
  `access::is_group_reference`; a Sekisho group named there need not exist
  (environments' access groups don't require it either).
- `users.name` of an agent is its agent name; `users.email` is `''`.
- Linking does not refuse a removed or quarantined entry (the brief says only
  "must be an A2A entry").

## Concerns and follow-ups

1. `held()` has no way to know that `person` is an agent. A group grant could
   otherwise apply to an agent that joined the group. Callers (Tasks 4, 9)
   must not call it for an agent principal, and an agent principal holds no
   Run/Call/Manage (D341). Worth a hooks test in Task 4.
2. `sekisho-hooks` `changes_auth` does not list `ChangeKind::Agents` (I left
   hooks alone). Task 4's cache must add it when it caches grants.
3. `api/keys.rs::emails()` builds its owner map from `list_users()`, so a key
   owned by an agent will show no email. Agent keys are Task 4; they need
   their own display.
4. Agents can still own environment *keys*, budgets and spend through the
   existing store calls: that is intended (D334), but `create_key_with` does
   no agent-specific checks yet (Task 4's job: creator, 90-day cap).
5. Cross-table rules (no agent owner, grantee or new owner) are enforced in
   the store only, not by triggers; `kind` is never updated after creation.
6. No public docs changed. `docs/` doesn't mention agents; nothing visible
   exists until Task 5. When Task 5 lands, `docs/catalog`'s "a source can't be
   deleted while an environment lists its entries" and the users API page
   ("agents are not listed") should mention agents; today neither page is
   false.
7. `crates/sekisho-store/tests/agents.rs` takes about 10 s per run (own
   Postgres container); `every_write_announces_a_change_to_agents` drains
   queued notifications with short timeouts (0.3-0.5 s each).
