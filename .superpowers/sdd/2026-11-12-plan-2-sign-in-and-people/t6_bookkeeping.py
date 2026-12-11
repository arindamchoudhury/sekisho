"""Task 6 bookkeeping: tick the plan's steps, add the As built note, append
the ledger lines and update the plans index row."""

PLAN = '.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md'
LEDGER = '.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md'
INDEX = '.private/superpowers/plans/README.md'

NOTE = """
*As built (2026-11-14):*
- **`DexError::Unreachable`** (new): no answer from Dex (a connection that
  fails, a timeout, tonic's `Unavailable`, `DeadlineExceeded` or
  `Cancelled`). `Unavailable` now means Dex answered with a failure of its
  own (5xx, 401/403/404/429). Task 2's note asked Task 6 to keep the
  sweep's claim after Dex's 500 (a dropped person gets one at every check)
  and give it back only when Dex can't be reached; that needs the two told
  apart. Task 2's `an_unreachable_dex_is_unavailable` and
  `a_silent_dex_times_out_as_unavailable` became
  `a_closed_port_is_unreachable` and `a_silent_dex_times_out_as_unreachable`.
- `Revalidation { Refused, Disabled, Unreachable, Unavailable, Internal }`.
  `Disabled` (a disabled or missing user) asks Dex nothing and marks nobody
  refused. Before the refreshed identity is stored, Dex's subject must be
  the user's; the rotated Dex token is committed first either way.
- **The refresh hands its session lock to the re-check's task**
  (`revalidate_session`): `mark_idp_refused` ends every session of the user,
  so with the session's row still held by the handler it would wait on it
  for good. On a refusal the task ends the session through the lock
  (`idp_refused`) and commits, then marks the user; on success it gives the
  lock back for the rotation. A client that hangs up drops the lock with the
  task's output, so the session isn't rotated and its old refresh token
  still works.
- **A refusal is looked at twice.** A sign-in elsewhere replaces Dex's
  token while a refresh is replaying the old one, and waits on the Dex
  token's row to store the new one. On Dex's first refusal the re-check lets
  the row go, locks it again, and replays the token found there if it
  changed. Test: `a_sign_in_during_a_refresh_ends_no_session`. Left open: a
  sign-in that stores its token between a real refusal and
  `mark_idp_refused` has it deleted, and signs in again at its next refresh.
- The refreshed identity (`store.sign_in`) is stored while the refresh holds
  its session row: a session row before the user's row. Disabling,
  offboarding and `mark_idp_refused` take the user's row first, so one of
  them racing a refresh of the same person may be aborted by PostgreSQL's
  deadlock check (the refresh answers 500 and keeps only the rotated Dex
  token; an admin's action can be retried).
- The sweep: `SweepReport { claimed, passed, refused, kept, released }`, at
  most `SWEEP_LIMIT` (100) owners a sweep. `Unavailable` and `Disabled` keep
  the claim (checked a day later); `Unreachable` gives back that claim and
  every one left in the sweep, which stops; `Internal` gives back its claim.
- `AuthState::issuer()` is `SEKISHO_PUBLIC_URL` without a trailing slash;
  the endpoints are under it.
- `clients::Client { id, name, grants }` with `allows(grant)`. A redirect
  URI must already be in the form `url` writes it (`127.1`, a default port
  or odd escapes are refused), and has no query either.
- `/oauth/authorize`: a parameter given twice, an unknown client or a
  redirect URI it may not use is an error page. A missing
  `code_challenge_method` is `invalid_request`, as is a challenge that isn't
  43 base64url characters or a client `state` over 1024 bytes. Error
  redirects also carry `error_description`.
- `/oauth/callback`: Dex's code exchange, the sign-in, the Dex token and the
  client's code all happen on a task the browser can't cancel (Dex has
  already replaced the person's token). Test:
  `a_browser_leaving_the_callback_keeps_dex_s_new_token`. Dex's `Refused` or
  `Invalid` is `access_denied`; `Unavailable`, `Unreachable` or a timeout is
  `temporarily_unavailable`; a database failure is `server_error`. A device
  request shows an error page until Task 7.
- `/oauth/token`: a missing or unknown client is 401 `invalid_client`,
  checked before the code is taken, so it doesn't use the code up; a grant
  the client may not use is `unauthorized_client`; the device grant is
  `unsupported_grant_type` until Task 7. A disabled user's code is
  `invalid_grant`. Answers also send `Pragma: no-cache`.
- `/oauth/revoke`: no `token` is 400 `invalid_request`; an unknown client or
  token is 200 and revokes nothing; an access token must verify against the
  cache's keys and name the client (an expired one ends nothing); a
  database failure is 500.
- `sekisho_testkit::FakeDex`: `add_code`, `set_identity`,
  `fail_refresh(subject, Option<DexError>)`, `delay_refresh`,
  `delay_sign_in`, `fail_sign_in`, `fail_grpc`, `withhold_refresh_tokens`,
  `revoke`, `refreshes_shown`, `live_token`, `password`, `revoked`. Like Dex
  it keeps one refresh token per person, finishes a refresh after its caller
  has gone, and checks Sekisho's PKCE verifier against the challenge in the
  authorize URL.
- Extra tests: `a_sign_in_without_a_dex_refresh_token_is_refused`,
  `a_browser_leaving_the_callback_keeps_dex_s_new_token`,
  `a_sign_in_during_a_refresh_ends_no_session`, and unit tests in
  `clients`, `pages`, `oauth` and `tokens`.
- The commit also takes `Cargo.toml` (workspace `tower` 0.5.3, already in
  `Cargo.lock`, a dev-dependency for in-process requests) and `Cargo.lock`
  (new edges only).

"""

