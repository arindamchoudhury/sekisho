# F1b code review: the request, the plan and the decisions

Base `710bc16`, uncommitted. By reading only; nothing was run.

**0 Critical, 0 Important, 2 Minor, and the notes' text below.** The change does
what the owner asked. The code is the fix `f1-review-judge.md` gave.

## Findings

### P1 (Minor): the new warning is false for a server that challenged a call

`crates/sekisho-mcp/src/probe.rs:43-46`. The warning is logged from what the
check found, before `record_check` decides what is stored. For a server whose
401 turned sign-in on, `record_check` (`flows.rs:125-136`) stores `oauth`
whatever the check found, so it stays in the tools.

Case: an `auto` entry with `challenged = true`, and its host doesn't resolve at
the daily check. The operator reads "an MCP server can't be used and is left out
of the tools", while its tools are still served. `docs/mcp.md:564-567` says it
stays. `warn` is what an operator should act on (`docs/running.md:226`), so the
line sends them after the wrong thing.

Fix: say only what the check knows.

```rust
        if let ServerState::Unsupported(why) = &state {
            tracing::warn!(server = %server.key.name, reason = %why,
                "an MCP server failed the check of its address");
        }
```

### P2 (Minor): `docs/running.md:89-90` reads as if settling the sign-in brings a server back

"Two kinds stay: a server whose entry settles the sign-in, and ...". True only
if the entry settled it before the server was left out. Case: a server at a
newly private address has left the tools; the admin reads this line, sets
`sign_in: oauth`, and it stays out until `allow_private_network` is on. That is
right (the new paragraph in `docs/mcp.md` says so), but this page doesn't.

Fix: replace "a server whose entry settles the sign-in" with:

> a server whose entry already settled the sign-in

## Checked, and right

- **The request.** A refused entry given `oauth`, `none`, `oauth_scopes` or a
  required client is checked again, and comes back once its address passes. The
  warning is beyond the bare request, but it is part of the fix the judge
  proposed and the brief names it.
- **Plan 5, Task 7's ruling** (progress.md:81: a recorded `Unsupported` comes
  before `sign_in`). Kept: `servers.rs` isn't touched. Editing an entry alone
  lets nothing in.
- **D261, own addresses.** The settled branch uses the same `reachable` as
  `check`, so a server refused as Sekisho's own, or as private, stays refused
  while that is so.
- **D278.** After `Unknown` is stored, `headers_and_sign_in` uses the entry's own
  setting. `Unknown` isn't served as such for a settled entry. If the entry goes
  back to `auto`, it is `Unknown` and due, so it is asked properly.
- **`record_check`.** Unchanged; F1's times hold, and `failures` carries on
  through the edit. The change of mode notifies `McpServers`, so the gateway
  config follows. A row left by the old fault has long been due, so it is
  checked in the first round after the upgrade.
- **Entries settled from the start** are still skipped, as before.

## The known open items

- (b) overlapping replicas: the same; it now also applies to these entries.
- (c) one after another: slightly worse. A settled entry with a refusal now
  costs a lookup, at most 5 s, at each retry; before, nothing. Acceptable.
- (d) own address never checked for entries settled from the start: neither
  opened nor closed. An entry that has come back joins that group: its address
  isn't checked again.
- (e) no admin view: a little better, since the reason is now logged.

## Text for the private notes

No new decision number: it amends D261. The owner asked for the fix; how it
works is our call.

**Design, D261** (`2026-11-08-sekisho-release-1-design.md:1690-1691`), after
"`none` **(D278)**.":

> That doesn't bring back a server already refused for its host or address:
> Sekisho checks the address again at the same times, and the entry's setting
> counts once it passes (our call, 2026-12-31).

**Design, section 14**, in "Our calls", at `:5439-5440`, replace "an entry's
`sign_in` (D278)." with:

> an entry's `sign_in` (D278), which counts for a server refused for its
> address only once the address passes a later check (2026-12-31; amends D261,
> section 9.7).

**Plan 5, `:1171-1172`**, after "`sign_in: none` always means `None` (D278).":

> (Amended 2026-12-31: not while a refusal of its address is stored. Task 7's
> ruling puts that first. The address is then checked again after 1, 5 and
> every 30 minutes, and the state becomes `Unknown` once it passes, so the
> entry's setting counts.)

**Plan 6, `:3249-3252`**, after "as when the answer is unknown.":

> An entry whose `sign_in` was set after such a refusal has its address checked
> at the same times, and comes back once it passes (2026-12-31).

**Plan 6's ledger**, a new line after "Open after F1" (put in the commit's
hash and the review's result):

> F1b (2026-12-31, the owner's request): open item (a) is fixed. A settled entry
> with a stored refusal has its address checked at the retry times and comes back
> once it passes; a failed address check is logged as a warning. Items (b) to (e)
> stay open; (c) costs one more lookup for each such entry.

**`.private/state-log.md`**, after the F1 entry:

> - **F1b (2026-12-31):** an MCP server ruled out while its `sign_in` was `auto`
>   stayed out for good once the entry set `oauth` or `none`. Its address is now
>   checked again after 1, 5 and then every 30 minutes, and it comes back once
>   that passes. `sekisho-store` and `sekisho-mcp`: 618 passed on Windows.

`CLAUDE.local.md` needs no change: it points to the ledger for the open items.
Plan 5's ledger needs none either: its ruling stands. Run the audit afterwards.
