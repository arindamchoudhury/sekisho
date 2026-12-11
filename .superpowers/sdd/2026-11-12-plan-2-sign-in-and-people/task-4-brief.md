### Task 4: Sign-in state in the store

**Files:**
- Create: `crates/sekisho-store/migrations/0006_sign_in_state.sql`, `crates/sekisho-store/src/{oauth_state,signing_keys,setup_links,install,dex_tokens}.rs`, `crates/sekisho-store/tests/sign_in_state.rs`
- Modify: `crates/sekisho-store/src/{sessions,offboarding,keys,notify,lib}.rs`

**Interfaces:**
- Consumes: Task 1's `SigningKey`, `PublicKey`, `random_secret`; Task 3's users and sessions.
- Produces:
  - Migration `0006_sign_in_state.sql`: `install_settings (name pk, value bytea, updated_at)`; `signing_keys (kid pk, seed_ciphertext, public_x bytea (32 bytes), not_before, retired_at, created_at)`; `dex_tokens (user_id pk → users on delete cascade, refresh_ciphertext, updated_at)`; `auth_requests (state_sha256 pk, kind code|device, client_id, redirect_uri, client_state, code_challenge, device_sha256, verifier_ciphertext, nonce, expires_at)`; `auth_codes (code_sha256 pk, client_id, redirect_uri, code_challenge, user_id, expires_at, used_at)`; `device_codes (device_sha256 pk, user_code unique, client_id, status pending|approved|denied|issued, user_id, interval_s, last_polled_at, expires_at)`; `setup_links (token_sha256 pk, user_id, make_admin boolean, expires_at, used_at, created_at)`.
  - `ChangeKind::SigningKeys`.
  - Sessions:
    - `create_session(user, client_id, now) -> Result<(Session, String /* refresh token */)>`;
    - `begin_refresh(presented: &str, client_id: &str, now) -> Result<RefreshCheck>`, where `RefreshCheck { Live(RefreshLock), Unknown, OtherClient, Ended, Idle, ReusedInGrace, Reused }`. `Reused` has already ended the session (`reused`); `Idle` ends it (`idle`). `RefreshLock` holds the transaction and the session row (`FOR UPDATE`): `session()`, `rotate(now) -> Result<String>` (new token; old hash kept as previous with `rotated_at`; `idle_expires_at = now + 30 d`), `end(reason)`, `commit()`;
    - `end_session_by_refresh(presented, client_id, now) -> Result<bool>` (RFC 7009).
  - Dex tokens: `save_dex_token(&SecretBox, user, token)` (replaces); `delete_dex_token(&Uuid)`; `lock_dex_token(&SecretBox, user) -> Result<DexTokenLock>` (`FOR UPDATE`, a transaction of its own): `token() -> Option<String>`, `replace(&str)`, `delete()`, `commit()`. `offboard` now deletes the row in its transaction.
  - OAuth state: `save_auth_request(&SecretBox, NewAuthRequest, now) -> Result<String /* state for Dex */>`; `take_auth_request(&SecretBox, state, now) -> Result<Option<AuthRequest>>` (single use, 10 min); `save_code(NewCode, now) -> Result<String>`; `take_code(code, now) -> Result<Option<CodeGrant>>` (single use, 60 s).
  - Devices: `create_device(client_id, now) -> Result<DeviceStart { device_code, user_code, expires_in, interval }>`; `device_by_user_code(input, now) -> Result<Option<Device>>` (normalises case and dashes); `approve_device(&Device, user)`; `deny_device(&Device)`; `poll_device(device_code, client_id, now) -> Result<DevicePoll>` with `DevicePoll { Pending, SlowDown, Approved(Uuid), Denied, Expired, Unknown }` (`Approved` once, then `Unknown`; polling sooner than the interval is `SlowDown` and adds 5 s).
  - Setup links: `create_setup_link(user, make_admin: bool, now) -> Result<(String, OffsetDateTime)>` (replaces the user's unused links); `setup_link(token, now) -> Result<Option<(User, bool)>>`; `use_setup_link(token, now) -> Result<bool>` (once).
  - Install: `setup_completed() -> Result<bool>`, `complete_setup(now)` (refused when already done); `dex_client_secret(&SecretBox) -> Result<String>` (created once, sealed).
  - Signing keys: `rotate_signing_key(&SecretBox, now, force: bool) -> Result<bool>` under `pg_advisory_xact_lock`: with no key, a key that signs at once; otherwise, when forced or the newest is 30 days old, a key with `not_before = now + 60 s`, older keys retired at that instant; keys retired 65 min ago are deleted; notifies `SigningKeys`. `active_signing_key(&SecretBox, now) -> Result<Option<SigningKey>>` (newest with `not_before <= now`); `published_keys(now) -> Result<Vec<PublicKey>>`. `auth_snapshot` fills `public_keys`.
  - IdP checks: `claim_idp_checks(now, limit) -> Result<Vec<Uuid>>`: enabled users with an active, unexpired key, a Dex token, and `idp_checked_at` older than 24 h or unset, claimed with `FOR UPDATE SKIP LOCKED` by setting `idp_checked_at = now`; `release_idp_check(&Uuid)` (back to unset, so the next sweep tries again); `mark_idp_refused(user, now)` (ends sessions `idp_refused`, deletes the Dex token, notifies `Users`).

- [ ] **Step 1: Write the failing tests** (`tests/sign_in_state.rs`):

```rust
#[tokio::test] async fn refresh_tokens_rotate_and_are_stored_hashed() {}
#[tokio::test] async fn a_reused_refresh_token_within_the_grace_keeps_the_session() { /* ReusedInGrace; the new token still works */ }
#[tokio::test] async fn a_reused_refresh_token_after_the_grace_ends_the_session() { /* Reused; the new token → Ended */ }
#[tokio::test] async fn sessions_end_after_30_idle_days() {}
#[tokio::test] async fn requests_and_codes_work_once_and_expire() {}
#[tokio::test] async fn device_codes_poll_slow_down_and_issue_once() {}
#[tokio::test] async fn user_codes_use_twenty_consonants() { /* 1000 codes: ^[BCDFGHJKLMNPQRSTVWXZ]{4}-[...]{4}$; "abcd efgh" input normalised */ }
#[tokio::test] async fn setup_links_work_once_expire_and_replace_older_ones() {}
#[tokio::test] async fn signing_keys_rotate_and_publish_ahead() {
    // first key signs at once; a forced rotation is published but not active for 60 s;
    // the retired key is published for 65 min, then gone; two concurrent rotations make one key
}
#[tokio::test] async fn dex_tokens_are_sealed_and_locked() {
    // ciphertext ≠ token; a second lock waits for the first and sees its replacement
}
#[tokio::test] async fn idp_checks_are_claimed_once_a_day() { /* two concurrent claims share no user */ }
```

- [ ] **Step 2: Run** `cargo test -p sekisho-store --test sign_in_state` — Expected: FAIL.
- [ ] **Step 3: Implement.** Keep the lock order: a session row before a Dex token row.
- [ ] **Step 4: Run** `cargo test -p sekisho-store` — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-store` — `feat(store): sessions, OAuth state, signing keys and Dex tokens`.

