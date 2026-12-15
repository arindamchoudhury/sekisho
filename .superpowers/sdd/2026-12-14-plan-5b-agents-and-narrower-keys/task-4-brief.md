### Task 4: Agent keys (D336)

An agent's keys are environment keys it owns, bound to the person who made
them.

**Files:**
- Create: `crates/sekisho-store/migrations/0023_agent_keys.sql`,
  `crates/sekisho-store/src/agent_keys.rs`
- Modify: `crates/sekisho-store/src/{keys,offboarding,lib,notify}.rs`
  (`ChangeKind::Agents`), `crates/sekisho-hooks/src/{cache,credential,authz,a2a}.rs`
- Test: `crates/sekisho-store/tests/agent_keys.rs`,
  `crates/sekisho-hooks/tests/agent_keys.rs`,
  `crates/sekisho-store/tests/offboarding.rs`
- Docs: `docs/environments-and-keys.md` (agent keys: creator, 90 days, no
  personal connections, `invalid`, rotation), `docs/people-and-sign-in.md`
  (offboarding revokes the agent keys a person made and says who else Runs
  and Manages each agent)

**Interfaces:**
- Migration `0023`: `env_keys.created_by uuid REFERENCES users` (NULL for a
  person's own keys) and `CHECK (created_by IS NULL OR (expires_at IS NOT
  NULL AND expires_at <= created_at + interval '90 days' AND NOT
  personal_connections))`.
- `EnvKey` gains `creator: Option<Uuid>`.
- Store: `create_agent_key(agent: &AgentName, environment: &EnvName,
  creator: Uuid, name: &str, expires_at: OffsetDateTime) -> Result<(EnvKey,
  String)>` (refused when the agent is disabled or can't use the
  environment, when the creator can't use it, or when the expiry is past
  now + 90 days); `rotate_agent_key(id: &EnvKeyId, creator: Uuid, name:
  &str, expires_at: OffsetDateTime, now) -> Result<(EnvKey, String)>` (the
  new key copies the old one's limits once Task 7 adds them; the old key's
  `expires_at` becomes the earlier of its own and now + 24 h).
- `Offboarded` gains `agent_keys: Vec<(EnvKeyId, AgentName)>` (revoked) and
  `agents: Vec<AgentCover { agent: AgentName, run: Vec<Subject>, manage:
  Vec<Subject>, admins_only: bool }>`: the grants that remain once the
  leaver's are gone; `admins_only` when none remain.
- Hooks: `AuthSnapshot` gains `agent_grants: Vec<(Uuid, Vec<AccessGrant>)>`;
  `AuthCache` holds the admin groups (from `SEKISHO_ADMIN_GROUPS`) and
  `fn key_refusal(&self, key: &CachedKey, owner: &CachedUser, env:
  &CachedEnvironment, now) -> Option<&'static str>` is the one place a key
  is judged: today's `refusal` and `can_use`, plus, for a key with a
  creator, `invalid` unless the creator exists, isn't disabled, holds Run on
  the agent (`sekisho_core::agents::held`, admin groups applied) and can use
  the environment. The model, MCP and A2A paths in `authz.rs` call it
  instead of repeating the checks.

- [ ] **Step 1: Write the failing store tests:**
  `an_agent_key_expires_within_90_days` (91 days refused, 90 accepted, none
  refused), `an_agent_key_never_uses_personal_connections`,
  `a_key_cannot_be_made_for_an_environment_the_agent_cannot_use`,
  `a_key_cannot_be_made_by_someone_who_cannot_use_the_environment`,
  `a_disabled_agent_gets_no_new_keys`, `rotating_makes_a_new_key_and_ends_
  the_old_one_within_24_hours` (the old one's expiry is the earlier of its
  own and now + 24 h; a key already expiring sooner keeps that),
  `a_person_cannot_rotate_into_a_longer_life_than_90_days`,
  `offboarding_revokes_the_agent_keys_the_person_made` (their own keys too),
  `offboarding_names_who_else_runs_and_manages_each_agent` and
  `an_agent_with_no_one_else_is_left_with_admins`.
- [ ] **Step 2: Write the failing hooks tests** (`authz.rs`-style, as the
  existing key tests): `an_agent_key_is_refused_while_its_creator_lacks_run`
  (grant Run by a group, remove the member, reload: `invalid`; add back:
  works), `...creator_is_disabled`, `...creator_cannot_use_the_environment`,
  `an_admin_creator_holds_run_through_an_admin_group`,
  `the_same_judgment_on_models_mcp_and_a2a` (one parametrised test),
  `a_revoked_creators_key_stays_revoked_after_they_return`, and
  `an_agent_keys_spend_is_charged_to_the_agent` (the payer is the agent's
  user ID; a person budget on the agent counts it).
- [ ] **Step 3: Run** both in WSL2: FAIL.
- [ ] **Step 4: Implement** the migration, store functions, `Offboarded`,
  snapshot, cache and `key_refusal`; route the three `authz.rs` paths
  through it. Emit a `tracing` event with target `audit` for each key
  creation, rotation and revocation, naming the agent, the key and its
  creator (D345), and for each use of an agent key the same plus the
  environment. Add a test that captures the events.
- [ ] **Step 5:** Docs as listed. `cargo test -p sekisho-store -p
  sekisho-hooks`, then `cargo test --workspace`, fmt, clippy.
- [ ] **Step 6:** Ask, then commit `feat: agent keys bound to their
  creators, revoked at offboarding (D336)`.

---

