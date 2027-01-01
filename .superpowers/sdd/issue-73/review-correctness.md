# Review: correctness and security (issue #73)

Method: read the diff and the code around it. Nothing was built or run, so every scenario below is traced by
hand, not reproduced.

Verdict: no Critical, 1 Important, 3 Minor. The three "done when" points hold in the code.

## Important

### I1. A tool missing from the first check keeps the old, weaker fingerprint for ever

`crates/sekisho-store/src/tool_grants.rs:635-638` (and the promise in `docs/running.md:112-119`, D396)

The carry-over looks only at the stored digest, not at `present`. A tool that the first probe after the upgrade
doesn't list gets `present = false` and keeps its old digest (lines 725-733). Nothing ever ends that state.

Scenario:
1. `write` is approved before the upgrade; `mcp_tools.digest` and `approved_digest` are the old digest.
2. The first probe after the upgrade doesn't list `write`. The grant goes stale.
3. Weeks later the server lists `write` with the same name, description, input schema and annotations, but
   another `title`, `outputSchema` and `_meta`.
4. `digest == digest_before`, so the tool is in `carried`. The approval moves to the new digest and the grant goes
   from stale to fresh. The agent reaches the tool, no one is asked, and the record says
   `tool_grant.carried_over`.

The same holds for a tool that had already vanished before the upgrade. This is issue #73's gap, left open with no
time limit for these tools. It contradicts D396 ("once, and never again after that") and the upgrade notes ("From
that check on, every change makes the grant stale").

Limit of the harm: the server must leave the tool out at that check, and a server could also have changed the title
before the check, which the notes do admit.

Fix: carry over only a tool that was there at the last probe:
`if *present && digest.as_slice() == tool.digest_before.as_slice()`. A tool that was away then needs one new
approval, and it shows in `grants pending` once it is back; say so in the notes. Add a test: old digests, probe
without the tool, probe with it under another title, expect nothing reached and no `carried_over` record. The
existing test of a tool that returns unchanged uses new digests, so it isn't affected.

## Minor

### M1. The prompt says "this definition" but shows only part of the description

`crates/sekisho-server/src/main.rs` (`"Approve this definition?"`), `crates/sekisho-cli/src/commands/grants.rs:249`

The digest covers the title, schemas, icons and `_meta`; the person sees the description, cut at 500 characters
with no mark (`tool_defs.rs:112`). A server changes only the title: the owner is shown the same text as last time,
with "changed since", and can approve without knowing what changed. `docs/agents.md` says the other fields aren't
shown; the terminal doesn't, and neither place mentions the cut.

Fix: say in the prompt that only the start of the description is shown and the approval covers the whole
definition. Storing and showing the title, or which fields changed, is a follow-up issue.

### M2. `grants approve` without `--digest` no longer works on a refused grant, and its hint doesn't help

`crates/sekisho-cli/src/commands/grants.rs:237-248`

`approve_grant_seen` doesn't look at the state, so until now an owner could approve a grant they had refused. The
CLI now looks in `grants pending`, which never lists refused ones, and answers "isn't waiting for you to approve
it". `--digest` still works, but an owner who doesn't Manage the agent has no listing that shows the digest.
The new upgrade notes tell owners to use `grants refuse`, so undoing one is likely. Approving a grant that is
already approved and fresh also changes from success to exit 1.

Fix: say in the error that a refused tool has to be asked for again (`sekisho agents grants request`) and that one
already approved needs nothing; note both in `docs/cli.md`.

### M3. The session token is taken before the question

`crates/sekisho-cli/src/commands/grants.rs:233` and `:258`

`token::current` may hand back a token with little more than 5 minutes left (`REUSE_MARGIN`, `token.rs:20`). If the
person reads for longer, the approval gets 401 and the CLI says they aren't signed in, though they are. It fails
closed.

Fix: call `ctx.person()` again after `confirm` returns.

## Checked and found right

- **Format prefix.** The old canonical text starts with `{`, the new with the prefix, so a new digest can't equal an
  old one short of a SHA-256 collision. `digest_before` is the same formula as at HEAD.
- **Canonical JSON.** Keys are sorted at every level, so `preserve_order`, which other crates turn on, changes
  nothing. `arbitrary_precision` isn't on.
- **Where the JSON comes from.** The probe passes the raw `Value` to `from_json` (`sekisho-mcp/src/probe.rs:541`),
  so unknown fields aren't lost in a typed struct.
- **`_meta` of odd types.** Null, text, number and array are all covered by the digest. Only an object loses the
  three trace keys, only at the top, and an object left empty equals none.
- **Repeat probes.** After the move the stored digest is the new one, so nothing is carried or recorded again.
- **Grants already stale** for another old digest aren't moved (`approved_digest = u.b`) and aren't recorded.
- **Refused and requested grants** hold no digest and aren't touched.
- **Several agents.** The update covers every approval of the tool; each gets its own record.
- **A server that moved.** Carried approvals are still taken back to `requested` and recorded as stale.
- **Replicas of the new version, and approvals, racing.** `record_probe` and `approve_grant_seen` lock the same
  entry row. The tool and its approvals move in one transaction, and the cache reads both in one query, so no
  reader sees a grant stale in between. `notify` fires, since a carried tool is always written.
- **Audit before and after** hold the old and new digest, as `docs/audit.md` says.
- **`pending_grants`.** A null `t` gives null, so the row isn't listed. An approved grant always has a digest (table
  check). `*` with no applied revision would be listed, but only source deletion clears it, in the transaction that
  deletes the entry. The `or` is inside brackets, so the owner filter covers stale grants too.
- **Empty digest.** The API answers 422 to `""`; it never means "no digest".
- **Race between showing and approving.** 409 and nothing approved, also when the upgrade's first probe lands in
  between.
- **No terminal, end of input, or anything but yes.** Nothing is approved, exit 1.
- **Terminal escapes.** Every cell goes through `plain`; the agent, entry and tool in messages are validated first.
- **Other callers.** `ask_terminal` prints the same text as before. No script, e2e test or workflow in the repo runs
  `grants approve`.

Not a finding: an old replica left running would write old digests back, and grants would go stale and fresh in turn
until it stops. `docs/README.md` already says mixed versions are unsupported and every old replica is stopped first.
