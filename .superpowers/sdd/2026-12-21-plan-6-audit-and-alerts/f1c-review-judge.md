# F1c code review: the judge

Base `e45e8f5` plus the uncommitted change. 14 findings from the three reviews,
merged to 11. **Approve after `f1c-judge-fixes.diff`: 0 Critical, 1 Important, 10
Minor. 9 now, 2 later, 0 dismissed.** Nothing only the owner can decide.

`f1c-judge-fixes.diff` goes on top of the working tree as it is:
`git apply .superpowers/sdd/2026-12-21-plan-6-audit-and-alerts/f1c-judge-fixes.diff`.
`git apply --check` passes, and it gives the files I tested.

## Findings

| # | From | Grade | Ruling |
|---|---|---|---|
| J1 | P1, C1 | Important | Now: a failed lookup keeps a settled server as it was |
| J2 | P2, T-I1 | Minor | Now: "Before you upgrade" names these servers |
| J3 | P3, C2 (order) | Minor | Now: settled entries are checked first |
| J4 | C2 (several at once, one error ends the round) | Minor | Later: open item (c), its own commit |
| J5 | P4, C3 | Minor | Later: open item (f) |
| J6 | T-M1 | Minor | Now: the test shows nothing is sent |
| J7 | T-M2 | Minor | Now: a test for a private address |
| J8 | T-M3 | Minor | Now, in the docs only |
| J9 | T-M4, P1's note | Minor | Now: "sends it nothing" is about this check |
| J10 | T-M5 | Minor | Now: "Checking MCP servers" |
| J11 | T-M6 | Minor | Now: seen failing, see below |

T-I1 is Minor once J1 is in: its worse half (a host only the gateway resolves)
is gone, and the page already told of the private case further down.

### J1: the design

True, and I found no good reason for the present behaviour: agentgateway resolves the name
itself, so a failed lookup at Sekisho neither shows that the server is down nor
that its address is forbidden. The two reviews' designs differ in five places:

| Question | Settled |
|---|---|
| Server already refused | Stays out (both). Else a refused host could return by failing to resolve |
| When it is tried again | After 1, 5, then every 30 minutes (P1), not daily (C1). Daily would leave a new server at Sekisho's own address in for a day because its first lookup failed |
| Sekisho's own names | Refused before the lookup (C1), as `alerts/deliver.rs` does. It also saves the 5 s wait |
| Log | The warning there is, whose reason says the host doesn't resolve. `docs/mcp.md` stays true |
| Told apart | By type. `resolve_checked` now answers `AddressError::{Unresolved, Refused(why)}` and `record_address_check` takes it. Both proposals compared text |

Checked against:
- **F1, an `auto` server:** unchanged. `check` turns either error into
  `Unsupported` with the same words: out, and 1, 5, 30 minutes.
- **F1b, a refused settled one:** out until its address passes. F1b's own test
  passes unchanged, `lost` included. A host refused under `auto` for not
  resolving stays out after `sign_in: none`, as documented.
- **`due_checks`' marker** (`unknown`, no failure counted): an unresolved entry
  always has a failure counted, so the marker still means "only its address
  passed".
- **Back to `auto` while unresolved:** it waits for its retry, at most 30
  minutes, as an `auto` entry with the same fault does, and is out meanwhile.
  Due at once would need a new column and would gain nothing while DNS is down.
  If `oauth` or `none` was known before, that stays and it is served at once.
- **No row yet:** one is inserted as `unknown`, to hold the retry time. Nobody is
  notified, since no row means the same.
- A host that only the gateway resolves costs a lookup and a warning every 30
  minutes. I accept that; it is what an `auto` one does.

### J3 and J4: one after another

Sorting is one line in `due_checks`, and it covers what this change makes
matter: a settled entry is served until its check, so it shouldn't wait behind
`auto` servers that hang for 30 s each.

Running several at once stays (c), for a commit of its own:
- With DNS working, a settled entry costs one lookup a day.
- With DNS hanging, each costs up to 5 s, and revoking retired tokens waits. But
  revoking needs DNS too, so nothing that could have worked is held up, and the
  round ends soon after DNS is back.
- What sorting doesn't cover: an entry added while a round is already stuck
  behind dead servers waits for it. Before this change it was never checked.
- A store error ending the round is older, and the next round repairs it.

So `docs/mcp.md` now says "usually" for the 30 seconds.

### J8

True: out for one round, because a pass writes `unknown` over an answer known
before. Keeping the old answer would serve one that may be a year old for up to
a day; storing `oauth` for a challenged server adds a rule to save 30 seconds.
The docs say it instead.

