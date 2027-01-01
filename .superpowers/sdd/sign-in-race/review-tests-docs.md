# Review: tests and documentation (D398, the sign-in race)

Read on 2027-01-01, uncommitted on main at 3f6db30. By reading only: no test, build or mutation was run, so "would still
pass" below is worked out from the code.

**Result: 0 Critical, 2 Important, 10 Minor.** I found no fault in the fix from this angle. Both Important findings
are parts of the fix that no test holds.

## Important

### I1. The comparison of the sealed token in `mark_idp_refused` has no test, though one claims to cover it

`crates/sekisho-store/tests/sign_in_state.rs:1451-1495` (`a_refusal_out_of_date_changes_nothing`);
the code is `crates/sekisho-store/src/dex_tokens.rs:346`.

The test takes `replaced` (token "one"), stores "two", takes `signed_in_since`, **then changes `last_sign_in_at`**, and
only then tries both. So `last_sign_in_at` is out of date for both, and both return at the first check (line 335). Line
346 is never reached with a token that differs.

Failure: someone removes `if sealed != seen.sealed { return Ok(false) }`, or moves the commit above it. Every test stays
green, and a refusal of a replaced token again deletes the new token and ends every session. This is also the only branch
that has to undo sessions it already ended, so that undoing isn't tested either.

No other test reaches it: in `a_connector_deleted_mid_refresh_still_refuses` Dex confirms the person, so
`mark_idp_refused` isn't called.

Fix: try `replaced` right after storing "two", before the `update users`; then update, and try `signed_in_since`. Keep
the same assertions after each.

### I2. Nothing tests what happens when the refusal turns out to be out of date (`conclude`)

`crates/sekisho-auth/src/revalidate.rs:174-206`. Design section 9.1 promises it: "nothing ends and Sekisho asks Dex once
more; a refresh that has let its session go by then answers 503 and its token still works".

Every auth test either gets its answer inside `ask_dex` or has `mark_idp_refused` return true. The second round, the
`break` for a refresh, the 503, and a daily check that succeeds on the second round are never run.

Failure: a change that returns `Refused` when `mark_idp_refused` says false, or that rotates the session before letting
it go, passes every test. The person gets `invalid_grant`, and the CLI treats them as signed out.

Fix: it can be forced without sleeping for luck.
1. `t.dex.fail_refresh("github-ada", Some(DexError::Refused(..)))`, which keeps the token live.
2. In the test, open a transaction and lock Ada's row (`select 1 from users where id = $1 for no key update`).
3. Start the refresh. It is refused, and its `mark_idp_refused` waits for that row. Wait until PostgreSQL shows a
   waiting backend (`pg_stat_activity.wait_event_type = 'Lock'` for this database).
4. Clear the failure, change `last_sign_in_at` in the test's transaction, commit.
5. Expect 503 `temporarily_unavailable`, `end_reason` none, the key active, and the same refresh token to work next.

The same with `revalidate` expects `Ok(())`.

## Minor

### M1. Renaming `a_refusal_recorded_mid_refresh_stands` lost one case

`crates/sekisho-auth/tests/oauth.rs:841-865`. What the old test was for is kept: a refusal recorded while a refresh waits
on Dex, `confirm_identity` answering `Refused`, the 400, the invalid key, no token left. `connector_deleted` takes the
same locks in the same order, so the check that the two don't block each other is kept too.

What is lost is `mark_idp_refused` itself racing a refresh. Its right answer is now the opposite: the refresh stores a
new token, so the old refusal must not stand. Nothing tests that.

Fix: add the old test back with the new answer. Take `seen` with `lock_dex_token` before; in `refresh_racing` expect
`mark_idp_refused` to return false; expect the refresh to be 200 and the session open. The tests' clock stands still, so
`last_sign_in_at` is equal and this also covers I1 under real contention.

### M2. The forced timing can silently stop forcing anything

