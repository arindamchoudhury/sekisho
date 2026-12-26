# Task 11 report: sessions end at an absolute limit (D353, D366)

Status: DONE_WITH_CONCERNS (Steps 1 to 5; nothing committed). The e2e test is
written and compiles, and has **not been run**: the controller runs e2e.

## What was built

- **Migration 0029**, the brief's SQL with a comment header. One end,
  `absolute_expires_at`; `idle_expires_at` is gone; no default.
- **Store.** `create_session_for` reads the setting on its own transaction
  and stores the end in whole seconds, rounded down. `rotate` moves no end.
  `begin_refresh` checks in the brief's order and answers
  `RefreshCheck::Expired`. `session_live` reads the end.
  `end_expired_sessions` (500 a transaction, `skip locked`, one record each,
  `Sessions` announced) replaces `end_idle_sessions`.
  `purge_sign_in_records` only deletes. `SESSION_IDLE` became the private
  `CLIENTS_KEPT`. Records of `absolute_limit` hold `expired_at`.
- **Setting** `session_lifetime_hours`: 168 by default, 1 to 720, fail closed
  when unreadable, `setting.changed` recorded in the same transaction under
  `lock_settings`. A comment at the maximum says that more than 30 days needs
  an idle end again.
- **Tokens.** `exp` is the earlier of `now + access_lifetime` and the end;
  `expires_in` is `exp - iat`. A refresh whose session ran out while Dex
  answered ends the session through its lock, commits, records
  `session_expired` and answers `invalid_grant`; it rotates and stores nothing.
- **Server.** `start_session_ends` every 60 s in a task of its own, first tick
  at once, started in `main.rs`; `GET`/`PUT /api/v1/sign-in-settings`;
  `audited.rs`; `"setting."` in the testkit's `CHANGES`; the comment in
  `e2e/dex.yaml`.
- **Docs**: the seven pages the brief names, and `docs/README.md` (below).

## RED

`cargo build --tests --keep-going` on the store, auth, hooks, mcp, server and
e2e crates with the new tests and no source change: exit 101. The tests failed
to compile for what was missing (`end_expired_sessions`,
`session_lifetime_hours`, `set_session_lifetime_hours`,
`RefreshCheck::Expired`, `absolute_expires_at`, `start_session_ends`, and
`purge_sign_in_records` without its context). One more error was a mistake in
my own test (a formatted SQL string without `AssertSqlSafe`), since fixed.

That says little about the tests that compiled already (auth, mcp, the API
test), which I did not run before the change. So each rule was broken in turn
in the finished code, in the WSL copy only, and the suites run:

| Rule broken | Tests that failed |
|---|---|
| `exp` not capped | `an_access_token_never_outlives_its_session`, `an_exchanged_token_ends_with_the_session`, `an_mcp_clients_session_has_the_same_end`, `it_ends_with_the_session` |
| `expires_in` always an hour | `an_access_token_never_outlives_its_session`, `an_mcp_clients_session_has_the_same_end` |
| no check after Dex answered | `a_refresh_that_crosses_the_end_is_refused` |
| a refresh moves the end | `refreshing_never_moves_the_absolute_end`, `a_new_limit_applies_to_new_sessions_only`, `a_session_isnt_live_from_its_end_on`, `refresh_tokens_rotate_and_are_stored_hashed`, and two more |
| `session_live` ignores the end | `a_session_past_its_end_gets_no_token` (mcp), `an_exchanged_token_ends_with_the_session` |
| still live at the end itself (refresh; `session_live`) | `a_session_isnt_live_from_its_end_on`, each time |
| end not in whole seconds | `a_new_limit_applies_to_new_sessions_only`, `refresh_tokens_rotate_and_are_stored_hashed` |
| shorter setting ignored | `a_new_limit_applies_to_new_sessions_only` |
| the loop stops after a failure | `sessions_past_their_end_are_ended_by_themselves` |
| only one transaction of 500 | `one_replica_ends_every_session_past_its_end` |
| `Sessions` not announced | `sessions_past_their_end_are_announced`, and two older tests |

Two gaps this showed are closed. The brief's test with 600 rows and two callers
passes even if each caller ends only one batch, so I added
`one_replica_ends_every_session_past_its_end` (501 rows, one caller).
`a_new_limit_applies_to_new_sessions_only` now reads the refreshed session's
end back from the database.

Not broken on purpose: the API test, the admin-change tests, the migration
test and the hooks test. The Dex test passes at once, as the brief expects.

## GREEN (WSL2, final code)

```
cargo fmt --check                                          fmt exit 0
cargo clippy --workspace --all-targets -- -D warnings      clippy exit 0
cargo test --no-fail-fast -p sekisho-store -p sekisho-auth -p sekisho-hooks
  -p sekisho-mcp -p sekisho-server -p sekisho-testkit      test exit 0
```

83 result lines, 1394 passed, 0 failed (summed from the log). No flaky test
was seen. The full workspace and e2e were not run.

## Files changed

- Created: `crates/sekisho-store/migrations/0029_session_absolute_end.sql`,
  `crates/sekisho-server/src/api/sign_in_settings.rs`
