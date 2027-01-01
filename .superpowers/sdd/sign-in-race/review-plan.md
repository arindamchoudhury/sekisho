# Review: design and decisions (reviewer 1 of 3)

Read only; nothing was run. I read the diff, the code around it, design section 9.1, plan 2's notes, Dex v2.46.1's source
(`server/tokens/refresh_store.go`, `refresh_lookup.go`, `server/grants/authcode.go`, `refresh.go`), ACH `9881c9c` and Obot `ad06e3400`.

**Verdict: the design is right and the fix holds. 0 Critical, 0 Important, 7 Minor.** Most of the Minors are claims that say
more than the code does.

## Findings

### M1. "Not covered" leaves out cases that still end a person's access
Design section 9.1 (D398), last sentence; `crates/sekisho-store/src/dex_tokens.rs:21-23`; `docs/people-and-sign-in.md:176`.

The design names one uncovered case: two sign-ins of one person at once. These are uncovered too:

- **Dex replaced the token but the sign-in failed here**: its answer came after 10 s or was lost, the ID token failed a check,
  or the store failed. `finish_sign_in` deletes the row at once and the new token is lost.
- **The replica died** between Dex's replacement and the store. The row runs out after 15 s.
- **A store that takes over 15 s**, and **old replicas during a rolling upgrade**. Both are in the brief, not in the design.
  An old replica writes no row, doesn't wait, and its `mark_idp_refused` compares nothing.

Scenario: Ada signs in on a second laptop and Dex replaces her token but answers after 11 s. The sign-in fails with
"temporarily unavailable". The next refresh of her first session, or the daily check, is refused with nothing pending: her
sessions end, her keys become invalid and her connected accounts are removed. Signing in again restores the keys, not the
accounts. This isn't a regression, and Sekisho can't tell whose token was lost. But the design reads as if it were solved,
and the public page says plainly that "Signing in on another machine doesn't end the sessions a person already has."

The comment on `DEX_EXCHANGE_LIMIT`, "Past it, the replica has stopped", is wrong for the same reason: a store waiting for
a connection or a lock (30 s each) passes it with the replica alive.

Fix: list all of them in section 9.1, correct the comment, and say in `docs/` "a sign-in that finishes". Open a GitHub issue
if the owner wants the lost-answer case looked at.

### M2. "Now only by a connector's deletion" is false
Design section 9.1, "a refusal recorded meanwhile (now only by a connector's deletion, D398) stands"; the test comment at
`crates/sekisho-auth/tests/oauth.rs:841`.

`ask_dex` commits the rotated token before `tokens.rs` rotates the session and calls `record`. Between the two, a second
session's refresh or the daily check can lock the new token, show it to Dex and be refused for real (the token was revoked
at Dex in that moment). Its `mark_idp_refused` finds the same sealed token and the same `last_sign_in_at`, so it records the
refusal. The first refresh's `confirm_identity` then meets `idp_refused_at` and answers `Refused`. That is right, and it is
the case D127 and `users.rs:619-621` ("came from a later check at Dex than this answer") describe. The code is fine; the
text contradicts it, and someone could later remove the check because of it. The renamed test no longer covers the case.

Fix: "(a later check at Dex, or a connector's deletion)". Keep a test where `mark_idp_refused`, with the current `seen`, runs
after the token is stored and before `record`; a store test of `confirm_identity` after `mark_idp_refused` is enough.

### M3. A waiting refresh keeps its session's row and a pool connection for up to 15 s more
`crates/sekisho-auth/src/revalidate.rs:281, 298` (`exchanges_over` runs while `conclude` still has `held`).

The comment "Holds no connection between looks" is true of the daily check only. A refresh holds `RefreshLock`'s transaction
all through the wait. Consequences, all bounded:

- **Disabling or offboarding that person waits on the row.** Their access lasts up to 15 s longer, and with a slow Dex the
  admin's call can reach the 30 s `lock_timeout` and fail.
- **A loop PostgreSQL can't see.** Refresh A was really refused and is in `mark_idp_refused`: it holds Ada's `users` row and
  waits for session B's row. Refresh B holds that row and waits for Ada's new sign-in. The sign-in waits for the `users` row.
  It ends only when the sign-in's row runs out, 15 s after it began, so Ada's browser hangs that long. It needs the sign-in to
  begin between A's look at the pending rows and B's, so it is rare.
- **The pool.** Twenty refused refreshes on one replica while a row is stuck use the whole default pool, which the hooks share.
  It takes a mass refusal, such as Dex losing its storage.

Fix: either let the session go before waiting when something is pending, and lock it again after (checking that it is still
live with the same refresh token), or keep this and say so: correct the comment, and name the loop beside the "backstop"
sentence in section 9.1. I would do the second now; the first costs more code than the risk is worth.

### M4. The 60 s budget ignores the lock waits
`crates/sekisho-auth/src/revalidate.rs:33-37, 48-51`; `crates/sekisho-store/src/lib.rs:118-120`.