LEDGER_LINES = """\
Task 6: RED: cargo test -p sekisho-auth --test oauth --no-run → 6 compile errors, all missing Task 6 items (AuthState, router, sweep, DexError::Unreachable).
Task 6: note: Docker Desktop wasn't running on 2026-11-14; started it (up in 10 s).
Task 6: Ruling: DexError gains Unreachable (no answer: a failed connection, a timeout, tonic Unavailable/DeadlineExceeded/Cancelled); Unavailable is Dex answering with its own failure. Task 2's note asked the sweep to keep the claim after Dex's 500 and give it back only when Dex can't be reached, which needs the two apart; Task 2's closed-port and silent-Dex tests now expect Unreachable (renamed) — cost if wrong: a caller matching only Unavailable misses Unreachable (every caller in this crate handles both).
Task 6: Ruling: Revalidation has five variants, not three: Refused, Disabled (a disabled or missing user: Dex not asked, nobody marked), Unreachable, Unavailable, Internal — cost if wrong: Tasks 7–9 match two more variants.
Task 6: Ruling: the refresh hands its RefreshLock to revalidate's spawned task (revalidate_session), which ends the session through it and commits before mark_idp_refused, or gives it back on success; the brief's revalidate would otherwise wait on the session row its own handler holds (Task 4's note) — cost if wrong: none found; a client hanging up rolls the session back, so its old refresh token still works.
Task 6: Ruling: on Dex's first refusal, revalidate lets the Dex token row go, locks it again and replays the token there if a sign-in replaced it meanwhile (a second refusal, or the same token, concludes Refused); extra test a_sign_in_during_a_refresh_ends_no_session — cost if wrong: one extra lock on the refusal path; a sign-in landing between a real refusal and mark_idp_refused still has its token deleted (it signs in again at its next refresh).
Task 6: Ruling: the refreshed identity is stored (store.sign_in) while the session row is held, so a refresh locks session → user while disabling, offboarding and mark_idp_refused lock user → sessions; PostgreSQL's deadlock check aborts one in such a race — cost if wrong: a rare 500 on a refresh (nothing kept but the rotated Dex token) or an admin action to retry.
Task 6: Ruling: sweep: SweepReport { claimed, passed, refused, kept, released }, SWEEP_LIMIT 100; Unavailable and Disabled keep the claim; Unreachable gives back that claim and every remaining one and stops the sweep; Internal gives back its claim — cost if wrong: during a Dex outage the rest of a sweep waits for the next one (10 minutes), not 10 s per owner.
Task 6: Ruling: the callback runs Dex's exchange, store.sign_in, save_dex_token and save_code on a spawned task (Dex has already replaced the person's one token); FakeDex gained delay_sign_in; extra test a_browser_leaving_the_callback_keeps_dex_s_new_token — cost if wrong: none.
Task 6: Ruling: open details: issuer = public URL without a trailing slash; redirect URIs must be canonical (Url::as_str() == input) and have no query; a parameter given twice at /oauth/authorize is an error page; a missing code_challenge_method or a challenge that isn't 43 base64url characters is invalid_request; client state ≤ 1024 bytes; a missing or unknown client at the token endpoint is 401 invalid_client, before the code is taken; the device grant is unsupported_grant_type until Task 7; revoke without a token is 400, with an unknown client 200; error redirects carry error_description — cost if wrong: small changes in Tasks 7–9.
Task 6: Ruling: FakeDex finishes a refresh on a task of its own (as a server would), keeps one token per subject, checks Sekisho's verifier against the authorize URL's challenge, and has failures per subject; the commit also takes Cargo.toml (workspace tower 0.5.3, already locked) and Cargo.lock (new edges only) — cost if wrong: none.
Task 6: GREEN (uncommitted): cargo test -p sekisho-auth → 12 unit + 11 Dex (v2.46.1) + 17 OAuth passed; the OAuth suite passed three runs; mutants (revalidate not spawned, Dex token unlocked during the call, no second look, sweep gives back after a 500, sweep doesn't stop when unreachable, refusal not marked, callback not spawned, no iss, groups not stored) each fail their test; cargo test --workspace → 337 passed, 0 failed, 27 ignored (e2e); pin-versions --lock --since HEAD → 0 new; fmt clean; clippy -D warnings clean.
Task 6: awaiting the user's yes to commit (BASE 140e94b).
"""


