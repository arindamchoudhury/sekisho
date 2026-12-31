# F1 code review: the request, the plan and the decisions

Base `a574bd0`, uncommitted. Read only; one existing test run.

## Findings

### P1 (Important): `docs/running.md:87-90` still tells the old day

The page says that an MCP server at a newly private address "leaves its
environments' tools at its next daily check, and comes back **up to a day
after you turn the setting on**". That is this change's own case
(`reachable` fails, so `Unsupported`), and it is no longer true.

Case: a server has been `Unsupported` for some hours. The admin turns
`allow_private_network` on. The next check is at most 30 minutes away, plus
the 30 s between rounds, not a day. The page now also contradicts
`docs/mcp.md:562-563`, which it links to in the same sentence.

Why Important: the owner asked for docs with the change, the project's rule 2
wants every affected page in the same commit, and the text that defined F1
(`task-14a-review-judge.md`, J1) named this sentence as one of the two to
change. The effect on a reader is mild (they expect too long a wait).

Fix: "and comes back within about half an hour after you turn the setting on".
"At its next daily check" stays right for a server that worked until then.

### P2 (Minor): `docs/mcp.md:562` says every unknown server is left out

New text: "In the last two cases the server is left out of the tools". The
old text said that only of the last case. For "unknown" it is false for two
kinds of server that Sekisho does ask:

- One that takes a personal header, with `sign_in` left at `auto`.
  `check_due` (`probe.rs:28`) doesn't skip it. Case: it answers the question
  without a credential with a bare 401 and no OAuth metadata. That is
  recorded as `Unknown`, but `headers_and_sign_in`
  (`sekisho-store/src/mcp/servers.rs:135-136`) answers `PersonalHeader`
  before it looks at `Unknown`, and `usable` (`render/mcp.rs:72-77`) keeps it.
- One that has challenged a real call. `record_check` keeps it `oauth`
  whatever the check finds, so it stays in the tools and is asked daily.
  `docs/running.md:90-92` says so for the address case.

Fix, for example: "In the last two cases the server is checked again after 1,
5 and then every 30 minutes, and is left out of the tools meanwhile. Two kinds
are not left out when the answer is unknown: one that takes a header of your
own, and one whose refusal of a real call turned sign-in on (that one is
checked daily)."

### P3 (Minor): the notes don't record the new rule

- Plan 5, lines 1157-1159 and 1174: only `Unknown` is tried after 1, 5 and 30
  minutes, then "Servers are checked again daily"; a failed address "becomes
  `Unsupported`", with no word on its retry. Read alone, that gives the old
  behaviour.
- Plan 6, lines 3248-3250: "is asked again only after a day" is left as an open
  follow-up.
- Design, lines 1681-1683 (D261): "and again daily", with no faster retry. It
  never had the `Unknown` retry either, so this is a gap, not a contradiction.

Case: someone who builds or audits from these texts restores the day. The
timing is the owner's choice of 2026-12-31, so rule 5 (record it in the design
section and section 14, in the same change) applies. A dated clause on D261 and
on those plan lines is enough; no new decision number is needed. If the
controller already plans this for the commit, nothing more is owed. The F1
lines in the ledger and `CLAUDE.local.md` go with it.

## Checked and right

- **What was asked.** `Unsupported` now uses the same branch as `Unknown`: 1, 5,
  then 30 minutes. A usable answer sets the count to 0 and waits a day. Nothing
  else changed: no migration, no API, no change to which servers are served.
  It is the fix the Task 14 Part A judge proposed.
- **All `Unsupported` reasons, not DNS only.** The owner's words and the brief
  cover both. A refused address is retried too, which also helps the admin who
  turns the setting on. A retry that still fails is one lookup (5 s at most)
  and sends the server nothing, because `reachable` runs before `ask`. So the
  address rules and D362 are not weakened.
- **Was the day deliberate?** I found no reason for it. It came with `562eb80`,
  where the code split `Unknown` from everything else. Plan 5, Task 8's rulings
  in the ledger, the design, `decisions.tsv` and the state log give none. The
  only later mentions treat it as a fault to fix (F1).
- **Decisions.** No conflict with D261, D278 (`sign_in` settles it; those
  servers are skipped before `record_check`) or the rule that a real challenge
  outweighs every check (that server keeps `oauth` and the daily wait, and it
  never lost its tools).
- **Side effects.** `record_server_state` sends a change notice only when the
  mode or the reason changed, so a server that stays unresolvable causes no
  new gateway config every 30 minutes.
- **Test.** `checks_are_retried_and_a_real_challenge_stays` passes here (1
  passed). I didn't repeat the author's full run.

## Not findings (older, not made worse)

- A failed lookup still removes the tools at once, until the retry about a
  minute later. The owner asked for a faster retry, not for keeping the tools.
- A server marked `Unsupported` by the version before keeps its stored time, so
  it may wait out its day once after the upgrade.

## Counts and verdict

Critical 0, Important 1, Minor 2. **Approve after P1 is fixed**; the code does
what was asked. P2 and P3 are text to correct in the same commit.
