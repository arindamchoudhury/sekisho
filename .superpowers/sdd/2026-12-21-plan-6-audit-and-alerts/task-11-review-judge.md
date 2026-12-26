# Task 11 code review: the judge

Judged: `task-11-review-plan.md` (P1, P2), `task-11-review-correctness.md`
(no findings), `task-11-review-tests-docs.md` (M1 to M6), and the
implementer's concerns. Checked by reading the code and docs. Nothing was run.

**Upheld: 0 Critical, 0 Important, 7 Minor** (from 8 findings; P1 overlaps M1
and M2). **Rejected: 7 points** that others looked at or raised as concerns.
No finding was rejected whole; the wording of M1, M3, M4 and M5 is changed
below.

**Verdict: approve after the fix round (J1 to J7: docs, one test, one comment;
no product code), and once e2e `people` has passed.**

## Upheld

### J1 (Minor, docs). `token_expired` for a token for an agent (P1, M1)

`docs/gateway.md:138` says "An hour has passed: ask again". `delegated()` in
`credential.rs` checks `exp` before `session_ended`, and `exp` is the earlier
of an hour and the subject token's end, which now is never past the session's
end. So at the limit the answer is `token_expired`, possibly minutes after the
token was issued, and asking again fails. `docs/agents.md:224` names
`session_ended` alone. I couldn't disprove it.

**Fix**, `docs/gateway.md:138`, third column:

> The token's time is up. It lasts an hour at most, and never past the person's session: ask again, or sign in first if [the session's time is up](people-and-sign-in.md#how-long-a-session-lasts) too

**Fix**, `docs/agents.md`, at the end of the bullet "Checked on every
request", after "...for another environment's route.":

> When [the session's time is up](people-and-sign-in.md#how-long-a-session-lasts), so is the token's: 401 `token_expired`.

### J2 (Minor, docs). The root README's hour (P1, M2)

`README.md:314-316` has the sentence that `people-and-sign-in.md` corrected,
and says that the refresh token gets a new one with no end. The report's
reason for leaving the README alone missed this sentence.

**Fix**, replacing "The access token works for an hour ... gets a new one:":

> The access token works for an hour, or until the session ends if that is
> sooner, as a bearer token, on the gateway's environment routes
> (`/env/<environment>/...`) and on Sekisho's API. The refresh token gets a
> new one until the session ends,
> [7 days after sign-in](docs/people-and-sign-in.md#how-long-a-session-lasts)
> by default:

### J3 (Minor, docs). Sessions from before the upgrade (M3)

`docs/people-and-sign-in.md:220-223` promises that a session from before the
upgrade "keeps working". `running.md` says, rightly, that the upgrade ends
those older than 7 days.

**Fix**, replacing "so a session that started before the upgrade keeps
working: ... because of the new key.":

> so the new key ends no session: an access token from before the upgrade
> verifies until it expires, and the next refresh gets an ES384 one. The same
> upgrade does end sessions
> [whose sign-in is older than 7 days](running.md#what-it-needs).

### J4 (Minor, docs). Disabling also removes connected accounts (M4)

True: `users.rs:417` calls `forget_users(..., "disabled")`. The new paragraph
sends admins to disabling just to end a session, then says that the *limit*
leaves connected accounts alone. The page's own section on disabling names only
sessions and keys. `mcp.md` and `audit.md` do say it, so this is Minor. A key's
state follows its owner's, so the keys come back when the person is enabled.

**Fix 1**, `docs/people-and-sign-in.md:78-79`, that one sentence:

> Shortening the limit ends no session: to end someone's now, disable or
> [offboard](#offboarding) them, which also stops their keys and removes their
> connected accounts.

The next sentence then starts "The limit itself doesn't touch environment keys
or connected accounts, so CI should use a ...".

**Fix 2**, line 322, replacing "Disabling ends their sessions and stops their
keys.":

> Disabling ends their sessions, stops their keys and removes their
> [connected accounts](mcp.md#connecting-your-accounts). Enabling them again
> brings the keys back, but they have to connect their accounts again.

### J5 (Minor, docs). The "not proven end to end" list (M5)

The e2e test moves one CLI session's end in the database, then checks the
model route, the record and a refresh. The rest of what the docs now say about
the limit is proven in process only. The constraints ask for an honest list. I
add two cases M5 left out: a limit that an admin sets, and exchanged tokens.

**Fix**, `docs/README.md`, before "the `audit` lines in the server's log":

> [a session's limit](people-and-sign-in.md#how-long-a-session-lasts) beyond
> the CLI's own session on a model route: a running stream cut by it, a coding
> tool's session, a token exchanged for an MCP endpoint or an agent, a limit
> that an admin set, and the end that an upgrade gives to open sessions (each
> proven inside Sekisho only);

This is true only once e2e `a_session_ends_at_its_limit` has passed.

### J6 (Minor, test). Nothing guards "touches no key or connected account" (M6)

It is a rule of the brief and is promised in two docs pages. The code is right:
`ended()` only records and announces. But `forget_users` beside it, as every
similar path has, would fail no test and would delete accounts weekly.

**Fix**: a test in `crates/sekisho-store/tests/account_events.rs`,
`a_sessions_limit_leaves_keys_and_connected_accounts`:

- set up with the file's own helpers: `catalog`, `environment(.., "dev", ..)`,
  a person in `eng`, `connect`, and `store.create_key` for that person;
- open two sessions 8 days ago, after `ensure_partitions` for that day. End
  one with `begin_refresh`, expecting `RefreshCheck::Expired`, then the other
  with `end_expired_sessions`, expecting 1;
- after each: `store.connections(person)` still has the same ID; the key's row
  has `revoked_at` null and `suspended` false; the person's `idp_refused_at`
  is none; and there is no `account.disconnected` or `key.revoked` record;
- in the WSL copy only, call `forget_users` in `end_expired_sessions`, then in
  `begin_refresh`'s expired branch: the test must fail each time. Restore both.

The refresh that crosses the end needs no case: it ends the session through
the same `end_session_in`.

### J7 (Minor, comment). One long line (P2)

`crates/sekisho-store/tests/sign_in_state.rs:831`: wrap the doc comment of
`old_sign_in_records_are_purged` at 80 columns. No behaviour.

## My own check of the code

**The refresh that crosses the end** (`tokens.rs:460-473`): sound.
- `ask_dex` commits the token Dex rotated to under its own lock before this
  check, so the person's Dex token isn't lost.
- `now` is read once, after Dex, and used for the check, the rotation and
  `tokens()`. So a session that passes gives `expires_in` of at least 1.
- The row is locked throughout: one `session.ended`. If the client hangs up or
  the commit fails, it rolls back and the next tick ends the session.
- A Dex refusal in the same window ends it as `idp_refused`, which is right.

**`begin_refresh`'s order**: as the brief says. A second refresh that waited
for the row carries an older `now`. If the first rotated, PostgreSQL checks the
hash again and it falls through to the previous token, within the grace. If the
first ended the session, it sees `ended_at`. If neither, the check after Dex
catches it.

**`end_expired_sessions` with several replicas**: `skip locked` with `ended_at
is null` in both the inner and the outer query, so no row ends twice. It waits
for no session row, reads `users` without a lock, and the audit tables have no
foreign keys, so it can't be in a deadlock. `now` is fixed per call and each
pass ends at least one row, so it stops. This month's partition is made before
the task starts (`main.rs:919`).

**The exchanges near the end**: both copy or cap `exp` by the subject token's,
after `session_live`. All verifiers use `exp <= now` with no leeway. The CLI's
`token` and `--as` return what a refresh or exchange gave even with under 5
minutes left, so nothing loops there.

**The migration**: one transaction; sqlx sets the time zone to UTC, so 7 days
is 168 hours; ended rows get a value too, so `set not null` holds; no default.
The upgrade test covers open, young, tool and ended sessions.

**The fail-closed setting**: read on the session's own transaction, before the
insert. Text that isn't UTF-8, isn't a number or is out of 1 to 720 is an error,
and the transaction is dropped. Only a missing row gives 168.

No new finding.

## Rejected

1. **Concern 2, `PUT` can't repair an unreadable value.** It follows from two
   rules of the brief (read `before`; unreadable is an error). The API can't
   write such a value and a downgrade isn't supported. Overwriting it would
   need a record with an invented `before`.
2. **Concern 3, a number beyond `i64` is 400, not 422.** Strictly, the brief
   gives a whole number out of bounds 422. But it is refused and writes
   nothing, as in every other route's body, and no doc promises 422 for it.
3. **Concern 4, a token from before the upgrade outlives the end by up to a
   minute.** Only for a session whose end falls within an hour of the upgrade.
   The tick ends it, and ended sessions are known for 65 minutes, longer than
   such a token lasts. The brief foresaw it.
4. **A tick skips a session whose refresh waits for Dex.** Bounded: a refresh
   past the end can't take the row as live, so only one that began before it
   counts, and the database ends a transaction left idle for 60 s. "Within
   about a minute" is fair for a case that also needs Dex to hang.
5. **A subject token from before the upgrade, exchanged just before the end.**
   Same as 3.
6. **The `PUT` and an unreadable setting**, in the correctness review: same
   as 1.
7. **Streams go on while the database is down.** So for every way a session
   ends; new requests still stop by `exp`.

Concerns 5 and 6 are about scratch files and the WSL copy, not this code.

## Owner

Nothing needs the owner's decision.

## What the fix round reruns (WSL2)

- `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D
  warnings`.
- `cargo test -p sekisho-store`, for J6 and J7, plus the two deliberate breaks.
- e2e `people` once, if it hasn't passed on the current code yet. If it has,
  J1 to J7 don't call for another run, since no product code changes.
- Check the new links' anchors by hand. If the round changes any product code
  after all, rerun that crate's suite too.

## Fix round 1 check

Read: the report's "Fix round 1", the changed docs, the new test and the
wrapped comment. I ran nothing; test results are the report's.

| Item | Verdict | Checked |
|---|---|---|
| J1 | fixed | `docs/gateway.md:138` and the end of "Checked on every request" in `docs/agents.md`, as worded |
| J2 | fixed | the root README's sentence, as worded; the link is right from the root |
| J3 | fixed | as worded; the promise that old sessions keep working is gone |
| J4 | fixed | both places in `people-and-sign-in.md`, as worded |
| J5 | fixed | as worded, before the `audit` lines. The coordinator reports e2e `people` 15/15 before the fixes, with `a_session_ends_at_its_limit`, so it is true |
| J6 | fixed | both ways a session runs out, one after the other; the account's ID, the key, `idp_refused_at` and the absent records, after each. The report shows it failing under each of the two breaks, and the sources restored |
| J7 | fixed | wrapped, words unchanged |

**What the fixes broke:** nothing found. No product source changed after the
review: in the Rust code only `account_events.rs` and `sign_in_state.rs` are
newer than the review package. The links' headings exist, line endings are LF
and `git diff --check` is clean.

**Verdict: approve.** Left to do: the planned e2e `people` run on the final
code.