- Source: `crates/sekisho-store/src/{sessions,install,lib}.rs`,
  `src/audit/change.rs`; `crates/sekisho-core/src/audit.rs` (comment);
  `crates/sekisho-auth/src/tokens.rs`;
  `crates/sekisho-server/src/{app,main}.rs`, `src/api/{mod,audited}.rs`;
  `crates/sekisho-testkit/src/audit.rs`; `e2e/dex.yaml` (comment)
- Tests: store `sign_in_state`, `account_events`, `admin_changes`, `people`,
  `oauth_clients`; auth `oauth`, `mcp_sign_in`, `exchange`, `exchange_agent`,
  `dex`, `common/mod.rs`; mcp `exchange`; hooks `extproc`; server `people`,
  `api`, `audit_coverage`; e2e `people`
- Docs: `people-and-sign-in`, `running`, `api`, `audit`, `cli`, `mcp`,
  `gateway`, `README` (all in `docs/`)

## Choices the brief didn't settle

- `purge_sign_in_records` lost its `AuditContext`, which it no longer uses.
- Extra tests: `a_reused_token_past_the_end_ends_the_session_as_reused`,
  `an_unreadable_limit_opens_no_session`,
  `sessions_past_their_end_are_announced`,
  `one_replica_ends_every_session_past_its_end`. The server test also covers
  the first tick and a tick after a failure.
- `docs/README.md` also said to stop old replicas "before the first new
  `serve`"; it now says "before `sekisho migrate`", as `running.md` does.
- `people-and-sign-in.md` said about the ES384 upgrade "Nobody signs in
  again", which is no longer true for old sessions. It now says that nobody
  has to because of the new key.
- The root `README.md` is unchanged: it says nothing about when sessions end.

## Self-review

- Read the diff against the brief. The leftover grep for the old names finds
  only migrations up to 0028 and the upgrade test, which writes the old column
  on purpose. No `--help` text mentions the old rule.
- LF everywhere, `git diff --check` clean, no new dependency, no secret.

## Concerns

1. **e2e `a_session_ends_at_its_limit` has only been compiled.** It takes up
   to about 90 s, since it waits for the minute's look.
2. A stored limit that can't be read stops sign-ins, as asked, and also makes
   the `PUT` that would repair it fail, because that reads the value before.
   The API can't write such a value; mending one takes SQL.
3. A whole number too large for an `i64` is answered 400, not 422: it fails
   as JSON.
4. A subject token from before the upgrade, exchanged *before* the session's
   end, still gives a token whose `exp` can be later than the end. It stops
   working when the minute's look ends the session.
5. My runner scripts `run.sh` and `w` first went to the shared scratchpad's
   root and may have replaced files of the same names there. Later ones are
   in its `t11/` folder.
6. `~/sekisho` in WSL holds a copy of this checkout. The deliberately broken
   sources were restored there and the sources touched before the final run,
   so its builds are of the real code.

## Fix round 1 (the judge's J1 to J7)

No product code changed.

- **J1** `docs/gateway.md`: `token_expired` for a token for an agent now says
  that its time is up, an hour at most and never past the session.
  `docs/agents.md`: when the session's time is up, 401 `token_expired`.
- **J2** Root `README.md`: the access token's hour and the session's end, that
  sentence only, on top of commits `1ec2c8d` and `08b3074`. "The root
  `README.md` is unchanged: it says nothing about when sessions end", above,
  was wrong.
- **J3** `docs/people-and-sign-in.md`: the new key ends no session, but the
  same upgrade ends those whose sign-in is older than 7 days.
- **J4** Same page, both places: disabling someone also removes their connected
  accounts; enabling them brings back the keys, not the accounts.
- **J5** `docs/README.md`: what is not proven end to end about the limit.
  **True only if e2e `a_session_ends_at_its_limit` passes**; I haven't seen
  that run's result.
- **J6** New test `a_sessions_limit_leaves_keys_and_connected_accounts` in
  `crates/sekisho-store/tests/account_events.rs`, as the judge describes it.
- **J7** The long comment in `sign_in_state.rs` is wrapped.

The wording is the judge's; lines are wrapped to fit each page. The new links'
headings (`How long a session lasts`, `What it needs`, `Connecting your
accounts`) exist.

J6's two breaks, one at a time and in the WSL copy only, from the log:

```
== unbroken
test a_sessions_limit_leaves_keys_and_connected_accounts ... ok
== forget_users in end_expired_sessions
test a_sessions_limit_leaves_keys_and_connected_accounts ... FAILED
assertion `left == right` failed: the minute's look
== forget_users in begin_refresh's expired branch
test a_sessions_limit_leaves_keys_and_connected_accounts ... FAILED
assertion `left == right` failed: a refresh
restored: same as the checkout
```

Final code, WSL2, after the e2e run had ended:

```
cargo fmt --check                                       fmt exit 0
cargo clippy --workspace --all-targets -- -D warnings   clippy exit 0
cargo test -p sekisho-store --no-fail-fast              test exit 0
```

`sekisho-store`: 22 result lines, 417 passed, 0 failed (summed from the log).
The full workspace was not run.
