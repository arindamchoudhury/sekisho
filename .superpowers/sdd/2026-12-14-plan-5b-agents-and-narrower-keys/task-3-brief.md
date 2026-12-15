### Task 3: Agents in the store (D334, D335)

An agent exists, and everything it must never be is refused.

**Files:**
- Create: `crates/sekisho-store/migrations/0022_agents.sql`,
  `crates/sekisho-store/src/agents.rs`, `crates/sekisho-core/src/agents.rs`
- Modify: `crates/sekisho-core/src/{lib,names}.rs`,
  `crates/sekisho-store/src/{lib,users,groups,offboarding,environments}.rs`,
  `crates/sekisho-store/src/catalog/entries.rs` (entry owners),
  `crates/sekisho-server/src/api/users.rs` (agents are not people)
- Test: `crates/sekisho-store/tests/agents.rs`,
  `crates/sekisho-core/tests/agents.rs`
- Docs: none yet; nothing is visible until Task 5.

- Produces, in `sekisho_core::names`: `AgentName` (the group-name rule:
  1 to 63 lowercase letters, digits and hyphens, starting and ending with a
  letter or a digit).
- Produces, in `sekisho_core::agents`: `enum AgentLevel { Run, Call,
  Manage }` (`as_str`, `parse`); `struct AccessGrant { level, subject:
  Subject }`, `enum Subject { User(Uuid), Group(String) }`; `fn
  held(grants: &[AccessGrant], person: Uuid, access: &Access, admin: bool)
  -> BTreeSet<AgentLevel>` (admins hold all three).
- Produces, in the store: `Agent { id: Uuid, name: AgentName, description:
  String, entry: Option<EntryKey>, created_by: Uuid, disabled: bool,
  created_at }`; `create_agent(&AgentName, description: &str, created_by:
  Uuid) -> Result<Agent>`, `agent(&AgentName)`, `list_agents()`,
  `update_agent(&AgentName, description: Option<&str>)`,
  `set_agent_link(&AgentName, Option<&EntryKey>)`, `set_agent_disabled(&
  AgentName, bool)`, `grant_access(&AgentName, AgentLevel, &Subject,
  granted_by: Uuid)`, `revoke_access(&AgentName, AgentLevel, &Subject)`,
  `agent_grants(&AgentName) -> Vec<AccessGrant>`.
- Migration `0022_agents.sql`: `users.kind text NOT NULL DEFAULT 'person'
  CHECK (kind IN ('person','agent'))` with a CHECK that an agent has no
  `dex_subject`, is not `local`, not `admin` and has `email = ''`; `agents
  (id uuid PRIMARY KEY REFERENCES users, name text UNIQUE, description,
  entry_id uuid UNIQUE REFERENCES catalog_entries, created_by uuid NOT NULL
  REFERENCES users, created_at)`; `agent_access (id, agent_id REFERENCES
  agents ON DELETE CASCADE, level CHECK IN ('run','call','manage'), user_id
  uuid REFERENCES users, group_name text, granted_by, granted_at,
  CHECK ((user_id IS NULL) <> (group_name IS NULL)))` with two partial unique
  indexes. Notifies `ChangeKind::Agents` (new) on every write.

- [ ] **Step 1: Write the failing tests.** Core: `admins_hold_every_level`,
  `a_group_grant_counts_for_a_member_of_that_group_only`, `an_idp_group_
  grant_matches_the_connector_name`, `a_disabled_person_holds_nothing`.
  Store: `an_agent_is_made_with_a_user_row_of_its_own_kind`;
  `an_agent_is_not_listed_among_people` (`list_users`, the users API and
  the offboarding picker leave agents out); `an_agent_cannot_be_made_an_
  admin`; `an_agent_cannot_sign_in` (a Dex sign-in never matches it);
  `an_agent_cannot_own_an_environment_entry_or_source` (environments,
  catalog entries, offboarding's new owner: each refused with a
  Validation error naming the field); `an_agent_cannot_be_given_access_to_
  an_agent` (a grant whose user is an agent is refused); `two_agents_cannot_
  share_a_name_or_an_entry`; `the_link_must_be_an_a2a_entry`;
  `disabling_an_agent_is_not_offboarding_it` (`offboard` of an agent is
  refused: disable it instead); `an_agent_may_join_a_group` (the store
  allows it: only the API restricts who adds it, Task 5).
- [ ] **Step 2: Run** `cargo test -p sekisho-core -p sekisho-store` in
  WSL2. Expected: FAIL.
- [ ] **Step 3: Implement** the migration, `AgentName`, the core module and
  the store functions. One transaction creates the `users` and `agents`
  rows. Lock order: users, then agents, then entries (as the catalog
  locks them).
- [ ] **Step 4: Run** the tests: PASS. `cargo fmt --check` and clippy.
- [ ] **Step 5:** Ask, then commit `feat(store): agents as service
  accounts, with their access levels (D334, D335)`.


