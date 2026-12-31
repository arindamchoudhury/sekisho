# F1b code review: the judge

Base `710bc16` plus the uncommitted change. 10 findings from the three reviews,
merged to 8. **Approve after the fixes in `f1b-judge-fixes.diff`: 0 Critical, 0
Important, 8 Minor. 7 now, 1 later, 0 dismissed.** No question for the owner.

`f1b-judge-fixes.diff` goes on top of the working tree as it is (the F1b change
stays in place): `git apply .superpowers/sdd/2026-12-21-plan-6-audit-and-alerts/f1b-judge-fixes.diff`.
`git apply --check` passes, and it gives the files I tested.

## Findings

| # | From | Grade | Ruling |
|---|---|---|---|
| J1 | P1, C1, T2 | Minor | Now: reword the warning |
| J2 | C2 | Minor | Now: add `source` |
| J3 | C3 | Minor | Now: the check stays due after a pass |
| J4 | T1 | Minor | Now: the test covers refused addresses and the retry |
| J5 | D1 | Minor | Now: the docs name the log line |
| J6 | P2 | Minor | Now: one word in `running.md` |
| J7 | D2 | Minor | Now: two words in `gateway.md` |
| J8 | C4 | Minor | Later, with open item (d) |

**J1, the warning can be false: true.** `check` answers `Unsupported` for a
server that challenged a call, and `record_check` then stores `oauth`
(`flows.rs:125-136`), so its tools stay while the log says they are left out.
Chosen: P1's rewording, with "host and address". Every `Unsupported` that
reaches that line comes from `reachable`, so the new text is always true, also
before the write, and for a server no environment lists. C1's fix changes a
public store function's return type for a log line, and logs nothing when a
challenged server's host is gone, which an operator should also look at. T2's
text is longer and says no more that is useful.

**J2: true.** Entry names are unique only within a source. One field.

**J3, C3's claim: true, shown by running it.** I refused a server three times
(as in the old fault), let its address pass while its entry said `none`, then
set the entry to `auto` and ran the next round:

| | After that round | Asked again |
|---|---|---|
| Working tree | `Unknown`, out of the tools | after about 30 minutes |
| With the fix | `None`, back in | a day later |

The fix, checked for what else it could do:
- *Later rounds.* While the entry settles its sign-in, the row is due but its
  mode is `unknown`, so `check_due` skips it with no lookup and no write. That is
  already so for each entry settled from the start.
- *Back to `auto`.* It is due, so it gets a real check in the next round (30 s).
  Until then it is out, as a new entry is.
- *Replicas.* Two that pass it at once write the same thing; the second changes
  no row and notifies nobody. A late refusal over a pass is retried at the usual
  times, as before. A pass no longer uses up a retry step, so open item (b) is
  slightly better.
- *Skipping `record_check`'s `challenged` rule.* `challenged` and `unsupported`
  can be stored together only by a race. The entry's own setting still counts,
  and back at `auto` the next round's `record_check` stores `oauth` again. At
  worst 30 s out.
- *Notification.* `record_server_state` sends it, in its own transaction, so the
  gateway follows as before.

**J4: true.** By reading, the old test passes with a version that only looks
the host up, and with one that skips a server still refused. Both now fail (below).

**J5: true.** I moved the sentence into a paragraph of its own, since the line is
logged for every server, not only for those whose entry settles the sign-in.

**J6, J7: true, small.** Both are about the server this change concerns. J7
without the extra link: the sentence before it already links to the same page.

**J8, C4: true, not for this commit.** One pass is final for a settled entry, so
an address that turns private or into Sekisho's own later isn't noticed. An
entry settled from the start is never checked at all, which is item (d); this
adds only the entries that came back. The fix for (d), checking every settled
entry's address daily and at the retry times after a refusal, covers both. The
ledger text below records it.

## What I ran

On a copy, with its own target folder and the shared test database; nothing in
the checkout was changed but the two files of this report.

| Code, with the final test | Result |
|---|---|
| Final | passes |
| `HEAD`'s `probe.rs` (the fault itself) | fails: `open` still `Unsupported` |
| The working tree's `probe.rs` (without J3) | fails: `open` isn't due |
| Only a DNS lookup in place of `reachable` | fails: `metadata` let in |
| `reachable` without Sekisho's own addresses | fails: `own` let in |
| A server still refused is skipped, not recorded | fails: `lost` due at once |
| `servers.rs` ignores a refusal once the entry settles it | fails: `lost` let in |

With the final diff: `sekisho-store` and `sekisho-mcp` 618 passed, 0 failed
(nextest, Windows, 66 s); `cargo fmt --check` and clippy (`-D warnings`, both
crates, all targets) clean. Not run: the workspace, e2e. No test covers the
warning's text (J1, J2); I checked it by reading.

## Text for the private notes

No new decision number: it amends D261. The owner asked for the fix; how it
works is our call. `CLAUDE.local.md`, plan 5's ledger and the plans index need
no change. Run the audit afterwards.

**Design, D261** (`2026-11-08-sekisho-release-1-design.md:1691`), after
"`none` **(D278)**.":

> That doesn't bring back a server already refused for its host or address:
> Sekisho checks those again at the same times, and the entry's setting counts
> once they pass **(our call, 2026-12-31)**.

**Design, section 14** (`:5439-5440`), replace "an entry's `sign_in` (D278)."
with:

> an entry's `sign_in` (D278), which counts for a server refused for its host or
> address only once they pass a later check (2026-12-31; amends D261, section
> 9.7).

**Plan 5** (`2026-12-01-plan-5-mcp-and-a2a.md:1172`), after "`sign_in: none`
always means `None` (D278).":

> (Amended 2026-12-31: not while a refusal of its host or address is stored,
> which Task 7's ruling puts first. Those are checked again after 1, 5 and then
> every 30 minutes; once they pass, the state becomes `Unknown` and the entry's
> setting counts.)

**Plan 6** (`2026-12-21-plan-6-audit-and-alerts.md`, Task 14 Part A's as-built
note), after "as when the answer is unknown.":

> An entry whose `sign_in` was set after such a refusal has its host and address
> checked at the same times, and comes back once they pass (F1b, 2026-12-31).

**Plan 6's ledger**, a new last line (add the commit's hash once there is one):

> F1b (2026-12-31, the owner's request): open item (a) is fixed. A settled entry with a stored refusal has its host and address checked at the retry times and comes back once they pass; each failed check logs a warning. Reviews: request 0C/0I/2M, correctness 0C/0I/4M, tests and docs 0C/0I/4M; the judge: 10 merged to 8 Minor, 7 fixed, 1 left (f1b-review-{plan,correctness,tests-docs,judge}.md). Store and mcp 618 passed on Windows, 0 failed. (b) to (e) stay open: (c) costs one more lookup, at most 5 s, for each such entry when due; (d) also holds for an entry that came back, whose address isn't checked again (fix for both: check every settled entry's address daily, and at the retry times after a refusal); for (e) the reason is now in the log.

**`.private/state-log.md`**, after the F1 entry:

> - **Follow-up F1b (2026-12-31):** an MCP server ruled out while its `sign_in`
>   was `auto` stayed out for good once the entry set `oauth` or `none`. Its host
>   and address are now checked again after 1, 5 and then every 30 minutes, and
>   it comes back once they pass; each failed check logs a warning. Three
>   reviewers and a judge: 8 Minor, 7 fixed, 1 left with plan 6's open item (d).
>   `sekisho-store` and `sekisho-mcp`: 618 passed on Windows.