The assertion says "a re-check ends before its session's transaction does". The sum leaves out `lock_dex_token`, which can
wait 30 s for the row (plus the wait for a pool connection) before the first token is shown, and again at each look. With
three sessions of one person and a slow Dex: 25 s for the row, 20 s for two tries and 15 s of waiting is 60. The outcome is
harmless (the refresh answers 500, its refresh token still works, and the rotated Dex token is in a transaction of its own),
so only the claim is wrong. Also `lib.rs:120` still says "a refresh waits on Dex for at most about 20 s". It is now up to 55 s
with the wait for sign-ins.

Fix: say "apart from waiting for the person's token row" in both comments and the assertion's text, and update `lib.rs:120`.

### M5. Two comments describe the old order
`crates/sekisho-auth/src/revalidate.rs:107-112`: `revalidate_session` still says "a refusal or a disabled user has ended the
session through the lock". A refusal now drops the lock, and `mark_idp_refused` ends the session with the others; after an
out-of-date refusal the lock is gone and nothing ended. Plan 2's note (lines 771-776, "On a refusal the task ends the session
through the lock (`idp_refused`) and commits, then marks the user") is stale too and has no D398 pointer, unlike the next one.

Fix: update the doc comment; add "(changed by D398)" to the note.

### M6. Two places could be simpler
- `crates/sekisho-auth/src/oauth.rs:754-780`: `sign_in` and `save_dex_token` are two transactions, so a person can be "signed
  in" with the old token still stored. That gap is why `DexTokenSeen` also needs `last_sign_in_at`. It is also what makes the
  "store takes over 15 s" case bad: a refusal recorded between the two sets `idp_refused_at` again, the new token is stored
  after it, and the keys stay invalid although the person has just signed in. Each later refresh is refused too, until they
  sign in once more. One transaction for both would close this and let the comparison use the sealed token alone.
- `revalidate.rs:174-206`: after an out-of-date refusal, a refresh asks Dex again and throws a good answer away
  (`Ok(_) if for_a_refresh && held.is_none() => break`) to answer 503. It could answer 503 at once: the client's retry asks
  Dex anyway. The second round would be left to the daily check, which uses its answer.

Neither is needed to ship. The first is worth an issue.

### M7. The decision names no standard, and ACH's part is understated
`.claude/CLAUDE.md` rule 7 asks for the standards that apply, by version or date. D398 cites Dex, ACH and Obot only. RFC 6749
section 5.2 is the relevant one: `invalid_grant` covers "invalid, expired, revoked" alike, which is why Dex's answer can't
tell the cases apart. The text also credits the compare-before-recording to Obot alone. ACH does it too at the same commit:
`replayDexToken` looks again when the stored token changed, and `endSessionsOnRefusal` ends nothing when `cur != presented`
(`internal/platformapi/auth/oauth_token.go`). What ACH lacks is the wait.

Fix: one sentence for each.

## Checked and right

- **The cause.** Dex's `RefreshStore.Create` deletes the old token before it returns the new one, and `LookupRefreshToken`
  gives a missing token the same error as one claimed twice. Dex's own comment there says it is usually a newer login.
- **The ordering argument.** The row is committed before Dex is asked. The rows are listed after Dex has refused. So the
  sign-in that caused a refusal is either listed or over, and if over, its token is what the next look reads. Later sign-ins
  can't have caused that refusal, and `mark_idp_refused`'s comparison covers one that overtakes it.
- **Across replicas.** All state is in PostgreSQL, and the 15 s is measured by its clock on both sides. Only the hourly purge
  uses a replica's clock, with an hour's margin.
- **Crashes.** A row left behind delays refusals by 15 s at most and is purged hourly. A panic or a failed delete does the
  same. Graceful shutdown waits for the request, which waits for the sign-in's task.
- **Rolling upgrade.** Migration 0033 only adds a table, so old replicas keep working; what they don't do is in M1.
- **A real refusal isn't lost.** Waiting for a fixed list, not for "none pending", means a steady stream of sign-ins can't put
  it off. An out-of-date one is asked again at once. If that is out of date too, the person was confirmed twice meanwhile; a
  refresh still gets no token, and the daily check looks again a day later.
- **No new way to attack it.** A row needs a sign-in request Sekisho issued (a made-up code ends at once), lasts 15 s at most, and only delays.
- **Atomic.** When `mark_idp_refused` returns false, its transaction is dropped: the sessions, audit events and notification
  go with it. Its lock order (person, sessions, Dex token) is unchanged.
- **The design choice.** A fixed pause would slow every refusal and still guess. Answering 503 while anything is pending would
  be less code, but busy installs would never record a refusal. The person isn't known before the exchange, so a row per
  person isn't possible. A small table is the simplest that works.
- **Decisions.** "Our call" is right for D398 (rule 6). It keeps the owner's 2026-11-12 decision that a 400 `invalid_grant` is
  a refusal. It is in sections 9.1 and 14, `decisions.tsv`, the log and `CLAUDE.local.md`; `docs/` is updated in the same
  change and links to no private note.
- **Other claims in the design text** about Obot (`ErrMCPOAuthGrantChanged`), ACH's plain `invalid_grant` ending no session
  (`errDexTokenLost`), the 503 and "a real refusal waits for nothing" match the code.
