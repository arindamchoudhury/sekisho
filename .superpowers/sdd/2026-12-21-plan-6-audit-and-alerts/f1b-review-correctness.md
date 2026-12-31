# F1b code review 2 of 3: correctness and security

By reading only; nothing was run.

**0 Critical, 0 Important, 4 Minor (C1 to C3 now, C4 later with open item (d)).**
The fix does what it says: a settled entry with a stored refusal comes back
only after its address passes, and the change reaches the gateway.

## Findings

### C1 (Minor, now): the warning is false for a server that has challenged

`crates/sekisho-mcp/src/probe.rs:42-48`, with
`crates/sekisho-store/src/mcp/flows.rs:125-137`.

An `auto` server with `challenged = true` whose host doesn't resolve at its
daily check: `check` returns `Unsupported`, so the log says it "can't be used
and is left out of the tools". `record_check` then stores `oauth`, and the
server stays in. An admin reading the log looks for a removal that didn't
happen. `docs/mcp.md` says correctly that such a server stays.

The warning also comes before the write, so it appears even if the write fails.

Fix: let `record_check` say what it stored, and log that.

`flows.rs`: change the return type to `Result<ServerState>`, the last line to
`Ok(state.clone())`, and add to its comment "Returns what was stored."

`probe.rs`, in place of lines 42-48:

```rust
let stored = s
    .store
    .record_check(server.entry, &server.url, &state, OffsetDateTime::now_utc())
    .await?;
if let ServerState::Unsupported(why) = &stored {
    tracing::warn!(server = %server.key.name, source = %server.key.source, reason = %why,
        "an MCP server can't be used and is left out of the tools");
}
```

Test: in `crates/sekisho-store/tests/mcp.rs`, after `record_challenge`, a
`record_check` with `Unsupported` returns `ServerState::OAuth`.

### C2 (Minor, now): the warning doesn't say which source's server it is

`probe.rs:43`. Two sources may hold the same entry name (that is why
`name@source` exists), so with two of them the admin can't tell which one is
out. The fix is the `source` field in C1's code. Older log lines in this crate
have the same gap; they needn't change here.

### C3 (Minor, now): back to `auto` soon after a pass, a working server is out for up to 30 minutes

`probe.rs:36` with `flows.rs:138-155`.

When the address passes, `record_check` stores `Unknown`, which counts as a
failure: `failures` goes up and the next check is set 5 or 30 minutes ahead
(1 minute only if no failure was counted before). While the entry is settled
that has no effect. If an admin sets it back to `auto` (or removes
`oauth_scopes`) in that time, the stored `Unknown` now counts, the server leaves
the tools, and it isn't asked until that time is over. Before this change the
old refusal was overdue by then, so it was asked in the next 30-second round.

Fix: on a pass, store the state without a new time. The old time has passed, so
the entry is due at once if it goes back to `auto`; while it stays settled it is
skipped, since its state is no longer `unsupported`.

```rust
match reachable(s, &server).await {
    Ok(_) => {
        // Nothing more to ask while the entry settles it. Its check stays
        // due, so an entry that goes back to `auto` is asked at once.
        s.store
            .record_server_state(server.entry, &server.url, &ServerState::Unknown)
            .await?;
        continue;
    }
    Err(why) => ServerState::Unsupported(why),
}
```

Test: in the new test, seed the refusals with `record_check` at a time two
minutes ago; after `check_due`, `due_checks(now)` still holds "open" and doesn't
hold "lost".

### C4 (Minor, later, with open item (d)): one pass is final for a settled entry

`probe.rs:32-41`. After one pass the state is `Unknown` and a settled entry is
never checked again. So a server refused as private, or as Sekisho's own, gets in
for good if a single lookup answers something else:

- its DNS gives a public address once, then the private one again;
- Sekisho's own internal name fails to resolve in that round, so
  `OwnAddresses::resolve` (`address.rs:361-370`) has only the name, and another
  name for the same address isn't recognised;
- `allow_private_network` is on for one check, then turned off.

This isn't a new way in: an entry settled from the start, or given a new URL, is
never checked at all (item (d)). It makes (d) slightly wider, because until now a
stored refusal on a settled entry never ended. It needs an admin's or a source's
edit plus one of the above, so I wouldn't hold this commit for it.

Fix, when (d) is done: check the address of every settled entry too, daily after
a pass and at the retry times after a refusal. That covers both cases and makes
`refused_servers` unnecessary. Add to (d) in the ledger: "and a settled entry
whose refusal ended is not checked again".

## Paths traced, no fault found

- **Reaching the gateway and other replicas.** `record_server_state` notifies
  `McpServers` in the same transaction, only when mode or reason changed. The
  publisher (`app.rs`, `changes_config`) and the hooks' cache (`cache.rs`,
  `changes_auth`) both listen for it. `Unsupported` to `Unknown` is a change; a
  repeated refusal with the same reason sends nothing.
- **Order in `headers_and_sign_in`.** After a pass, reserved headers and more than
  one personal header still refuse; a personal header, `none`, `oauth`,
  `static_oauth` and `oauth_scopes` each apply as the entry says. All three settled
  forms match `check_due`'s `settled`.
- **Applied revision.** `due_checks` and the environments both read
  `applied_revision_id`, so they judge the same spec and URL.
- **The URL changes during a check.** The answer is stored under the old URL;
  the new one has no row. Going back to the old URL finds its row and, if
  refused, checks it.
- **`auto` to settled during a check.** A refusal stored then is picked up at its
  retry time. **Settled to `auto` during a check** stores `Unknown`, and it is asked
  again (C3 covers the wait).
- **`refused` read before `due_checks`.** A refusal stored between the two is
  skipped for one round (30 s). One that ended between them isn't due, or is
  checked once more. Neither lets a server in.
- **Challenged and refused at once.** Can't be stored: `record_challenge` writes
  `oauth`, and `record_check` keeps it.
- **Quarantined or removed entries** aren't in `due_checks`; their row waits, and
  they are checked when they return.
- **Errors part way.** What was stored stays; the rest is still due and is tried
  in 30 s. As before, a write that always fails would hold up those after it.
- **Item (b), overlapping replicas.** No worse. A late refusal over a pass is
  checked again at the retry time, where before it was final.
- **Item (c), one after another.** Slightly worse: each refused settled entry adds
  up to 5 s (one lookup) when due. It sends no request, so never the 30 s.
- **Secrets in the log.** None. `reachable`'s reasons are fixed text, or an IP
  address with fixed text; never the URL, host or a server's words. The name is a
  parsed `EntryName`. The address is already in the stored reason.
- **Noise.** At most about 48 lines a day for each refused server, from whichever
  replica checks it. Reasonable for something an admin should fix.
