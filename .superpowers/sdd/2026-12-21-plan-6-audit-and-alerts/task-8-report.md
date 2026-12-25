# Task 8 report: account and sign-in events

Status: DONE. Uncommitted, on `main` at `4d97baa`; nothing staged. Fix round 1 is at the end.

## What was built

- **Core** (`audit.rs`): `AuditContext.credential`, `AuditContext::system()`,
  `acting`; `session.opened`; the brief's reasons in and `logout`, `admin`,
  `cap_narrowed` out; three more collapsing events; `listed`, `cut` and
  `URL_MAX`, which keep `details` below the 4,096 bytes above which the whole
  object is dropped.
- **Store**: `record_many` (500 to a statement); the target in the collapse key
  for `account.*`; every event the brief gives to the store, written in the
  change's own transaction; the hourly purge ends idle sessions before it
  deletes old ones; each ended connection has its reason; `migrate` makes the
  partitions before it prunes.
- **Auth**: `audit_context`, `visitor`, `known`, `sign_in_failed`,
  `consent_refused`, `clients::kind_of`; the callback, device, consent, connect,
  registration, revoke, refresh and exchange paths; `decision=leave`.
- **MCP**: `ConnectError::reason`, `McpState::connect_failed` and
  `wrong_person`; `flow::start` and `flow::finish` record their own refusals.
- **Server**: `AuditContext` as an extractor in `api/mod.rs`, which Task 9 can
  reuse, and every caller that ends sessions or connections.
- **Docs**: `audit.md`, `people-and-sign-in.md`, `mcp.md`, `agents.md`.

## Deviations

1. A device's `auth.succeeded` is written by `approve_device`, that sign-in's
   last write: after `save_dex_token` its approval can still come too late.
   The code and connect flows write it in `save_dex_token`, as the brief says.
2. A wrong or expired device code is recorded as `auth.failed`, `expired`.
3. `leave` by someone who has access by then counts as *Deny*. Otherwise a
   hand-made form could leave without a record.
4. A connect link whose cookie is missing after Dex is `other_browser`. The
   header form opened without its cookie is `expired` by `anonymous`: a cookie
   that ran out looks the same as another browser.
5. A consent that is answered, runs out or loses its client while its page is
   open is `expired` and names the person, who is known by then.
6. The `system` records of `/oauth/token` (`idle`, `reused`, `code_reused`)
   have the address and User-Agent of the request that presented the token.
7. URLs and client IDs are cut to 1,024 characters in `details`, and long lists
   shortened (see Core).
8. Any sync an admin starts (add a source, sync now, import, Git mode on)
   passes the admin, not only an apply.
9. `connect_refused` rows have the route `oauth`.
10. The extractor is implemented on `AuditContext` itself. On a route with no
    verified caller it answers 500 rather than record nobody.
11. Enabling a person passes `system()` inside `local.rs`: it ends nothing, so
    nothing is recorded.
12. `time`'s `formatting` feature is on in `sekisho-auth` and `sekisho-store`,
    for the times in `details`. `Cargo.lock` is unchanged.

## RED and GREEN (all in WSL2)

- Store, `--test account_events`, recording stubbed: 11 of 12 failed with no
  record written; the twelfth (`refreshing_a_connection_records_nothing`)
  asserts an absence. Then 12/12.
- Store, `refusals_about_two_people_are_two_rows`: both people in one row,
  count 3; two rows once the key has the target.
- Auth: device 1, exchange_agent 1, mcp_sign_in 6 and oauth 2 failed, each for a
  missing record. Then all pass.
- MCP, `flow`: with the writer call taken out, 2 failed (no rows). Then pass.
- Server: with the extractor made to answer `system()`, 4 failed. Then pass.
- e2e `a_wrong_password_at_dex_is_no_failed_sign_in` pins what Dex does today,
  so it had no RED; it was first run against the finished code.

