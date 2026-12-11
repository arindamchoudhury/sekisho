### Task 3: People in the store

**Files:**
- Create: `crates/sekisho-store/migrations/0005_people.sql`, `crates/sekisho-store/src/{users,groups,sessions,offboarding}.rs`, `crates/sekisho-store/tests/people.rs`
- Modify: `crates/sekisho-store/src/{environments,keys,budgets,notify,error,lib}.rs`, the existing store tests' fixtures, `crates/sekisho-hooks` and `crates/sekisho-server` call sites (owners and persons become user IDs; behaviour unchanged until Task 5 and Task 9)

**Interfaces:**
- Consumes: Task 1's `Access`, `can_use`, `GroupName`, `with_access`.
- Produces:
  - Migration `0005_people.sql`:
    - `users (id uuid pk, email text, name text default '', dex_subject text unique, dex_connector text, local boolean default false, local_dex_user_id text unique, admin boolean default false, idp_groups text[] default '{}', disabled_at, idp_refused_at, idp_checked_at, last_sign_in_at, created_at)`, with `CHECK (local = (local_dex_user_id IS NOT NULL))` and a unique index on `lower(email)` where `local`;
    - `groups (id uuid pk, name text unique, created_at)` with the name rule; `group_members (group_id → groups on delete cascade, user_id → users, pk both)`;
    - `sessions (id uuid pk, user_id → users, client_id text, refresh_sha256 bytea unique, previous_refresh_sha256 bytea, rotated_at, idle_expires_at, created_at, last_refreshed_at, ended_at, end_reason text)`, indexed on `user_id` and `previous_refresh_sha256`;
    - existing owners and persons become users: one `users` row (`email` = the text, no subject) per distinct `env_keys.owner` and `budgets.person`; then `env_keys.owner_id` and `budgets.person_id` reference them and the text columns go. `budgets`' scope `CHECK` (PostgreSQL named it `budgets_check`) is recreated over `person_id`;
    - `environments.owner_id uuid → users`, NULL only for environments saved before this plan.
  - `ChangeKind::{Users, Sessions}` (in `ALL`).
  - `User { id: Uuid, email, name, local, admin, idp_groups: Vec<String>, groups: Vec<GroupName>, dex_subject: Option<String>, dex_connector: Option<String>, disabled_at, idp_refused_at, last_sign_in_at, created_at }`, `User::access(&self) -> Access`.
  - `SignIn { subject, email, name, groups: Vec<String>, connector_id, connector_user_id: String }`; `SignInOutcome { User(User), Disabled, UnknownLocalAccount }`.
  - `Store::sign_in(&self, &SignIn, now) -> Result<SignInOutcome>`:
    - connector `local`: the user whose `local_dex_user_id` equals `connector_user_id`, else `UnknownLocalAccount`;
    - otherwise the user with that `dex_subject`, else a new user;
    - **never by email**;
    - updates email (not for local accounts), name, `idp_groups`, `dex_subject`, `dex_connector`, `last_sign_in_at`, clears `idp_refused_at`; notifies `Users` when the user is new or their groups changed.
  - `Store::{user(&Uuid), list_users(), set_admin(&Uuid, bool), set_disabled(&Uuid, bool, now)}`; disabling ends the user's sessions (`disabled`) and notifies `Users` and `Sessions`.
  - `Store::create_local_user(email, name) -> Result<User>` (email lowercased and trimmed; `local_dex_user_id` a new UUID string; a second local account with the email is `Conflict`); `Store::local_user_by_email(&str) -> Result<Option<User>>`.
  - Groups: `create_group(&GroupName)`, `delete_group(&GroupName)`, `list_groups() -> Vec<(GroupName, Vec<Uuid>)>`, `add_member(&GroupName, &Uuid)`, `remove_member(&GroupName, &Uuid)`; all notify `Users`.
  - Sessions (this task: only what ending needs): `end_user_sessions(&mut PgConnection, &Uuid, reason: &str, now) -> Result<u64>`, `end_session(&Uuid, reason, now)`, `end_connector_sessions(connector_id: &str, reason, now) -> Result<u64>` (every session of users whose latest sign-in came through that connector). Each notifies `Sessions`.
  - `EnvironmentSpec.owner: Option<Uuid>`; `upsert_environment(spec, actor: Uuid)`: a new environment's owner defaults to `actor`; an update without an owner keeps the stored one, or takes `actor` when there is none; the owner must be an enabled user (`Validation` on `owner`). `Environment` gains `owner: Option<Uuid>`.
  - Keys: `EnvKey.owner: Uuid`; `create_key(&EnvName, owner: Uuid, name, expires_at)` refuses an owner who can't use the environment (`Validation` on `environment`); `list_keys` and `list_user_keys(&Uuid)` answer each key's `state(now)` already combined `with_access`.
  - Budgets: `BudgetScope::Person { person: Uuid, environment: Option<EnvName> }` (an unknown user is `Validation` on `person`); `applicable_budgets(env: &EnvName, key: Option<&EnvKeyId>, person: Uuid)`.
  - `AuthSnapshot { keys, environments: Vec<EnvAccess>, users: Vec<UserAccess>, ended_sessions: Vec<Uuid>, public_keys }` with `EnvAccess { name, access_groups, owner }` and `UserAccess { id, access: Access, admin_mark: bool }` (`admin_mark` is the admin's mark only; admin groups are applied by the server); `auth_snapshot(now)` lists sessions ended within the last 65 min. (`public_keys` arrives in Task 4; empty here.)
  - `Store::offboard(&self, user: &Uuid, new_owner: Option<Uuid>, now) -> Result<Offboarded>`, one transaction: refuse (`Validation` on `new_owner`) when the person owns environments and no new owner is named (the message lists them), or the new owner is the person, unknown or disabled; disable the person; end their sessions (`offboarded`); revoke their active keys; hand their environments to the new owner. Notifies `Users`, `Sessions`, `Keys`, `Environments`. `Offboarded { dex_subject: Option<String>, ended_sessions: u64, revoked_keys: Vec<EnvKeyId>, handed_over: Vec<EnvName> }`. (Task 4 adds deleting the person's Dex token row to the same transaction.)

- [ ] **Step 1: Write the failing tests** (`tests/people.rs`):

```rust
#[tokio::test] async fn sign_in_creates_then_finds_by_subject() {}
#[tokio::test] async fn sign_in_never_links_by_email() {
    // a local admin ada@example.com; a GitHub sign-in with the same verified email → a new, non-admin user
}
#[tokio::test] async fn local_accounts_sign_in_by_their_dex_user_id() { /* unknown local id → UnknownLocalAccount */ }
#[tokio::test] async fn a_disabled_user_cannot_sign_in() {}
#[tokio::test] async fn sign_in_replaces_idp_groups_and_keeps_sekisho_groups() {}
#[tokio::test] async fn migrated_owners_become_users() {
    // run migrations 1–4 with a filtered sqlx::migrate::Migrator, insert plan-1 rows
    // (a key owned by "ci@example.com", a person budget), run all → owner_id and person_id set
}
#[tokio::test] async fn keys_need_an_owner_who_can_use_the_environment() {}
#[tokio::test] async fn a_key_is_invalid_while_its_owner_lacks_access() {
    // owner leaves the group → list_keys state Invalid; joins again → Active; disabled → Invalid
}
#[tokio::test] async fn environment_owner_defaults_to_the_creator() { /* and must be enabled */ }
#[tokio::test] async fn offboarding_hands_over_revokes_and_ends() {}
#[tokio::test] async fn offboarding_refuses_a_bad_new_owner() {
    // owns environments + no new owner; new owner = self; unknown; disabled → Validation on new_owner, nothing changed
}
#[tokio::test] async fn disabling_ends_sessions() {}
#[tokio::test] async fn groups_and_members() { /* duplicate → Conflict; deleting a group drops memberships; notifies Users */ }
#[tokio::test] async fn auth_snapshot_lists_people() { /* effective groups; env access groups; only recently ended sessions */ }
```

- [ ] **Step 2: Run** `cargo test -p sekisho-store --test people` — Expected: FAIL.
- [ ] **Step 3: Implement.** Effective groups are computed in Rust from `idp_groups` and memberships, so `access::can_use` is the only access rule. Update the existing store, hooks and server tests' fixtures (a person in a group, environments with that access group).
- [ ] **Step 4: Run** `cargo test --workspace` — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-store crates/sekisho-hooks crates/sekisho-server` — `feat(store): users, groups, owners and offboarding`.

