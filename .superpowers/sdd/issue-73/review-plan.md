# Review of issue #73: requirements and decisions

Read only; nothing was built or run but `audit.sh` (396 of 396 decisions present).
Findings come from reading the code, not from a failing test.

**Result: 0 Critical, 1 Important, 5 Minor.**

## Important

### I1. The carry-over stays open for a tool the first check doesn't list, and then approves a definition nobody approved

`crates/sekisho-store/src/tool_grants.rs:635-638` (and the `update` at 700-716).

`carried` is filled when the stored digest equals `digest_before`. It doesn't look at `present`, which the
same match arm has at hand. A tool that vanishes keeps its row and its old-format digest (725-733 writes
only `present = false`), with no end date.

Scenario:
1. Before the upgrade, `write` is approved for `bot`. Its row and its grant hold the old digest.
2. The first check after the upgrade gets a list without `write` (an outage at the server, a feature
   flag, or on purpose). The row becomes `present = false`, the grant is stale, `tool_grant.stale` is recorded.
3. Weeks later the server lists `write` again with the same four fields but another title, output schema or
   `_meta`. The old digest still matches, so the grant is moved to the new digest and works again. The record
   says `tool_grant.carried_over`, not that a changed tool was let in.

This is issue #73's own gap, after the upgrade is over. It also makes these false:
- `docs/running.md:113`: "From that check on, every change makes the grant stale."
- D396: the first probe moves the tool "once ... and never again after that".
- `a_tool_that_changed_during_the_upgrade_loses_its_grant` applies the right rule to a tool that changed
  and came back; a tool that vanished and came back gets the opposite.

A tool already missing before the upgrade behaves the same way.

Fix: carry only when the row is present: `if *present && digest == digest_before`. A tool missing at that
check had no working grant to keep, so "unchanged tools keep their grants" still holds; it shows in
`grants pending` when it returns. The cost: today a tool that returns as it was gets its approval back
(`a_tool_that_vanished_cannot_be_granted_and_a_grant_on_it_waits`), and one missing at that single check won't;
nobody can tell whether it is as it was, so failing closed is right, and the notes should say it. Add a test: old digests, `probe(&[])`, then `probe(&[titled("Read a file")])`,
expecting nothing reached and no `carried_over` record. If this is left as it is, the notes and D396 must say so.

## Minor

### M1. The notes understate how long the window can be
`docs/running.md:108-110`. "Within about 10 minutes, if it answers" holds only for servers that are checked.
`probe_candidates` (`crates/sekisho-store/src/mcp/servers.rs:235`) leaves out servers that no environment
lists and quarantined ones, and `claim_tool_probes` leaves out servers that need sign-in. One listed again or
taken out of quarantine months after the upgrade is carried over then, whatever its title became meanwhile.
Fix: say that the move happens at the first check that succeeds, which for a server that isn't in use,
is quarantined or doesn't answer can be much later.

### M2. `grants approve` says it shows the definition, but shows only the description
`crates/sekisho-cli/src/commands/grants.rs:85-120`, `crates/sekisho-server/src/main.rs:501, 641`. The digest sent is
right, so the request is met to the letter. But in the issue's own case (only the title changed) the owner sees
"changed since", the same description as before (cut at 500 characters) and "Approve this definition?". They approve
the new title unseen. Only `docs/agents.md` says so; the command, its help and `docs/cli.md` don't.
Fix now: have the prompt and help say that only the description is shown and that the title, schemas or `_meta`
may be what changed. Showing the title and what changed needs a new column: propose a GitHub issue to the owner.

### M3. The CLI can no longer approve a refused grant by itself
`crates/sekisho-cli/src/commands/grants.rs:101-113`. `approve_grant_seen` accepts a grant in the `refused` state, and
before this change `sekisho grants approve` did too. Now the CLI looks only in `grants/pending`, which has no
refused grants, and answers "isn't waiting for you". `--digest` still works, but an owner who doesn't manage
the agent has no listing that shows the digest. An owner who refused by mistake must have the Manager ask again.
Fix: accept it and say so in `docs/cli.md` and the error's hint ("ask for it again").

### M4. D396 doesn't meet rule 7 on ACH and Obot
Design, D396, "Others:". It names no commits. It also leaves out the useful difference: Obot's `SourceDigest`
(`pkg/vmcp/drift.go:10-39`, clone at `ad06e3400`) leaves out description, icon and metadata on purpose, the
opposite of this decision. Its claim that Obot accepts old digests is right (`LegacySourceDigests`).
Fix: add both commits, and one sentence on why Sekisho counts them (an approval covers what people and models see).

### M5. Small texts left behind
- `CLAUDE.local.md:38` still says "D1–D395, audit 395/395"; `.private/state-log.md` has no entry yet.
- "The requests waiting" no longer covers what is listed: `crates/sekisho-server/src/api/agent_grants.rs:189`,
  `crates/sekisho-server/src/main.rs:495` (the `--help` text) and `crates/sekisho-cli/src/commands/grants.rs:198`.

## Checked and found right

- **Every field:** the digest takes the whole object, so `title`, `outputSchema`, `_meta`, `icons`, `execution`,
  `annotations` and unknown fields count. Only the three trace keys at the top of `_meta` are left out, as the owner
  decided. The question about `_meta` was put to the owner first, as asked.
- **CLI:** both paths of `grants approve` send a digest; a mismatch is 409 and approves nothing. Without a terminal and
  without `--digest` it approves nothing. No script or end-to-end test in the repository calls it without one.
- **Carry-over otherwise:** it needs the tool's stored digest and the approval's digest both to equal the old one.
  Requested and refused grants, grants already stale for another definition, and tools that changed four-field content
  are not approved. A server whose URL moved still sends its grants back to requested. Nothing blinks before the
  first check, since both sides still hold the old digest.
- **The known limit:** a title changed before the first check can't be seen. The owner chose that unchanged tools keep
  their grants, and the notes say it. The issue's "one new approval" is replaced by that decision.
- **D339, D346, D348:** the read-only default, the ratchet, header enforcement, own-request and owner rules are unchanged.
- **D340:** holds, but for I1.
- **D357, D358, D378:** the new record commits with its change, one per grant, holds state before and after and no secret.
  D359, D365 and D377 aren't touched; call records carry the digest in force.
- **Project rules:** docs are updated in the same change, D396 is in the section, section 14 and `decisions.tsv`,
  with the owner's and our calls told apart. No private note is linked from `docs/`.
- **Old and new replicas together:** already documented as unsupported.

Not checked: the claims about 15 public servers and SEP-3681, that the tests were seen failing first, and test results.