`crates/sekisho-auth/tests/common/app.rs:430-450`. The helper waits correctly for Dex to have replaced the token, but the
window is a fixed 600 ms. If the refresh needs longer to reach Dex (a loaded GitHub runner), the new token is already
stored, and both `..._waits_for_a_sign_in_dex_has_already_answered` tests pass on the old code too. It can't make them
fail, only test nothing.

Fix: let the fake Dex hold its answer until told (a `Notify`, or until `refreshes_shown()` has grown) rather than for a
time. Failing that, assert after the race that Dex was shown two different tokens, which proves that the old one was
refused; with the fixed 600 ms, that assertion could itself fail on a slow machine.

### M3. `a_refusal_stands_once_anothers_sign_in_is_over` doesn't show the delay

`crates/sekisho-auth/tests/oauth.rs:787-804`. It passes on the old code as well. It is a fair guard against a wait that
swallows a real refusal, but its comment says "only delays" and nothing checks that the refresh waited.
Fix: assert that no note is pending when the refresh answers, by reading `pending_dex_exchanges()` inside the action,
after the refresh. Without the wait, Bob's would still be there.

### M4. `a_finished_sign_in_leaves_nothing_pending` doesn't check that the second sign-in failed

`crates/sekisho-auth/tests/oauth.rs:781-784`. The reply of `browse` is thrown away. If `fail_sign_in` stopped working,
the test would check a success twice. Fix: assert the callback's answer carries `error=temporarily_unavailable`.

### M5. Other behaviour without a test

None is urgent; the first two are cheap.
- The note must go only **after** the token is stored. If `end_dex_exchange` moved to just after Dex's answer, the bug
  would be back in a smaller window and every test would pass, since storing isn't delayed in any of them. A test can
  lock Ada's `users` row so that `sign_in` waits, and check that `pending_dex_exchanges()` isn't empty.
- Only the sign-ins pending **at the refusal** are waited for. An `exchanges_over` that asked for all of them each time
  would pass, and on a busy install a real refusal could then wait for a very long time.
- The new token is refused too (signed in, then revoked): the loop's second turn.
- `REPLAY_WITHIN` (20 s), which would need a slow test or a clock that can be moved. The two `const` assertions help.
- That the real Dex refuses the old token after a second sign-in. The fix rests on it and only `FakeDex` shows it;
  `crates/sekisho-auth/tests/dex.rs` tests a token replaced by a refresh, not by a sign-in.

### M6. Comments in the code that the change made wrong

- `crates/sekisho-auth/src/revalidate.rs:110-112` (`revalidate_session`): "a refusal or a disabled user has ended the
  session through the lock; otherwise the lock is dropped and nothing changed". A refusal now lets the lock go first and
  ends the session with the others.
- `crates/sekisho-auth/src/revalidate.rs:68-70` (`Revalidation::Unavailable`): says Dex failed. It is now also the
  answer when Dex did confirm the person but the refresh had let its session go, when a refusal was out of date twice,
  and when Dex took over 20 s.
- `crates/sekisho-auth/src/sweep.rs:30-33` (`SweepReport::kept`): the same new causes are missing. Such a person is
  checked again only a day later.
- `crates/sekisho-store/src/dex_tokens.rs:97-104` and `:315-317`: "signed in since". `confirm_identity`
  (`users.rs:650`) also moves `last_sign_in_at` at each refresh Dex confirms, so a refresh elsewhere makes a refusal out
  of date too. That is harmless, as Dex is asked again, but the comment should say "signed in or was confirmed".
- `crates/sekisho-store/src/dex_tokens.rs:21-22`: "Past it, the replica has stopped". It may only be slow; the brief
  itself lists that case. Write "is taken to have stopped".

### M7. The design says too much: a refusal recorded meanwhile is not "now only by a connector's deletion"

Design section 9.1, the "Lost answers and lock order" bullet (`.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md:510-511`).

Example: a refresh's `ask_dex` stores the new token and lets its row go. Before the refresh calls `record`, the daily
check shows Dex that new token and is refused. The token and `last_sign_in_at` both match what the check saw, so
`mark_idp_refused` stands, and the refresh's `confirm_identity` answers `Refused`. That is right, and it is what
`users.rs:618-620` still says ("came from a later check at Dex").

