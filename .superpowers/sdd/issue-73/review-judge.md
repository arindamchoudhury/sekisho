# Judge's verdict on issue #73

Read only: traced in the code, nothing built or run. The package is the same as the working tree.

**0 Critical, 1 Important, 14 Minor upheld. 1 finding needs no change. Fix the Important one before committing.**

P = review-plan, C = review-correctness, T = review-tests-docs.

## Important

### J1. A tool missing at the first check is carried over whenever it returns (P-I1, C-I1, T-M4): upheld

- `crates/sekisho-store/src/tool_grants.rs:635-638` compares the stored digest with `digest_before` and doesn't look at
  `present`. A tool that vanishes only gets `present = false` (725-733), so its old digest stays. When it returns with
  another title, lines 700-716 move the approval and the grant is fresh again. This is issue #73's gap with no end date.
- I looked for something that stops it: the `approved_digest = u.b` clause doesn't (both hold the old digest), nor does
  `moved` (same URL), and no later step clears the row.
- It makes `docs/running.md` ("From that check on, every change makes the grant stale") and D396 ("once ... never again
  after that") false.

**Should the carry-over require `present`? Yes:** `if *present && digest.as_slice() == tool.digest_before.as_slice()`.

What then happens to an unchanged tool that is missing at the first check:
- While it is away its grant is stale and reaches nothing, as today and as before this change.
- When it returns, its row gets the new digest, the approval keeps the old one, and the grant stays stale. It shows in
  `grants pending` and needs one new approval. The same goes for a tool already missing at the upgrade.
- From then on, and for every approval made after the upgrade, a tool that returns as it was works again by itself.

Does that break "unchanged tools keep their grants after the upgrade"? Not for any tool listed at that check, which is
the upgrade step. For a missing one, nobody can tell whether it is unchanged: the earlier release stored no title. But
it is a narrow exception to the user's words, so **tell the user**, and mark it "our call" in D396.

A failed check stores nothing and costs no grant. A server that answers with an empty or partial list once does cost one
approval for each granted tool left out.

Rejected alternatives: only documenting the gap (leaves the issue open); a time limit (still carries over unseen changes).

Tests: old digests, `probe(&[])`, then the tool with another title: nothing reached, no `carried_over` record, and it is
in `pending_grants`. Say the exception in `running.md`, whose "Nobody has to approve anything again" needs it, and D396.
T-M4's wording ("the first check that lists the tool") would be wrong after this fix.

## Minor, fix in this change

| # | From | Evidence | Smallest correct fix |
|---|---|---|---|
| J2 | P-M2, C-M1, T-I1 | The help (`main.rs:501`), the prompt "Approve this definition?" and `running.md` say the definition is shown. `rows` prints the description only, cut at 500 characters with no mark (`tool_defs.rs:113`). Minor, not Important: the digest sent is right, "changed since" is shown and `agents.md` says so | Words only: the prompt, help and `running.md` say that the start of the description is shown and that the approval covers the whole definition, title and schemas too |
| J3 | T-I2 | `and g.approved_digest = u.b`: without it an approval already stale before the upgrade becomes fresh, and no test fails. Minor: the code is right | One test: `as_before_73`, then another `approved_digest`; probe; still stale, nothing reached, no `carried_over` |
| J4 | P-M3, C-M2, T-M9 | `approve` without `--digest` finds only what is in `grants pending`, so a refused grant, which worked before, is now exit 1. `cli.md` still says 404 for a stranger | Say in the hint and `cli.md` that a refused tool must be asked for again and that one already approved needs nothing; correct the 404 sentence |
| J5 | C-M3 | `grants.rs:233` takes the token before the question; it may have just over 5 minutes left (`token.rs:20`), and a 401 reads as "not signed in". Fails closed | Call `ctx.person()` again after `confirm` |
| J6 | P-M1 | `probe_candidates` (`mcp/servers.rs:235`) skips quarantined and unlisted servers, so their first check can be much later | `running.md`: the first check that succeeds, later for a server that is quarantined or in no environment. Keep carrying those over |
| J7 | T-M1 | The `carried_over` row is under `## Changes` in `audit.md` | Link `audit.md#changes` |
| J8 | T-M2 | `audit.md` says "the longer digest"; both are 64 hex digits | "the digest of the whole definition" |
| J9 | P-M5, T-M3 | "The requests waiting" in `main.rs:495`, `agent_grants.rs:189`, `grants.rs:8` and `:198` leaves out stale grants | Add "and approvals that went stale" |
| J10 | T-M5 | No test calls `pending_grants` for a stale A2A grant | One assertion after the "c2" sync in `an_a2a_grant_is_for_the_revision_approved` |
| J11 | T-M6 | `tests/grants.rs:325-333`: the manager and stranger have an empty pending list, so the approve route is never called | Pass the real digest (from `grants(&manager, "bot")`) with `unasked`. A made-up one could fail for the wrong reason |
| J12 | T-M8 | The pinned old digest has all four fields; the old formula wrote `null` for a missing one | Pin the second hash, `ce9a22be...7855`. I computed it again: right |
| J13 | T-M10 | Grants stale before the upgrade now appear in `grants pending`; `definition_sha256` on call records changes for read-only tools too (`mcp_guard.rs:1039`) | Two sentences in `running.md` |
| J14 | T-M11 | `agents.md` says a tool no longer listed needs a new approval; the test at `tool_grants.rs:651-679` shows it works again if it returns as it was | Correct the sentence |
| J15 | P-M4, P-M5, T-M12 | D396 names no ACH or Obot commit (rule 7). Obot's `digestWithoutCopy` leaves out description, icon and metadata, as P says. `CLAUDE.local.md:38` says D395, 395/395 | Add the commits that were read and one sentence on why Sekisho differs; update the line, and the state log |

## No change needed

- **T-M7** (no-terminal refusal untested): true, but the guard is older code that only moved (`main.rs:287`), and an empty
  answer is a no as well. A test that runs the binary against a signed-in server is more than this change needs.

## Fixes that would be wrong or go too far

- Storing and showing the title, or which fields changed, needs a migration and new API and CLI fields. The user didn't
  ask for it. Propose a follow-up issue: "Show owners what changed in a tool before they approve it". It matters, since
  in issue #73's own case the owner sees the same description as before. Create it only at the user's yes.
- For J4, don't fall back to an approval without a digest: that undoes the user's point 3. Don't list refused grants in
  `grants pending` either.
- For J6, don't stop carrying over servers checked late: their unchanged tools would lose their grants.

## The user's conditions

A title change makes a grant stale: met. Approving a changed tool is refused: met. Unchanged tools keep their grants: met
for every tool listed at the first successful check, with J1's exception for one that is missing then. Test results
weren't checked here.