## Final checks

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D
  warnings`: clean on the final code.
- Five crates (core, store, auth, mcp, server): 963 tests. The full run had 959
  passed and 4 failed; after the test fix below, all of `sekisho-server` was run
  again (192 passed). The other four crates had no failure and weren't rerun
  after it.
- Not asked for, but their callers changed: hooks, cli and gateway, 717 tests,
  1 ignored. The full run had 707 passed and 10 failed, in three hooks suites;
  after the fix those three pass (a2a 52, mcp_guard 69, refusals 21).
- **Those 14 failures had one cause, in the tests:** they expected the refusal
  they made to be the only audit row, and now the test's own session has rows
  too. They use the new `sekisho_testkit::audit::rows_but_sessions`. My first
  server helper forgot to flush the writer, which failed one test once; fixed.
- e2e, images built offline from this code, fresh stack, once each: `people`
  14/14, `mcp` 38/38. Stack removed with `down -v`.
- What the stack's database held afterwards agrees with the brief: for example
  `cap_changed` and `server_moved` with the admin's session as the credential,
  `offboarded` and `password_reset` with the person as the target.

## Not tested

- `source_removed` can arise only for a connection left behind: a source whose
  entry an environment lists can't be deleted. The store test makes one by hand.
- The other e2e suites (`audit`, `a2a`, `hosts`, `spend`, `e2e`, `delivery`,
  `scale`) weren't run.

## Concerns

- `docs/audit.md` says that a refusal which collapses keeps the first one's
  details. So a `connect_refused` for a second server within the minute, same
  person and reason, counts into the first server's row.
- A client's redirect URI is recorded as the client registered it, with its
  query if it has one. MCP server URLs can't have a query or a user name.
- Tests that count all audit rows after making a session will need
  `rows_but_sessions`; Task 9 will meet the same.

## Files changed

116 besides the notes: `crates/sekisho-{core,store,auth,mcp,server}` (source and
tests), `crates/sekisho-testkit/src` (`AuditRow`'s target, `rows_but_sessions`),
tests only in `crates/sekisho-{hooks,cli,gateway,e2e}` (with e2e's `rows()`
helper), and four pages in `docs/`. New: `crates/sekisho-store/tests/account_events.rs`.

## Fix round 1

From `task-8-review.md`. Minors 5 and 7 are left, as ruled. Tests in WSL2.

| Finding | Change | Test: RED, then GREEN |
|---|---|---|
| I1 | `Store::deny_device(&device)` only updates the row. `device::deny` calls it, then always records the refusal through `sign_in_failed`; the Deny button, Dex's refusal and a sign-in refused after Dex all go through it | `devices_denied_on_the_page_collapse`, `devices_refused_at_dex_collapse`: more than one row; now one row, count 100 |
| I2 | `docs/audit.md`: "no environment has the server any more", and what losing access does. `docs/mcp.md` says the same to the person. No other page made the claim | docs; see below |
| 1 | `docs/audit.md`: the address is that of the request that ended the session | docs |
| 2 | The store's `account.client_denied` has the route `oauth`; the device half went with I1 | `deny_cancel_and_leave_differ`: route `None` |
| 3 | `known()` uses `Actor::person` when the person can be read | `a_person_with_a_long_email_revokes_their_session`: the name was stored whole, over 256 characters |
| 4 | *Deny* on a device answered meanwhile is recorded (part of I1's `deny`) | `a_denial_that_comes_too_late_is_recorded`, a real race on the device's row: no row |
| 6 | `listed` leaves out control characters | core `a_list_keeps_no_control_characters`; mcp `a_scope_with_a_nul_is_still_recorded`: the record was lost, so the finding is reproduced |
| 8 | `docs/audit.md` names the MCP server among what is the first refusal's, with the two-server case | docs |
| 9 | Test only: server `connections_a_sync_ends_name_the_admin_who_started_it` | Passed at once. With `system()` in place of the caller in `sync_in_background`, then in `apply`, it failed both times (actor `system`) |

**I2, checked in the code.** `prune` compares connections with the servers of
all environments, never with a person's access. After losing access, the person
is refused at the MCP route (`no_access`; `invalid` for a key they own) and at
the token exchange (`may_still_call`), so the connection isn't used there. It
keeps its tokens, still serves another environment with the same server, URL and
cap, and the person can still list it and delete it by ID.

**Minor 9, as built.** A later sync of a catalog never applies itself, so
`server_moved` comes from the admin's apply. Git mode's syncs do apply
themselves: there the test sees `cap_changed`, which is what covers deviation 8.

If changing the device's row fails, the refusal is recorded all the same: it was
one. `docs/audit.md` now also lists devices among what goes through the queue.

### Commands and results

- Focused, RED then GREEN: `cargo test` on `device`, `mcp_sign_in`, `oauth`,
  `audit` (core and store), `flow`, `git_mode`, `account_events` and
  `sign_in_state`: all pass.
- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D
  warnings`: clean.
- Full `cargo test` of core, store, auth (changed source), mcp and server: 970
  tests, 969 passed, 1 failed: the new `connections_a_sync_ends_...`. The cause
  was mine: Cargo had kept the build with my deliberate mistake in `apply`,
  because syncing the file back gave it its older date. Rebuilt from the real
  source it passed 8 of 8 alone, and all of `sekisho-server` passed (193).
- `git_mode_applies_the_repository` failed once in three runs of its suite in
  between, at `report["applied"]`: the known flake (it reads the sync's report
  before it is stored). Not touched.
- e2e image rebuilt offline from this code, fresh stack: `people` 14/14, once.
  `mcp` not run: sekisho-mcp's source didn't change, only `listed`'s control
  characters. Stack removed with `down -v`.
