# F1 code review: correctness and security

Read: the whole path from `start_mcp_upkeep` to the published config, the
schema, both docs pages. Ran: `sekisho-store` `checks_are_retried…` (passes)
and `sekisho-mcp` `--test refresh` (10 pass). Everything else below is from
reading the code; no timing was measured.

## Findings

**M1 (Minor). The upgrade page still says "up to a day".**
`docs/running.md:87-90`: a server Sekisho checks itself "leaves its
environments' tools at its next daily check, and comes back up to a day after
you turn the setting on". That is exactly the `Unsupported` wait this change
shortens: it is now at most about 30 minutes. An admin who turns on
`allow_private_network` after the upgrade is told to expect a day out.
Fix: "up to 30 minutes after".

**M2 (Minor). With several replicas one failure can count two or three times,
so the 1 and 5 minute waits are skipped.**
`crates/sekisho-store/src/mcp/flows.rs:125-136`, `due_checks` at 91. Nothing
claims a due server, and `record_check` adds 1 to `failures` whatever the row
says by then. Case: three replicas, DNS hanging, so a lookup takes the full
5 s (`address.rs:12`). All three read the list before the first one records.
The records follow each other: failures 1, 2, 3, and the next check is 30
minutes away after a single outage moment, not 1. The updated test shows the
sequence: calls to `record_check` right after each other give 1, 5, 30. It
needs the replicas' rounds to overlap: likely when lookups hang or the round
is long, unlikely when DNS answers "no such name" at once. `Unknown` already
had this; `Unsupported` now shares it. One replica is not affected. Fix: count
and move the date only if the row is still due
(`next_check_at is null or next_check_at <= $4`).

**M3 (Minor). Hosts whose lookup hangs are now waited for one after another
every 30 minutes instead of once a day.**
`crates/sekisho-mcp/src/probe.rs:25-35`, `address.rs:12`. Each costs 5 s. Case:
100 applied entries under a DNS zone whose name servers don't answer: about 8
minutes per round, every 30 minutes. In that time a new entry isn't checked
(`docs/mcp.md:564` promises "up to" 30 seconds) and `revoke_retired`, next in
the same loop (`app.rs:414-419`), waits, so tokens of removed connections are
revoked late. From about 360 such hosts the loop never catches up. Names that
fail at once cost almost nothing. The same loop already did this for `Unknown`
servers that hang (up to 30 s each), so it is a known shape made more frequent,
not a new one. `probe_tools_due` in the same file asks 8 at once for this very
reason; the same would do here.

**M4 (Minor). Servers already out at the upgrade still wait out their old day.**
`flows.rs:91-101`. No migration touches `next_check_at`, so a row recorded
`unsupported` by the old code stays out for up to 24 hours more, once, and there
is no command to check it sooner. A one-line update in the next migration
(`set next_check_at = now() where mode = 'unsupported'`) ends it; accepting it
is reasonable too, since nothing is released.

## Checked and right

- **Ways to reach `Unsupported` from a check:** URL unreadable or without a
  host; host doesn't resolve or the lookup timed out; an address refused;
  Sekisho's own address. All come from `reachable`, before anything is sent, so
  a permanent one costs at most one lookup and three small queries each 30
  minutes. For 500 such servers that is one lookup every 3.6 s on average. The
  due date is shared in the database, so replicas don't multiply it except in
  M2's overlap. A reserved header or several personal headers also show as
  unsupported, but come from the entry, not from a check, and aren't affected.
- **A lookup that fails later, in `ask`,** gives `Unknown`, which was already
  retried.
- **The count.** It runs on across `Unknown` and `Unsupported`, and a known
  answer resets it to 0. SQL reads the old `failures` in both `case`s, so the
  steps are 1, 5, 30, 30. A server that fails its daily check starts at 1 minute.
- **A server that has challenged** is turned into `oauth` before `retry` is
  worked out: it stays in the tools and is asked daily, as before.
- **A changed URL** is a new row, checked at the next round. Going back to an
  earlier URL now finds a wait of at most 30 minutes, not a day.
- **A state that doesn't change writes and announces nothing**
  (`servers.rs:439-452`), so a steady failure causes no reload.
- **A reason that changes** does not rewrite the gateway config: unsupported
  servers are left out of it (`render/mcp.rs:72-77`) and an equal config is not
  saved again (`gateway_config.rs:26-42`). The reason names the first refused
  address, so a private host with several addresses in rotating order does
  announce a change at some checks: each replica then reloads its cache and
  renders once. At most one per such server per 30 minutes; not worth a finding.
- **Address rules aren't weaker.** Every check resolves anew, refuses the lot if
  any address is refused, and Sekisho connects only through the same rules. A
  host whose DNS answers alternate between allowed and refused gets more tries,
  and a pass holds for a day; but whoever controls that DNS could already pass
  the first check, so nothing new is gained. Sekisho's own addresses are
  resolved again each round and also matched by name.

## There before, not made worse (not findings)

- **A failed check can stick for ever.** `probe.rs:28` skips an entry whose
  sign-in is settled, and `servers.rs:131` puts a stored `Unsupported` before
  the entry's own setting. Case: `sign_in: auto`, a DNS failure is recorded, the
  admin sets `sign_in: none` or `oauth` (a natural workaround) with the same
  URL: no check runs again and nothing deletes the row, so the server stays out
  until its URL changes or `auto` returns. The shorter retry makes the window
  smaller. It is the same complaint F1 is about, so worth a follow-up.
- One failed lookup at the daily check still removes a working server's tools
  at once, now for about 1 to 1.5 minutes.
- Two replicas that see different DNS overwrite each other's answer.

## Counts and verdict

Critical 0, Important 0, Minor 4. **Approve**: the request is met; fix M1 in
this change, the rest is optional.
