# F1c code review: correctness and security

Base `e45e8f5` plus the uncommitted change. By reading only; nothing was run.

**0 Critical, 1 Important, 2 Minor.** The gap (d) is closed: a settled server at
one of Sekisho's own addresses leaves at its first check and is looked at again
daily. The Important one is about what else the change takes out.

## C1 (Important): a failed DNS lookup takes out settled servers that work

`crates/sekisho-mcp/src/probe.rs:31-34` with `:209-217`;
`crates/sekisho-store/src/address.rs:145-153`.

The gateway, not Sekisho, makes the calls to MCP servers, and looks the host up
itself. For a settled entry "doesn't resolve from the Sekisho server" therefore
says neither that the server is down nor that its address is forbidden. The
change treats it as a refusal. I disagree with this known effect, for two reasons:

1. **A server whose host resolves only on the gateway's network leaves for good
   at the upgrade.** With `sign_in: none`, or a personal header on a settled
   entry, it was served until now, and this was the only way to have one, since
   `auto` refuses it. No setting brings it back: `resolve_checked` refuses an
   unresolved host even with `allow_private_network`. Sekisho supports this
   network layout for providers (`check_destination`, `address.rs:123-137`;
   `docs/providers-and-models.md:66`). The brief lists only private addresses,
   and so does `docs/running.md:87-95`.
2. **One DNS hiccup takes out many at once.** The first round after the upgrade
   checks every settled server within seconds or minutes, so all are due again
   together each day. One failed lookup each, with no second try, then removes
   them from every environment for at least a minute. A coding tool that lists
   its tools in that minute may lack them for its whole session. Settled servers
   were immune before.

Keeping them in gives up no protection that the check has. An unresolved host
has no address to refuse, Sekisho's own hosts are still matched by name, and the
docs already say Sekisho doesn't check what the gateway connects to
(`running.md`, "Two things go by other rules"). F1's judge advised this for item
(d): "check such entries for Sekisho's own address only, so that a DNS failure
doesn't take them out" (`f1-review-judge.md`, "What guards an entry ...").

**Fix.** An unresolved host leaves a settled entry's state as it is: in if it
was never refused, out if it was (so a refused server can't return by failing to
resolve).

- `address.rs`: `pub const UNRESOLVED: &str = "the host doesn't resolve from the
  Sekisho server";`, used by `resolve_checked`.
- `probe.rs`, `reachable`: before the lookup, so that an own host is refused by
  name even when it doesn't resolve:

  ```rust
  if is_own_address(&url, &[], &s.own) {
      return Err("it is one of Sekisho's own addresses".into());
  }
  ```

- `probe.rs`, `check_due`, for a settled entry:

  ```rust
  match reachable(s, &server).await {
      Err(why) if why == UNRESOLVED => {
          tracing::warn!(server = %server.key.name, source = %server.key.source,
              "an MCP server's host doesn't resolve, so its address wasn't checked");
          s.store.record_unresolved(server.entry, &server.url, now).await?;
          continue;
      }
      // as now
  }
  ```

- `flows.rs`:

  ```rust
  /// The host of an entry that settles its sign-in didn't resolve, so there was
  /// no address to check: what was known stays, a refusal too.
  pub async fn record_unresolved(&self, entry: Uuid, url: &str, now: OffsetDateTime) -> Result<()> {
      sqlx::query(
          "insert into mcp_server_sign_in (entry_id, url, mode, checked_at) \
           values ($1, $2, 'unknown', now()) on conflict do nothing",
      )
      .bind(entry).bind(url).execute(&self.pool).await?;
      let refused: bool = sqlx::query_scalar(
          "select mode = 'unsupported' from mcp_server_sign_in where entry_id = $1 and url = $2",
      )
      .bind(entry).bind(url).fetch_one(&self.pool).await?;
      self.schedule_check(entry, url, refused, now).await
  }
  ```

  The `due_checks` marker still holds: a row that isn't refused gets
  `failures = 0`, so an `unknown` one is due at once when back at `auto`.
- Tests: in the new `refresh.rs` test, `lost` (never refused) stays in; in F1b's
  test, where the refusal is stored first, `lost` stays out as now.
- Docs: `mcp.md` (the "When the entry settles" paragraph) says so.

