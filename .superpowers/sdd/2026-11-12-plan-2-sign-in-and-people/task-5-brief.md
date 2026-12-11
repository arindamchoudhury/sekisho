### Task 5: Session tokens through the hooks, invalid keys, and the person charged

**Files:**
- Modify: `crates/sekisho-hooks/src/{cache,credential,authz,extproc,ratelimit,tally}.rs`, `crates/sekisho-hooks/tests/{cache,authz,extproc,ratelimit}.rs`, `crates/sekisho-gateway/src/render.rs`, `crates/sekisho-gateway/tests/{render.rs,golden/basic.yaml}`
- Create: `crates/sekisho-testkit/src/people.rs` (test helpers), `crates/sekisho-testkit/Cargo.toml` deps

**Interfaces:**
- Consumes: Tasks 1, 3 and 4.
- Produces:
  - `AuthCache::load(&Store, issuer: String)`; it reloads on `Keys | Environments | Users | Sessions | SigningKeys` and every 30 s.
  - `CachedKey.owner: Uuid`; `CachedUser { id: Uuid, access: Access, admin_mark: bool }`; `CachedEnvironment { name: EnvName, access_groups: Vec<String>, owner: Option<Uuid> }`.
  - `AuthCache::{user(&Uuid), environment(&EnvName), session_ended(&Uuid) -> bool, public_key(&str) -> Option<PublicKey>, issuer() -> &str}`; `AuthCache::user_or_load(&self, &Store, &Uuid) -> Result<Option<CachedUser>>`: a user missing from the cache (signed in since the last reload) is read once from the database and kept until the next reload.
  - `credential::authenticate(cache, store, authorization: Option<&str>, now) -> Authenticated`, with `Authenticated { Key { key: CachedKey, owner: CachedUser }, Session { user: CachedUser, session: Uuid }, Refused(Refusal) }`. `sek_` tokens follow plan 1's path; JWTs are verified with the cache's keys, then the session must not be ended and the user must be enabled.
  - `extAuthz` answers:

    | Status | When | Body |
    |---|---|---|
    | 200 | allowed | headers `x-sekisho-key: <id>` (`none` for a session), `x-sekisho-person: <user ID>`, `x-sekisho-env` |
    | 401 | malformed credential | `{"error":"unauthorized"}`, as plan 1 |
    | 401 | a JWT that fails verification / has expired / whose session ended or user is disabled | `{"error":"unauthorized","reason":"invalid_token" \| "token_expired" \| "session_ended"}` |
    | 403 | plan 1's key reasons, plus a key whose owner can't use the environment, or a session whose user can't | `reason` `invalid` / `no_access` |
    | 429 | a budget used up (person budgets now by user ID) | as plan 1 |

  - The stream guard authenticates on the request headers (`user_or_load` included) and then, before each answer: a key as plan 1 plus `invalid`; a session ended or a disabled user ends the stream (`ImmediateResponse` 403, `{"error":"forbidden","reason":"session_ended"}`). A JWT's expiry is not checked after the first message.
  - `ratelimit::Payer { person: Uuid, key: Option<EnvKeyId> }` (`Display`: `key <id>` or `person <id>`) replaces `CachedKey` in `Report` and `EnvKeyId` in `tally::Start`; `charge_budgets(&Payer, &EnvName, MicroUsd)` uses `applicable_budgets(env, payer.key.as_ref(), payer.person)`. A call whose `person` entry isn't a UUID charges nothing and logs a warning; `key` `none` means no key.
  - Rendering: `extAuthz`'s `protocol.http.metadata` adds `person: 'response.headers["x-sekisho-person"]'`; every spend descriptor adds the entry `{key: person, value: extauthz.person}`.
  - `sekisho_testkit::people::{person(&Store, email, groups: &[&str]) -> Uuid, admin(&Store, email) -> Uuid, session_token(&Store, &SecretBox, issuer, user) -> (String /* access */, Uuid /* session */)}`.

- [ ] **Step 1: Write the failing tests:**

```rust
// tests/authz.rs
#[tokio::test] async fn a_session_token_is_allowed_and_names_its_person() { /* 200, x-sekisho-key none, x-sekisho-person = user */ }
#[tokio::test] async fn forged_and_foreign_tokens_are_refused() {
    // Task 1's set through the hook → 401 invalid_token; expired → token_expired; no database read
    // (a store whose pool is closed still answers 401)
}
#[tokio::test] async fn an_ended_session_or_disabled_user_is_401_session_ended() {}
#[tokio::test] async fn a_session_without_access_is_403_no_access() {}
#[tokio::test] async fn a_key_whose_owner_lost_access_is_403_invalid_until_access_returns() {}
#[tokio::test] async fn a_new_users_first_request_is_found() { /* user created after the cache loaded → 200 */ }
#[tokio::test] async fn person_budgets_refuse_a_session() { /* 429 budget_exhausted */ }
// tests/extproc.rs
#[tokio::test] async fn ending_a_session_cuts_its_stream() {}
#[tokio::test] async fn disabling_the_user_cuts_their_stream() {}
#[tokio::test] async fn an_expiring_token_keeps_its_stream() { /* clock moved past exp between chunks → still echoed */ }
#[tokio::test] async fn an_invalid_key_cuts_its_stream() {}
// tests/ratelimit.rs
#[tokio::test] async fn a_session_is_charged_to_its_person() {}
#[tokio::test] async fn a_key_is_charged_to_its_key_and_owner() {}
#[tokio::test] async fn a_call_without_a_person_charges_nothing() {}
// tests/cache.rs
#[tokio::test] async fn an_ended_session_reaches_other_replicas_within_one_second() {}
#[tokio::test] async fn ended_sessions_leave_the_cache_after_65_minutes() {}
// sekisho-gateway tests/render.rs
#[test] fn descriptors_name_the_person() { /* every descriptor has person = extauthz.person; validate() passes */ }
```

- [ ] **Step 2: Run** `cargo test -p sekisho-hooks -p sekisho-gateway` — Expected: FAIL.
- [ ] **Step 3: Implement.** Update the existing hooks tests for `person` entries and owners as user IDs; regenerate `golden/basic.yaml` and review the diff by hand (only the `person` metadata and entries change). Validate one rendered config with `bash .claude/skills/working-with-agentgateway/validate.sh`.
- [ ] **Step 4: Run** `cargo test --workspace` — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-hooks crates/sekisho-gateway crates/sekisho-testkit` — `feat(hooks): session tokens, invalid keys and charges to the person`.

