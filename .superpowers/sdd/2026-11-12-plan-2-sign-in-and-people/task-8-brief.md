### Task 8: Local accounts, the first admin and recovery

**Files:**
- Create: `crates/sekisho-auth/src/local.rs`, `crates/sekisho-auth/tests/local.rs`
- Modify: `crates/sekisho-auth/src/{pages,lib}.rs`, `crates/sekisho-auth/Cargo.toml` (`bcrypt`), `Cargo.toml`, `Cargo.lock`, `crates/sekisho-server/src/main.rs` (`admin-link`)

**Interfaces:**
- Consumes: Tasks 2–4, 6.
- Produces:
  - `local::check_password(&str) -> Result<(), PasswordError>` (12 characters, 72 bytes); `local::hash_password(&str) -> String` (bcrypt, cost 12).
  - `local::invite(&AuthState, email, name) -> Result<(User, SetupLink)>`, `SetupLink { url: Url, expires_at }` (`<public>/setup/<token>`).
  - `local::reset(&AuthState, &Uuid) -> Result<SetupLink>`: Dex `delete_password`, end sessions (`password_reset`), delete the Dex token, a new link.
  - `local::delete(&AuthState, &Uuid) -> Result<()>`: Dex `delete_password`, disable the user.
  - `GET|POST /setup/{token}`: password and confirmation; `put_password` to Dex with the user's `local_dex_user_id` (create, else update), then `use_setup_link`; a link made with `make_admin` marks the user admin. Errors re-show the form with a message; a used, expired or unknown link shows an error page.
  - `GET|POST /setup`: while `setup_completed()` is false, a form for the bootstrap token, email, name, password and confirmation; it creates the local user, its Dex password and the admin mark, and completes the setup. Afterwards 404 with "Sekisho is set up; sign in." A wrong token re-shows the form, after a 1 s delay.
  - `sekisho admin-link --email <address>` (needs `SEKISHO_DATABASE_URL` and `SEKISHO_PUBLIC_URL`): finds or creates the local user, enables it, and prints a `make_admin` setup link. It makes no Dex call.

- [ ] **Step 1: Write the failing tests:**

```rust
#[tokio::test] async fn setup_creates_the_first_admin_once() {}
#[tokio::test] async fn setup_needs_the_bootstrap_token() {}
#[tokio::test] async fn a_setup_link_sets_the_password_in_dex_once() { /* FakeDex got a $2 bcrypt hash of cost 12 and the local user id */ }
#[tokio::test] async fn passwords_follow_the_rules() { /* 11 characters, 73 bytes, a mismatched confirmation → form again */ }
#[tokio::test] async fn the_password_never_reaches_the_database_or_the_log() {
    // pg_dump-like scan of every text and bytea column, and a captured tracing subscriber: no plaintext
}
#[tokio::test] async fn a_reset_removes_the_old_password_and_ends_sessions() {}
#[tokio::test] async fn admin_link_recovers_a_local_admin() {}
```

- [ ] **Step 2: Run** `cargo test -p sekisho-auth --test local` — Expected: FAIL.
- [ ] **Step 3: Implement.** bcrypt moves from `[dev-dependencies]` to `[dependencies]`; if `Cargo.lock` changes, run `pin-versions.sh --lock --since HEAD`.
- [ ] **Step 4: Run** `cargo test -p sekisho-auth` and `cargo test -p sekisho-server` — Expected: PASS.
- [ ] **Step 5: Commit** `Cargo.toml Cargo.lock crates/sekisho-auth crates/sekisho-server` — `feat(auth): local accounts, first admin and admin-link`.

