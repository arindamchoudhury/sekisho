# Review: correctness and concurrency (D398)

Read only; nothing was run. Findings come from tracing the code, PostgreSQL 18's READ COMMITTED rules and the source of
sqlx 0.9.1 (dropped transactions). Line numbers are the working tree's.

**Verdict: no Critical, no Important, 6 Minor.** The race in the brief is closed for refreshes and for the daily check, and I
found no order of events in which a sign-in that succeeds within 15 s is taken for a refusal.

## Findings

### M1 (Minor): a refresh that waits for a sign-in can be part of a circle, which only the 15 s ends

`crates/sekisho-auth/src/revalidate.rs:281` (the wait, with the session's row held), `crates/sekisho-store/src/sessions.rs:575`,
`users.rs:451`, `offboarding.rs:210`, `dex_tokens.rs:326`.

The header's lock order (person, sessions, Dex token) no longer covers every wait: a refresh now also waits for a
sign-in's row in `dex_exchanges`, and PostgreSQL can't see that wait.

1. Ada signs in (S). Dex has replaced her token; S has not yet reached `store.sign_in`.
2. Her other tool refreshes (B, holding session row s2), is refused, and waits for S.
3. An admin disables, offboards or resets Ada, or ends her sessions, or another check records a refusal (M). M locks
   her person row, then waits for s2, held by B.
4. S reaches `store.sign_in` (`for update` on the person row) and waits for M.

B waits for S, S for M, M for B. At 15 s S's row stops counting, B sees the same token, lets s2 go, and M and then S
finish. The end state is right in practice: S queued for the person row before B's `mark_idp_refused`, so B's refusal is
out of date. But the admin's request, the browser and the tool all stall for up to 15 s, and this reaches the "store
takes over 15 s" case the brief leaves out without anything being slow. If B's update did get the person row first, just
after M commits, Ada's connected accounts would be removed by mistake (M being "end her sessions" or a password reset).

Fix: hold the session for a short part of the wait only (say 3 s; a normal exchange takes well under 1 s). After that drop
it and answer 503, which the client already has to handle and which leaves its token working. That also settles M2 and
M3. Otherwise, say in the header of `revalidate.rs` that this circle exists and what ends it.

### M2 (Minor): the time budget leaves out the waits for the token's row

`revalidate.rs:38-51` and `251-256`.

The assertion says 20 + 2x10 + 15 < 60 keeps a re-check inside the session's 60 s idle limit. `REPLAY_WITHIN` is checked
only before a second replay. The first `lock_dex_token` may wait up to 30 s (`lock_timeout`), and another refresh can hold
that row for 20 s (two tries at Dex). So 30 + 20 + 15 = 65 s is possible before the second look, and a later lock wait
adds up to 30 s more.

Scenario: Dex is slow, a second tool's refresh has the token's row for 20 s, ours then gets a lost answer and a refusal
(20 s), and waits for a hung sign-in (15 s). PostgreSQL ends the session's transaction a little later, and
`lock.rotate` fails with a 500. Nothing is lost: Dex's new token is committed in its own transaction and the client's
refresh token still works.

Fix: correct the comment ("apart from waits for the token's row"), or check `started.elapsed()` after every lock, the first
included, and before the wait.

### M3 (Minor): a session's row can now be held for over 30 s, which is what others wait for it

`crates/sekisho-store/src/lib.rs:120` still says "a refresh waits on Dex for at most about 20 s". It is now 15 s in the
plain case (a refusal and a sign-in that hangs or whose replica just stopped), and up to 55 s by the new assertion's own
count. Disabling, offboarding, a password reset, deleting a connector and `mark_idp_refused` wait for that row at most
30 s (`lock_timeout`). Past it the admin gets an error and the person isn't disabled; the admin has to try again. The old
code could also reach 40 s, but only with Dex failing twice.

The wait also keeps one pool connection (20 by default, shared with `extAuthz`) per waiting refresh. If Dex lost its
storage, every refresh is refused, and one hung sign-in then holds all of them for up to 15 s, where a refusal used to let
go within milliseconds. The looks themselves (every 100 ms) hold none between them, which is right.

Fix: M1's short wait; and correct this comment either way.

### M4 (Minor): a second refusal at the same time is logged as a sign-in, and waits again

`dex_tokens.rs:340-348`, `revalidate.rs:204`.

The identity provider really drops Ada, who has two tools open. Both refreshes are refused. A records it: sessions ended,
token deleted. B then finds the token gone, `None != Some(sealed)`, so `mark_idp_refused` answers false. B logs "the
person signed in while Dex's refusal was being recorded; it doesn't count", which is untrue in exactly the log someone
reads to learn why she lost access. B asks again, finds no token, waits again for whatever sign-ins are pending
then (up to another 15 s), and records the refusal a second time. The answer (`invalid_grant`), the sessions and the audit
records are right (one `session.ended` each), with one needless `Users` notification.

Fix: let `mark_idp_refused` tell three cases apart: recorded, already refused (`idp_refused_at` was set, the last sign-in is
unchanged and there is no token: answer `Refused` at once), and out of date. Or at least reword the log line to
"what was stored changed".

### M5 (Minor, older than this change): a sign-in that fails after Dex replaced the token still ends everything

`crates/sekisho-auth/src/oauth.rs:728-793`, `docs/people-and-sign-in.md:176`, design section 9.1 ("Not covered").

If Dex carries out the exchange and Sekisho then fails, the new token is lost and the old one is dead: no answer within
10 s, the keys endpoint failing after the token arrived (`dex.rs`, `id_token`), a database error in `sign_in` or
`save_dex_token`, or the replica stopping. The `dex_exchanges` row goes, or runs out, and the person's next refresh or
daily check is a "real" refusal: sessions, keys and connected accounts go, although the identity provider refused
nobody. The same happens to a disabled person who tries to sign in and is enabled again later: their keys become
invalid at the next daily check.

The code can't tell this from a revocation, so I don't ask for a fix here. But it isn't among the limits listed in the
brief or the design, and the new public sentence "Signing in on another machine doesn't end the sessions a person already
has" has no exception for it. Fix: add it to the design's "Not covered", say in the docs that a sign-in that
fails part-way can, and consider an issue.

### M6 (Minor): "now only by a connector's deletion" isn't so

Design section 9.1, the changed sentence on a refusal recorded while a refresh is under way.

A refresh A commits Dex's rotated token T' (`ask_dex`), then rotates its session, commits, and only then calls `record`.
In between, another refresh or the daily check can show Dex T' and be refused for real. `mark_idp_refused` then sees T'
still stored and the same last sign-in, and records it, so A's `confirm_identity` finds `idp_refused_at` set. The code
handles this correctly (the refusal stands, and it did come from a later check, as `users.rs:618` says). Only the
design's sentence is wrong.

Fix: "a refusal recorded meanwhile (by a connector's deletion, or a check of the token this refresh just stored) stands".

## What I traced and found right

**The main race**
- The row is committed before Dex is asked and deleted after `save_dex_token` commits. The refusal comes before the read of
  the pending rows. So a sign-in that caused the refusal is either pending then, or has already stored its token, and the
  second look sees it. Sign-ins that begin later can't have caused it.
- A sign-in that has run `store.sign_in` but not stored its token: if `seen` was taken before, the last sign-in differs and
  the refusal is out of date; if after, its row is pending and is waited for.
- A sign-in waiting for the token's row while a refresh holds it: the refresh lets go before it waits, so they don't
  block each other. The refresh can take the row again ahead of the sign-in, but not before the sign-in's row is gone.
- A refresh Dex confirmed while a sign-in replaces its token: the refresh holds the token's row until it has stored T', so
  the sign-in's token always lands after it. A second sign-in straight after the first is caught by the loop.
- All four flows (code, MCP, connect link, device) reach Dex's code exchange only through `finish_sign_in`, each on a task
  of its own, so a browser that goes away leaves no row. A stopped replica or a panic leaves one for 15 s. A failed
  insert ends the sign-in before its code is used. A failed delete costs others at most the rest of the 15 s.
- No token stored counts as a refusal only after the same wait, so a first sign-in after an earlier refusal is safe.

**`mark_idp_refused`**
- `update users ... returning last_sign_in_at` waits for a running `store.sign_in` and then returns the newest value.
  `delete ... returning refresh_ciphertext` waits for a holder and returns the newest row, or none if it was deleted.
- Every `Ok(false)` drops the transaction, which takes back the ended sessions, their audit records and the
  notifications (PostgreSQL sends those at commit). No record says something that was undone.
- `sealed` changes at each store (a fresh AES-GCM nonce), so the same token stored twice still counts as stored again:
  that errs towards asking again. The loop can't run on: 20 s for replays, two rounds in `conclude`.

**Locks and dropped transactions**
- Person, sessions, Dex token, connections: the order holds in `mark_idp_refused`, `change_user`, offboarding, a password
  reset and the connector's deletion. `lock_dex_token` reads the person without locking, so it adds no edge.
  `save_dex_token` takes only a key-share lock on the person, and only for a new row. No cycle PostgreSQL could see.
- Dropping a `RefreshLock` queues the rollback, and sqlx's spawned return of the connection sends it (the store's
  `after_release` ping, 10 s at most, or closing it). `mark_idp_refused` may start first and then waits for it
  briefly; it can't deadlock.
- The old code ended the held session in one transaction and the rest in another. Now one transaction ends them all, so a
  failure in between no longer leaves half.

**Other people and events**
- Offboarding, disabling or a connector's deletion during the wait: the refresh's refusal comes out as out of date (the
  token is gone), and the second round answers `Disabled`, or `Refused` for the deleted connector. The session keeps the
  first reason (`offboarded`, `disabled`, `connector_deleted`).
- A refresh that let its session go and then finds the person confirmed answers 503 and records `unavailable`; its token
  wasn't rotated. A client that hung up: the task finishes, and the lock it returns is rolled back.
- A database error while waiting answers 500 and ends nothing. Dex unreachable or failing ends nothing, as before.
- The daily check: 503-like outcomes after two stale rounds count as `kept` (again in a day). That is right, since the
  person has just signed in, twice.
- Strangers can't lengthen anyone's wait: only the rows there at the refusal are waited for, and a made-up code is
  answered at once. Both times are PostgreSQL's. The purge uses the replica's clock, with an hour's margin.
- Old replicas: `docs/running.md` already tells people to stop them all before `migrate`.