def main():
    s = open(PLAN, encoding='utf-8').read()
    start, end = s.index('### Task 6:'), s.index('### Task 7:')
    sec = s[start:end]
    for step in ['Step 1: Write the failing tests', 'Step 2: Run', 'Step 3: Implement', 'Step 4: Run']:
        old = '- [ ] **' + step
        assert sec.count(old) == 1, step
        sec = sec.replace(old, '- [x] **' + step)
    assert '*As built (2026-11-14):*' not in sec
    sec = sec.rstrip('\n') + '\n' + NOTE
    open(PLAN, 'w', encoding='utf-8', newline='\n').write(s[:start] + sec + s[end:])

    s = open(LEDGER, encoding='utf-8').read()
    assert 'Task 6: RED' not in s
    open(LEDGER, 'w', encoding='utf-8', newline='\n').write(s.rstrip('\n') + '\n' + LEDGER_LINES)

    s = open(INDEX, encoding='utf-8').read()
    old = ("In progress: Tasks 1–5 done (`main` `6498dd8`, `6dd4fcf`, `7a8fbb6`, `db40a62`, "
           "`27117e1`; D104 `20c1966`); next Task 6.")
    assert s.count(old) == 1
    new = ("In progress: Tasks 1–5 done (`main` `6498dd8`, `6dd4fcf`, `7a8fbb6`, `db40a62`, "
           "`27117e1`; D104 `20c1966`); Task 6 built and tested, awaiting commit.")
    open(INDEX, 'w', encoding='utf-8', newline='\n').write(s.replace(old, new))


main()
print('done')