### J11

More than the theory it was graded as: one of my full runs failed in
`checks_tell_open_servers_from_those_that_sign_in` at `refresh.rs:253`, with the
server not due after `next_check_at = now()`. In the same run
`exchange.rs:338` failed the same way (`absolute_expires_at = now()`). Neither
failed in any other run, 25 stress runs included, so the database's clock was
most likely ahead for a moment; I didn't measure it then. The diff fixes both
places in `refresh.rs`. `exchange.rs:338` isn't part of this change: write
`now() - interval '1 second'` there in a test commit.

### Found while fixing

With Sekisho's own names checked before the lookup, no test covered the check by
address any more: every test wrote `127.0.0.1` on both sides. `own` is now at
`[::ffff:127.0.0.1]`, which only the address check catches.

## The public docs, sentence by sentence

- `mcp.md`, "When the entry settles": rewritten for J1 and J9.
- `mcp.md`, "Sekisho looks for servers": "or one set back to `sign_in: auto`"
  (J8), "usually" (J4), and "leaves if its address is refused" in place of "if
  the check fails", which a failed lookup would make false.
- `running.md`, "Before you upgrade": names settled servers in the table's first
  three rows, and at Sekisho's own addresses, which must move.
- `running.md`, "If you turn it on only afterwards": "and the earlier version
  never checked it" was not quite right. An entry that was checked under `auto`
  long ago is overdue and leaves at once too; one checked within the last day
  leaves at its next daily check. Now "usually within about 30 seconds".
- `running.md`, "Checking MCP servers": J10.

Every other changed sentence is true of the final code. Links: 0 broken.

## What I ran

On a copy, with its own target folder (deleted) and the shared test database.
In the checkout only this file and the diff are mine.

| Code, with the final tests | Result |
|---|---|
| Final | passes |
| A failed lookup refuses (the working tree's behaviour) | fails: `lost` out |
| A failed lookup is tried again only after a day | fails: `lost` not due |
| A failed lookup clears a stored refusal | fails: back in |
| Own names not checked before the lookup | fails: `named` let in |
| Own addresses not checked after it | fails: `own` let in (passed before the change above) |
| A settled server is asked as well | fails: 2 requests, 0 expected |
| `allow_private` always true | fails: `open` let in |
| No sorting | fails: `a` first, `b` expected |
| Settled entries skipped (the gap itself) | fails, 3 tests |
| `due_checks` without the marker | fails: not due back at `auto` |

`sekisho-store`, `sekisho-mcp` and `sekisho-catalog` (nextest, `--locked
--retries 0 --no-fail-fast`, Windows), 716 tests: 716 passed in both runs of the
final code. Before it, one run passed 716 and one failed the two clock tests of
J11. `cargo fmt --check` is clean, and so is clippy (`-D warnings`, all targets)
for those three, `sekisho-outbound` and `sekisho-server`. After those runs only
one word of `docs/mcp.md` changed. Not run: the workspace, e2e. Worth starting
after the push: `mcp`, `a2a` and `audit`. No test covers the warning's text.

## Later: the ledger

- **(c)** as above.
- **(f), new:** an `auto` entry whose server has challenged a call stays served
  even at Sekisho's own address, against D261 (`record_check`; older). With
  `AddressError` the fix is small: keep `oauth` for everything but `Refused`.
- **(g), new:** changing a source's `allow_private_network` makes no check due,
  so its servers stay in for up to a day, or out for up to 30 minutes (older).

## For the owner to know, not to decide

A server whose entry settles its sign-in, at a private address whose source
lacks `allow_private_network`, works today and leaves soon after the upgrade.
That is the rule the docs already gave; the upgrade notes now say so first.

## Text for the private notes

No new decision number: it amends D261 and D278. **The owner** asked for the
daily check (2026-12-31). Everything about how it works is **our call**. Plan
5's ledger and the plans index need no change. Run the audit afterwards.

**Design, D261** (`2026-11-08-sekisho-release-1-design.md:1690-1694`). Replace
"That doesn't bring back a server already refused ... **(our call,
2026-12-31)**." with:

> Sekisho then doesn't ask the server, but checks its host and address daily
> **(the owner, 2026-12-31)**, and soon after the entry is new or its URL
> changes. One at an address that isn't allowed, or at Sekisho's own, is left out
> and checked again at the same 1, 5 and 30 minutes; the entry's setting counts
> once it passes. A failed lookup is tried again at those times and changes
> nothing, since it says nothing about the address and agentgateway resolves the
> name itself. A new entry is served until its first check, usually for under 30
> seconds **(our calls, 2026-12-31 and 2027-01-01)**.

