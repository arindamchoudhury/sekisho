# Review brief: the address of an MCP server whose entry settles the sign-in is checked daily

Uncommitted in the working tree on `e45e8f5`; diff in `f1c-review-package.diff`.

**The gap** (the ledger's "Open after F1", item (d)). An entry that settles its
sign-in (`sign_in: oauth` or `none`, `oauth_scopes`, or a required client) was
never checked, so a server at one of Sekisho's own addresses was served, though
design D261 says it isn't. After F1b (`bccfc87`) one that had been refused came
back once its address passed, and was then never checked again.

**The owner's request (2026-12-31):** they quoted "One daily check would fix
both, and it's in the ledger" and asked for it. Daily is agreed as the rhythm.
No commit or push without asking.

**The change.** `check_due` (`crates/sekisho-mcp/src/probe.rs`) now checks the
host and address (`reachable`) of every due settled entry, and sends the server
nothing. `Store::record_address_check` (`crates/sekisho-store/src/mcp/flows.rs`)
stores `Unsupported` when refused (retried after 1, 5, then every 30 minutes),
else `Unknown`, due in a day. A refusal counts even for a server that has
challenged. `due_checks` makes an entry that goes back to `auto` due at once: it
tells an address-only pass by `unknown` with no failure counted.
`McpServerSpec::settles_sign_in` is new; `refused_servers` is gone.

**Known effects, chosen by the controller; say if you disagree and why.**
- A failed DNS lookup at a daily check now takes a settled server's tools away
  until a retry passes (1 minute at best), as it already does for `auto`.
- After the upgrade, a settled server at a private address whose source lacks
  `allow_private_network` leaves within about 30 seconds. It was served before.
- A new settled entry is in the tools until its first check, up to 30 seconds.

**Out of scope** (ledger): (b) overlapping replicas, (c) one check after
another, (e) no admin view of why. Say if this change makes one of them worse
enough to fix now; (c) in particular, since many more servers are now checked.

**Evidence:** the end-to-end test in `refresh.rs` failed before the change;
`sekisho-store`, `sekisho-mcp` and `sekisho-catalog` 714 passed, 0 failed
(nextest, Windows). The full workspace and e2e haven't run.

**Rules.** Read-only: change nothing in the checkout but your own report file,
touch no Git state, start no other agents, no WSL2. Reviewers run no cargo.
Public docs never name plans, tasks or decision numbers. No secret in any
report. Grade Critical / Important / Minor; each finding gives file:line, what
goes wrong and for whom, and an exact fix. Don't pad: no findings is a fine
answer.