Fix: "a refusal recorded meanwhile, by a later check of the new token or by a connector's deletion, stands". Add the
connector to the comment in `users.rs`.

### M8. Parts of D398 are missing from the design

Same file, the new bullet:
- The 20 s after which a replaced token isn't shown to Dex again, and why (the session's transaction ends after 60 s).
- "Not covered" names one of the limits the brief lists. Missing: a sign-in whose storing ends over 15 s after it began.
  Old replicas write no notes, which doesn't matter for this release, since `docs/running.md:14` already says to stop
  every old replica before `migrate`; say that in half a sentence.

### M9. Older notes that are now wrong or incomplete

- `.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md`, the bullet "The refresh hands its session lock to
  the re-check's task": "On a refusal the task ends the session through the lock (`idp_refused`) and commits". No longer
  so. Add the same kind of dated remark as the bullet below it got.
- `.private/superpowers/plans/README.md:26` (plan 8): "two sign-ins finishing out of order can store the older Dex token,
  though the next refresh looks again". Looking again finds the same token, so it ends all the person's access, as D398
  says under "Not covered". Correct it. I found no open GitHub issue for it by title, and open items belong there: draft
  one for the owner.

### M10. The new paragraph in `docs/people-and-sign-in.md` is hard to follow where it stands

`docs/people-and-sign-in.md:176-182`. The paragraph before it says that Dex reports a provider's refusal as a failure, and
that Sekisho then ends nothing. The new one begins "when Dex refuses somebody" and "before it ends anything", but the
page hasn't said what such a refusal is or what it ends. It also leaves out that a refresh can get a 503 though Dex
can be reached. Suggested text:

> When Dex no longer accepts a person's sign-in, because it was revoked or ran out, Sekisho ends their sessions, removes
> their connected accounts and makes their keys invalid until they sign in again. Dex keeps one sign-in per person and
> replaces it at each new one, so signing in on another machine must not look like that. When Dex refuses somebody while
> sign-ins are in progress, Sekisho waits for those to finish, 15 seconds at most, and checks again before it ends
> anything. A refresh may take that much longer, and in rare cases answers 503; the same refresh token then works again.

## Checked and found right

- **The tests fail without the fix, where they claim to.** Without the note, the wait or the second look at the token,
  both "waits for" tests get a refusal (timing as in M2). The note has to be written before Dex is asked, or they fail.
  `a_sign_in_left_behind_doesn_t_delay_a_refusal` fails if neither query leaves out old notes. The store test covers the
  15 s limit in both queries, and the purge.
- **Not flaky, as far as I can see.** Limits are 20 s against a 600 ms window, and 5 s for a refresh that doesn't wait.
  The stale notes are 16 s old by PostgreSQL's clock, which also judges them. Each test has its own database, so another
  test's notes don't count. `a_sign_in_during_a_refresh_ends_no_session`, the one that failed on GitHub, no longer
  depends on which side wins.
- **The helper `idp_refuses`** asserts that the refusal counted, so the older tests that use it test what they did.
- **`docs/running.md` needs no change.** It already says to run `migrate` after each upgrade and to stop old replicas
  first; the new table needs no setting, and sign-in already needs the database. The CLI waits 30 s for an answer
  (`crates/sekisho-cli/src/server.rs:26`), longer than the usual wait.
- **`docs/audit.md` needs no change.** No reason was added. `idp_refused` and `unavailable` are listed for
  `token.refresh_refused`, and ended sessions and removed accounts keep their reasons. A refusal that is out of date
  leaves no `session.ended`, since the transaction is undone.
- **README** needs no change.
- **D398** is in design sections 9.1 and 14 and in `decisions.tsv`, marked our call, with patterns that match the design's
  text. `CLAUDE.local.md` has the new count and the state log an entry.
- **No private note is linked from `docs/`** or the README; `audit.sh` counts 0 too.
- **The migration's comment** is right, `git diff --check` is clean and the file has LF endings.
- Not checked: what D398 says about ACH's and Obot's code, and about Dex's source.