**Design, section 14** (`:4823-4825`), a new item after "(the owner,
2026-12-31; amends D261, section 9.7).":

> - An MCP server whose entry settles its sign-in has its host and address
>   checked daily too, so one at Sekisho's own address isn't served (the owner,
>   2026-12-31; amends D261 and D278, section 9.7).

**Design, section 14** (`:5442-5446`). Replace "which counts for a server refused
for its host or address only once they pass a later check (2026-12-31; amends
D261, section 9.7)" with:

> which counts while the server's address isn't refused; a failed lookup refuses
> nothing (2027-01-01; amends D261, section 9.7)

**Plan 5** (`2026-12-01-plan-5-mcp-and-a2a.md:1173-1176`). Replace the
parenthesis "(Amended 2026-12-31: not while ... setting counts.)" with:

> (Amended 2026-12-31 and 2027-01-01: not while a refusal of its host or address
> is stored, which Task 7's ruling puts first. Such an entry's host and address
> are checked when it is new or its URL changes, and daily, without asking the
> server; after a refusal, after 1, 5 and then every 30 minutes. Once they pass,
> the state becomes `Unknown` and the entry's setting counts. A failed lookup
> keeps the state and is tried again at the same times.)

**Plan 5** (`:1181-1182`). "one that fails becomes `Unsupported`": after "(and is
tried again as above, since 2026-12-31)" add:

> , except that a failed lookup changes nothing when the entry settles the
> sign-in

**Plan 6** (`2026-12-21-plan-6-audit-and-alerts.md:3254`), after "once they pass
(F1b, 2026-12-31).":

> Every entry that settles its sign-in now has its host and address checked
> daily (F1c, 2027-01-01); for those a failed lookup changes nothing.

**Plan 6's ledger** (`progress.md`), a new last line; add the commit's hash:

> F1c (2027-01-01; the owner asked for the daily check on 2026-12-31, how it works is our call): open item (d) is fixed, also for an entry that came back. A settled entry's host and address are checked when it is new or its URL changes, daily, and at the retry times after a refusal; the server is asked nothing. A failed lookup keeps the state and is tried again at the same times; Sekisho's own names are refused without a lookup; settled entries are checked first. Reviews: request 0C/1I/3M, correctness 0C/1I/2M, tests and docs 0C/1I/6M; the judge: 14 merged to 11 (1 Important, 10 Minor), 9 done, 2 left (f1c-review-{plan,correctness,tests-docs,judge}.md). Store, mcp and catalog 716 passed on Windows, 0 failed. Committed at the owner's yes as [..]. (b), (c) and (e) stay open: (c) costs up to 5 s for each settled entry while DNS hangs, and an entry added during a long round waits for it; next, in its own commit, as `probe_tools_due` does, one store error no longer ending the round. New: (f) an `auto` entry whose server has challenged a call stays served even at Sekisho's own address, against D261 (`record_check`; older); (g) changing a source's `allow_private_network` makes no check due, so its servers stay in for up to a day or out for up to 30 minutes (older); (h) `a_session_past_its_end_gets_no_token` (`sekisho-mcp/tests/exchange.rs:338`) failed once, most likely because the database's clock was ahead: use `now() - interval '1 second'`.

**`.private/state-log.md`**, after the F1b entry; add the commit's hash:

> - **Follow-up F1c (2027-01-01, `[..]`):** an MCP server whose entry settles its
>   sign-in was never checked, so one at Sekisho's own address was served. Its
>   host and address are now checked when it is new or its URL changes, daily (the
>   owner's request), and after 1, 5 and then every 30 minutes when refused. A
>   failed lookup changes nothing. Such a server at a private address leaves after
>   the upgrade if its source lacks `allow_private_network`. Three reviewers and a
>   judge: 1 Important, 10 Minor, 9 fixed, 2 left in plan 6's ledger, with two
>   other small gaps. `sekisho-store`, `sekisho-mcp` and `sekisho-catalog`: 716
>   passed on Windows.

**`CLAUDE.local.md:29`**. Replace "and F1b (one ruled out comes back once its
`sign_in` is set) as `bccfc87` (open items are in the ledger)" with:

> F1b (one ruled out comes back once its `sign_in` is set) as `bccfc87`, and F1c
> (one whose entry settles its sign-in has its address checked daily) as `[..]`
> (open items are in the ledger)
