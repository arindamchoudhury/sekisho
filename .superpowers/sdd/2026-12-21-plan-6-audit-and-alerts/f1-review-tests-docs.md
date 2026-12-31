# Follow-up F1, code review: tests and public docs

## Findings

### T1 (Minor, fix in the same commit): `docs/running.md` still says "up to a day"

`docs/running.md:87-91`: an MCP server at a private address "leaves its
environments' tools at its next daily check, and comes back up to a day after
you turn the setting on."

The first half is still right (a known answer is checked daily). The second is
now wrong: the refused server is `Unsupported`, so it is asked again after 1,
5, then every 30 minutes. Turning `allow_private_network` on doesn't make a
check due (`update_in`, `crates/sekisho-store/src/catalog/sources.rs:247`,
only touches the source; my scratch run showed 0 servers due just after it).
So it comes back up to about 30 minutes after. It also contradicts the
changed section of `docs/mcp.md`, which the same bullet links to.

Fix: "and comes back within about 30 minutes of your turning the setting on."

Minor because the admin only expects a longer wait than there is. The owner
asked for docs, though, and the project's rule is that a change updates every
page it affects in the same commit.

### T2 (Minor): the new sentence in `docs/mcp.md` is wrong for a server found out by a refusal

`docs/mcp.md:562-563`: "In the last two cases the server is left out of the
tools, and checked again after 1, 5 and then every 30 minutes."

Failing case: a server lists its tools to anyone and refused a call with a
good 401, so `challenged` is true. At its daily check it is down, or its host
doesn't resolve. `record_check` (`flows.rs:119-125`) replaces the state with
`OAuth`: the server stays in the tools and is next asked a day later. The old
text already said this wrongly for a host that doesn't resolve; the new
sentence says it for "unknown" too. `docs/running.md:90` has it right ("Two
kinds stay").

Fix: add to the paragraph on such servers (`docs/mcp.md:570`) that sign-in
then stays on, and the server stays in the tools, whatever later checks find.

### T3 (Minor): nothing proves that a failed lookup gives `Unsupported`, or that the server comes back

The changed store test passes in a hand-made `Unsupported`. The step before it,
`reachable` failing and `check` answering `Unsupported`
(`crates/sekisho-mcp/src/probe.rs:206-210`), has no test: no file in
`crates/sekisho-mcp/tests` or `e2e` checks for `Unsupported`. `refresh.rs:201`
covers only `down`, which is `Unknown`. Concrete miss: if `check` took a
failed `reachable` for `ServerState::None`, I found no test that would notice, and
the server would wait a day again.

A small test covers it with no change to the code or helpers. I ran it from a
scratch crate and it passes in under a second:

- `world(.., false)` with one server at the mock (loopback, so refused) and one
  at `http://no-such-host.invalid/mcp`;
- `check_due`: both are `Unsupported`; `due_checks(start)` is empty and
  `due_checks(start + 90 s)` has both;
- `update_source` with `allow_private_network: Some(true)`, set
  `next_check_at = now()` as the test at `refresh.rs:243` does, `check_due`:
  the first is `ServerSignIn::None`.

## Checked and right

- **The changed test proves the new behaviour.** With the old code the first
  `Unsupported` round fails at "due after 1 minute and 5 seconds" (it would be
  due after a day). From reading; I didn't revert the code to run it.
- **It still proves what it did.** The `Unknown` round is the old test
  unchanged (1, 5, 30, 30, then a known answer and a day), and the challenge
  part follows from the same state. The second round adds that a known answer
  resets the count, which wasn't proved before.
- It passes here, as does `checks_tell_open_servers_from_those_that_sign_in`.
- **`docs/mcp.md`, the other changed sentences:** "answers anything else, or
  nothing: unknown" (`check`, `probe.rs:212-228`); "it can't be used, and
  Sekisho sends it nothing" (`check` returns before `ask`); 1, 5, 30 and daily
  (`flows.rs:125-133`); every 30 seconds (`MCP_UPKEEP_EVERY`); both states are
  left out by the gateway (`render/mcp.rs:72-77`) and the hooks
  (`cache.rs:768`).
- No plan, task or decision number and no private link in the changed docs.
- `docs/running.md:212`, `docs/gateway.md:278-280` and `README.md` need no
  change. No other page gives a waiting time for these checks.

## There before, not made worse (not counted)

- **P1, worth its own follow-up: setting `sign_in` doesn't bring back a server
  that is `Unsupported`; it leaves it out for good.** `headers_and_sign_in`
  (`crates/sekisho-store/src/mcp/servers.rs:131`) looks at the stored
  `Unsupported` before the entry's `sign_in`, and `check_due` (`probe.rs:28`)
  skips an entry that settles its sign-in, so the row is never updated. Shown
  in a scratch run: `Unsupported`, then the entry says `oauth` at the same URL
  and the address is allowed; three more due checks later it is still
  `Unsupported`. The new retry can't help, since such an entry is never asked.
  `docs/mcp.md:551` says the entry's value "settles it", so an admin with a
  missing server may well try this.
- **P2: an admin can't find out why a server is missing.** The reason ("the
  host doesn't resolve from the Sekisho server") is stored, but `check` logs
  nothing and no API shows it. `docs/mcp.md:462` promises "409 with the
  reason" when Sekisho can't sign in to a server, but the answer is always
  "this server needs no connection" (`crates/sekisho-mcp/src/lib.rs:168`,
  `300-304`).
- **P3: the test's margin is 5 seconds of real time.** `record_check` and
  `due_checks` each call `now()`, so "not due yet" fails if over 5 seconds pass
  between them. There are now eight such places, not four. Both functions take
  the time as an argument, so one fixed `let start = now()` would remove it.
- Servers already `Unsupported` when this version is installed keep their old
  `next_check_at`, so they wait up to a day once more.

## Result

Critical 0, Important 0, Minor 3. **Approve after fixes**: T1 before the
commit; T2 and T3 are a sentence and a small test.
