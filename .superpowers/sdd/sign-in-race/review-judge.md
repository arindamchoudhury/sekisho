# Judge: the sign-in race (D398)

2027-01-01. Read only; nothing was built or run. `review-package.diff` matches the working tree, migration included.
Labels: P = `review-plan.md`, C = `review-correctness.md`, T = `review-tests-docs.md`.

**Verdict: approve, after the small changes under "Before a commit". 0 Critical, 0 Important open, 7 Minor open.**

## 1. The reviewers' findings

None could be disproved outright. All P and C findings are Minor; T-I1 and T-I2 were rightly Important.

| Finding | Ruling | In the corrected tree |
|---|---|---|
| T-I1 sealed-token comparison untested | Upheld, Important | Resolved. `replaced` is now tried while `last_sign_in_at` is unchanged, so the second check is reached, and the undone session end is asserted |
| T-I2 an out-of-date refusal untested | Upheld, Important | Resolved by `a_refusal_overtaken_by_a_sign_in_ends_nothing` (refresh 503, daily check `Ok`); but see N1 |
| P-M1, C-M5, T-M8 uncovered cases missing | Upheld, Minor | Resolved in design 9.1, `docs/` and the `DEX_EXCHANGE_LIMIT` comment. The issue is still to be made |
| P-M2, C-M6, T-M7 "only by a connector's deletion" | Upheld, Minor | Resolved; the `users.rs` comment needs rewrapping (N5) |
| P-M3, C-M1 the circle and the held session | Upheld, Minor | Resolved. The wait ends after 5 s, the session goes and nothing is recorded, so the mistaken removal in C-M1 can't follow from it |
| P-M4, C-M2 the 60 s budget | Upheld, Minor | Resolved. The elapsed time is checked after every lock and before every replay, so a good answer comes within 20 + 2x10 = 40 s. A later lock wait can pass 60 s, but the session isn't needed then |
| C-M3, second half of P-M4: "about 20 s" in `lib.rs` | Upheld, Minor | **Partly.** The new number is still too low (N2) |
| C-M4 a second refusal logged as a sign-in | Upheld, Minor | Resolved: it stands at once, and the log line is reworded. One needless `Users` notification stays; harmless |
| P-M5, T-M6 old comments | Upheld, Minor | Resolved |
| P-M6 one transaction; answer 503 at once | Upheld as suggestions | The second is done. The first is for an issue |
| P-M7 no standard named, ACH understated | Upheld, Minor | Resolved; the ACH and Obot names it relies on are in the clones |
| T-M1 the old test's case lost | Upheld, Minor | Partly: the comparison is tested in the store, not under a racing refresh. Enough |
| T-M2 timing that can stop forcing anything | Upheld, Minor | Resolved: the fake Dex holds its answer until it was shown a token, and the helper fails if the action ends early |
| T-M3, T-M4 | Upheld, Minor | Resolved (the same helper; the callback's `error` is checked) |
| T-M5 behaviour without a test | Upheld, Minor | Open: add to issue #47. The one that matters is that the note goes only after the token is stored |
| T-M9 older notes | Upheld, Minor | Plan 2 is corrected. **`plans/README.md:26` is not** (N3) |
| T-M10 the docs paragraph | Upheld, Minor | Resolved, but for one phrase (N4) |

## 2. The two questions

**Can the 5 s limit put a genuine refusal off for ever? Not in a way that gives access.**
- A refresh is put off only if some sign-in noted before its refusal lasts over 5 s more. If Dex is always that slow on a
  busy install, every refresh can answer 503. But a 503 gives no token, so access ends with the last access token (an hour).
- Keys don't depend on refreshes. The daily check waits for the whole 15 s, after which every row has run out by
  PostgreSQL's clock. In `ask_dex` the "same token" test comes before the 20 s test, so a slow wait can't turn a settled
  refusal into "unavailable".
- Only the rows there at the refusal are waited for, so a stream of new sign-ins doesn't prolong it. A refusal found out
  of date means that the person was confirmed or signed in meanwhile.

**Is letting a refusal stand when the token is gone safe with a sign-in under way? Yes.** With S the sign-in and R the
refusal:
- S has run `store.sign_in`, R saw the time before: `last_sign_in_at` differs, and it is compared first. R changes nothing,
  also when S hasn't stored its token yet.
- R saw the time after `store.sign_in`: S's row was pending at the refusal, so R waited and then found S's token. (A store
  over 15 s, for the daily check, is the named gap. A refresh answers 503.)
- R commits before `store.sign_in`: that clears `idp_refused_at`, and the new session is made later. The sessions and
  accounts were already removed by whoever deleted the token.
- S stored its token: one is there and differs, so nothing changes.
- The token was deleted by offboarding or a connector's deletion: access had ended anyway.
- A password reset also deletes the token without refusing the person. A daily check that claimed the person just before
  would then mark them refused, as it would on the old code: `ask_dex` treats "no token" as a refusal. A tiny, older
  window; for the issue.

## 3. New findings in the corrections (all Minor)

- **N1. `a_refusal_overtaken_by_a_sign_in_ends_nothing` can lose its own race** (`crates/sekisho-auth/tests/oauth.rs`).
  The refresh starts first, and `overtake` then needs a connection, perhaps a new one, before it can lock the person's
  row. On a loaded runner the refusal can be recorded before that: 400, and the test fails. It is unlikely, since the
  refresh has many more statements to run, but this change began with a test that failed by timing. Fix: take the lock
  (`begin` and the `update`) before starting the refresh or `revalidate`, then join with "wait for the lock, clear the
  failure, commit". Nothing before `mark_idp_refused` locks the person's row, so this can't block.
- **N2. `crates/sekisho-store/src/lib.rs:120`: "about 20 s at most, and 5 more" is untrue.** A first
  round can take 14 s (an answer lost after 10 s, then a refusal), the wait 5 s, and a second round, begun within the 20 s,
  another 20 s: 39 s, and 5 more if that is refused too. Write "up to about 45 s when Dex is slow and a sign-in replaced
  the token". It matters there, as the lock limit beside it is 30 s.
- **N3. `.private/superpowers/plans/README.md:26`** still says of two sign-ins stored out of order "though the next refresh
  looks again". It finds the same token and ends the person's access, as D398 now says.
- **N4. `docs/people-and-sign-in.md`: "trying again works"** isn't so when Dex really refused the person: the next try can
  answer 400. Write "answers 503 and can be tried again". Also `docs/audit.md:114` explains `unavailable` as "Dex
  couldn't be reached, or failed"; add "or a refusal couldn't be settled while sign-ins were in progress".
- **N5. `crates/sekisho-store/src/users.rs:620`**: the comment line is far over the width; rewrap it.
- **N6. `DexTokenSeen`'s comment and the header of `revalidate.rs`** say a refusal counts only while the refused token is
  still the stored one. Since the correction it also counts when the token is gone. Add that.
- **N7. No open GitHub issue** covers the cases left out. Draft one for the owner: sign-ins stored out of order, a sign-in
  that fails after Dex replaced the token, one transaction for `sign_in` and `save_dex_token`, and the reset window above.

Looked at and not a finding: the daily check's `wait + 100 ms` could only answer "not settled" wrongly if a query's answer
took over 100 ms to come back exactly as a row ran out; the check then waits a day. The other new tests hold: 5 s
against a limit of 12 s and a row of 15 s; 300 ms of holding against 5 s and 10 s limits.

## Before a commit

1. N1 (a few lines in one test), N2, N3, N4, N5, N6: text.
2. Run `sekisho-store` and `sekisho-auth` tests, fmt and clippy of both (and `sekisho-testkit`), and `audit.sh` on the
   final tree: the brief's results are from before the corrections.
3. Show the owner the draft issue (N7) and the additions to #47.

No second review is needed for these.