What stays: a host refused under `auto` for not resolving, then given
`sign_in: none`, stays out until it resolves (F1b's rule).

If the owner prefers the present behaviour, the least to do is to name hosts
that only the gateway resolves in `docs/running.md:87-95`, with what to do (make
the host resolve for Sekisho too) **before** the upgrade.

## C2 (Minor, now): checks run one after another, and one error ends the round

`probe.rs:26-54`. This is open item (c). This change makes it worse enough to fix:

- While DNS hangs, every due settled server costs 5 s: 300 take 25 minutes.
  An `auto` server that hangs costs up to 30 s, as before.
- "In the tools until its first check, up to 30 seconds" is then untrue. A new
  settled entry, or one with a new URL, at Sekisho's own address is served until
  the running round ends and the next reaches it. New `auto` entries stay out as
  long.
- `revoke_retired` runs after the round in the same loop (`app.rs`,
  `start_mcp_upkeep`), so retired tokens live that much longer.
- `?` on a store error drops the rest of the round, for instance when a source is
  deleted during it (the insert breaks the foreign key). The next round repairs it.

With healthy DNS a round of hundreds is a matter of seconds, so this needs a
DNS fault or many dead servers.

**Fix:** move the loop's body into `async fn check_one(s, server) -> Result<(),
StoreError>` and run it as `probe_tools_due` does (`JoinSet`, `PROBES_AT_ONCE`),
with settled entries first (`due.sort_by_key(|s| !s.spec.settles_sign_in())`).
Keep the first error, finish the others, then return it.

## C3 (Minor, later): a challenged `auto` server at Sekisho's own address is served

`crates/sekisho-store/src/mcp/flows.rs:113-135`. `record_check` turns any result
into `oauth` once a server has challenged, a refusal too. The new
`record_address_check` rightly doesn't. So:

- a settled, challenged server refused for Sekisho's own address comes back, and
  is next checked a day later, when its entry is set to `auto`;
- an `auto` one whose DNS moves to such an address is never taken out.

D261 says neither is served. It is older than this change and documented
("whatever a later check finds"), and needs a catalog writer or the server's own
DNS. But this commit is described as closing that gap, so the ledger should say
what is left.

**Fix, when wanted:** let a refusal through, except an unresolved host (else a DNS
failure takes these out as well):

```rust
let state = match state {
    ServerState::Unsupported(why) if why != UNRESOLVED => state,
    _ if challenged == Some(true) => &ServerState::OAuth,
    _ => state,
};
```

with `mcp.md` ("Two kinds of server stay") and `running.md:91-95` changed to match.

## Traced, no finding

- **The marker** (`unknown`, no failure counted, due later). `record_check` always
  counts a failure for `Unknown`, in earlier versions too. F1b's
  `record_server_state` alone only wrote rows already due. `record_challenge`
  writes `oauth`, and a row it creates has no `next_check_at`, so it is due. Between
  the two statements of a check the marker can show for a moment: one extra
  check at most. A crash there leaves the row due.
- **Auto to settled:** a refusal keeps the server out and keeps its retry times; a
  known answer was given after the address passed, and is checked again within a day.
- **Settled to auto:** due at once. A server known as `oauth` or `none` before is
  out for one round, since the pass wrote `unknown`. If a check that began while
  the entry was settled overwrites a real answer, the marker makes it due again.
- **URL changes:** state is by entry and URL. A late write goes to the old URL's
  row; going back to an old URL finds its row, refusal included.
- **Overlapping replicas:** no worse than (b). Two passes write the same thing, and
  the second notifies nobody.
- **Nothing of anyone's is deleted** when a server goes out. `prune` uses
  `servers_in`, which still lists it, and compares entry, URL and cap, not the
  sign-in (`connections.rs:264-323`): connections, kept instructions and clients
  stay. Names on the endpoint, key limits and tool grants stay too. A refused
  exchange (`exchange.rs`, `server`) doesn't mark the connection, nor does a 401
  in the gap (`refusals.rs`, `unauthorized`). Tool probes skip it and go on after.
- **The first round after an upgrade:** one notification for each settled server
  (a new row, or `oauth`/`none` to `unknown`), though most change nothing that is
  served. Both listeners drain the queue before they render or reload
  (`app.rs:687`, `cache.rs:1095`), so at 3,000 environments it costs a few renders
  in a row, and a new config version only if a server left. Later passes write no
  change and notify nobody.
- **Personal headers:** a stored refusal comes before the header in
  `headers_and_sign_in` (`servers.rs:131`), so a settled one leaves like the others;
  a pass leaves it in.
- **Own addresses** are resolved anew for each round, and `reachable` compares every
  address the host has. Loopback stays out of the gateway config whatever the
  state (`render/mcp.rs`, `refusal`).
