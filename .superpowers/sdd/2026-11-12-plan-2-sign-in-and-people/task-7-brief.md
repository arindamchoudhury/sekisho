### Task 7: The device flow

**Files:**
- Create: `crates/sekisho-auth/src/device.rs`, `crates/sekisho-auth/tests/device.rs`
- Modify: `crates/sekisho-auth/src/{oauth,pages,lib}.rs`

**Interfaces:**
- Consumes: Task 4's device store calls, Task 6's callback and token endpoint.
- Produces:
  - `POST /oauth/device_authorization` (`client_id`; only clients with the device grant): `{device_code, user_code, verification_uri: <public>/oauth/device, verification_uri_complete: …?user_code=…, expires_in: 600, interval: 5}`.
  - `GET /oauth/device[?user_code=]`: a form for the code. `POST /oauth/device` (`user_code`): an unknown or expired code shows an error page; otherwise a confirmation page naming the client, saying "Continue only if you started this sign-in yourself", with *Continue* and *Deny* buttons. `POST /oauth/device/confirm` (`user_code`, `decision`): *Deny* marks it denied; *Continue* starts the Dex leg (a `device` request). The callback approves the device and shows "Signed in. Return to your terminal."
  - `POST /oauth/token` with `grant_type=urn:ietf:params:oauth:grant-type:device_code`: `authorization_pending`, `slow_down`, `access_denied`, `expired_token`, or a new session once.

- [ ] **Step 1: Write the failing tests:**

```rust
#[tokio::test] async fn the_device_flow_issues_a_session() {}
#[tokio::test] async fn polling_too_fast_is_slow_down() {}
#[tokio::test] async fn an_unknown_or_expired_user_code_shows_an_error_page() {}
#[tokio::test] async fn a_denied_device_gets_access_denied() {}
#[tokio::test] async fn device_codes_expire_after_10_minutes() {}
#[tokio::test] async fn user_codes_are_case_and_dash_insensitive() {}
#[tokio::test] async fn a_device_code_issues_tokens_once() {}
#[tokio::test] async fn pages_set_their_security_headers() { /* CSP, Referrer-Policy, Cache-Control on every page */ }
```

- [ ] **Step 2: Run** `cargo test -p sekisho-auth --test device` — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p sekisho-auth` — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-auth` — `feat(auth): device flow`.

