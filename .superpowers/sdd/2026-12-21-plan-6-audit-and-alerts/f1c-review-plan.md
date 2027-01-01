# F1c code review: the request, the design and the decisions

Base `e45e8f5`, uncommitted; the working tree still equals the diff on
2027-01-01. By reading only; nothing was run, so the code below is not compiled.

**0 Critical, 1 Important, 3 Minor, and the notes' text below.** The change does
what was asked: both halves of open item (d) are closed, daily, with the retry
times after a refusal. One effect goes past the request and should change before
the commit: a failed DNS lookup should not take out a settled server.

## Findings

### P1 (Important): a failed lookup takes a working server's tools from everyone

`crates/sekisho-mcp/src/probe.rs:53-62`, `crates/sekisho-store/src/mcp/flows.rs:138-153`.

`reachable` gives one kind of error for two different things: "this address is
refused" and "the lookup failed". For a settled entry both now store
`Unsupported`, and `servers.rs:131` puts that before the entry's own setting.

Case: an entry with `sign_in: none` has worked for months. At its daily check
the one lookup fails or takes over 5 s (`LOOKUP_TIMEOUT`). The server leaves the
gateway's config and every person's and key's tools until a retry passes: a
minute at best, 30 minutes per step if DNS is bad for longer. Before this change
nothing happened to it.

Why I disagree with this known effect:

- **It wasn't asked for.** The gap is about Sekisho's own address. A failed
  lookup says nothing about where the server is.
- **It protects nothing.** agentgateway resolves the name itself. If the host is
  really gone, calls fail anyway. If it isn't, Sekisho breaks what works. Someone
  who controls the name can answer Sekisho one way and the gateway another
  already; plan 5 (`:1182`) accepts that and leaves it to plan 8's egress rules.
- **"As it already does for `auto`" doesn't carry over.** There a check must
  reach the server to learn how it signs people in. Here the entry has said so.
  The owner's words for F1 (D261) are about not losing tools to "a short DNS
  failure"; this adds a way to lose them.
- **The checks fall together.** After the upgrade every settled entry is checked
  in the first round, so all are due in the same minute each day. One bad moment
  at the resolver takes them all out at once.
- **Sekisho already treats it differently for providers.** `check_destination`
  (`address.rs:118-133`) accepts a host that doesn't resolve when
  `allow_private_network` is on, "since it may resolve only on the gateway's
  network". A `sign_in: none` server like that works today and would leave for
  good. (`running.md:26-28` does say Sekisho reaches MCP servers too, so this is
  a supporting point, not the main one.)

Fix: a failed lookup keeps what the last check found and is tried again after 1,
5 and then every 30 minutes. A server already refused stays out; one that was
served stays served; Sekisho's own names are refused even when they don't
resolve. Retrying soon means a host can't dodge the daily check by failing once.

`crates/sekisho-store/src/address.rs`, above `resolve_checked`, and use it in its
first `Err`:

```rust
/// What [`resolve_checked`] says when the lookup found nothing: not a refusal
/// of an address.
pub const UNRESOLVED: &str = "the host doesn't resolve from the Sekisho server";
```

`probe.rs`, in `reachable`, instead of `.await?`:

```rust
    let found =
        match sekisho_store::address::resolve_checked(&host.to_owned(), port, server.allow_private)
            .await
        {
            Ok(found) => found,
            // Sekisho's own names are refused even when they don't resolve.
            Err(_) if is_own_address(&url, &[], &s.own) => {
                return Err("it is one of Sekisho's own addresses".into());
            }
            Err(why) => return Err(why),
        };
```

`probe.rs`, `check_due`:

```rust
    for server in s.store.due_checks(OffsetDateTime::now_utc()).await? {
        let settled = server.spec.settles_sign_in();
        let state = if !settled {
            check(s, &server).await
        } else {
            match reachable(s, &server).await {
                Ok(_) => ServerState::Unknown,
                Err(why) => ServerState::Unsupported(why),
            }
        };
        let refused = match &state {
            ServerState::Unsupported(why) => Some(why.clone()),
            _ => None,
        };
        if let Some(why) = &refused {
            // the warning, as it is
        }
        let now = OffsetDateTime::now_utc();
        if settled {
            let found = match refused {
                None => AddressCheck::Passed,
                Some(why) if why == UNRESOLVED => AddressCheck::Unresolved,
                Some(why) => AddressCheck::Refused(why),
            };
            s.store
                .record_address_check(server.entry, &server.url, found, now)
                .await?;
        } else {
            // as it is
        }
    }
```

`flows.rs` (export `AddressCheck` beside `RemoteServer`):

```rust
/// What a check of a server's host and address alone found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddressCheck {
    Passed,
    /// Why it can't be used.
    Refused(String),
    /// The lookup failed, which says nothing about the address.
    Unresolved,
}

    /// Records a check of the host and address alone, for an entry that
    /// settles its sign-in. The next is due as in [`Store::record_check`]. A
    /// refusal counts even for a server that has challenged: the entry, not
    /// the challenge, says how people sign in. A failed lookup keeps what the
    /// last check found, and is tried again at the same times.
    pub async fn record_address_check(
        &self,
        entry: Uuid,
        url: &str,
        found: AddressCheck,
        now: OffsetDateTime,
    ) -> Result<()> {
        let state = match found {
            AddressCheck::Passed => ServerState::Unknown,
            AddressCheck::Refused(why) => ServerState::Unsupported(why),
            AddressCheck::Unresolved => {
                // No row means `unknown`, so nobody needs to hear of this one.
                sqlx::query(
                    "insert into mcp_server_sign_in (entry_id, url, mode, checked_at) \
                     values ($1, $2, 'unknown', now()) on conflict do nothing",
                )
                .bind(entry)
                .bind(url)
                .execute(&self.pool)
                .await?;
                return self.schedule_check(entry, url, true, now).await;
            }
        };
        let retry = matches!(state, ServerState::Unsupported(_));
        self.record_server_state(entry, url, &state).await?;
        self.schedule_check(entry, url, retry, now).await
    }
```

`due_checks` needs no change. An unresolved settled entry has a failure counted,
so if it goes back to `auto` it waits for its next retry, at most 30 minutes, as
an `auto` entry with the same fault does.

Tests:

- `refresh.rs`, the new daily test: after the first round expect
  `ServerSignIn::None` for `lost` and `Unsupported` for `metadata` and `own`;
  `lost` isn't due at once and is due within 90 s. Add a server whose URL is one
  of `own.urls` at a host that doesn't resolve: `Unsupported`.
- `refresh.rs`, the older test needs no change: `lost` has a stored refusal there
  and must stay out.
- `tests/mcp.rs`, the new store test: pass `Refused(..)` and `Passed`. Add:
  `Unresolved` after `Passed` leaves the sign-in `None` and is due after a
  minute; `Unresolved` after `Refused` leaves it `Unsupported`.

`docs/mcp.md`, in place of the paragraph "When the entry settles the sign-in":

> When the entry settles the sign-in, Sekisho checks only the server's host and
> address for this, and doesn't ask the server: soon after the entry is new or
> its URL changes, then daily. A server at an address its source doesn't allow, or at Sekisho's
> own, is left out of the tools and checked again after 1, 5 and then every 30
> minutes. It comes back once its address passes; editing `sign_in` doesn't
> bring it back sooner. A host that doesn't resolve is checked again at the same
> times, and until it does the server stays as it was: in the tools, or out of
> them if it was left out before.

(The diff's "and sends it nothing" is also not quite true: a `sign_in: none`
server is asked for `tools/list` by the tool probes, `docs/agents.md:64`.)

### P2 (Minor): the upgrade note doesn't tell admins to look for these servers

`docs/running.md:70-76`. "Before you upgrade, look for hosts that an earlier
version took for public" lists only the ranges that became private. A settled
server at an ordinary private address (`10.0.0.5`) whose source lacks
`allow_private_network` isn't in that list, yet it leaves about 30 seconds after
the upgrade. The page says so only further down, under "If you turn it on only
afterwards". An admin who follows the first paragraph loses a working server.

Fix: after "as Istio's DNS proxy (`240.240.0.0/16`) and some VPN clients do."
add:

> Look too for MCP servers at any private address, `10.0.0.0/8` included, whose
> entry settles the sign-in (`sign_in: oauth` or `none`, `oauth_scopes`, or a
> required client): earlier versions never checked those.

### P3 (Minor): "up to 30 seconds" can be much longer behind slow servers

`probe.rs:53`, `docs/mcp.md:578-580`. Checks run one after another, by entry ID.
A settled entry is served until its turn comes, so here the wait is the time a
server at Sekisho's own address is in the tools. Each `auto` server ahead of it
that hangs costs up to 30 s a request, and each failed lookup 5 s.

Fix, one line, so that the entries already being served go first:

```rust
    let mut due = s.store.due_checks(OffsetDateTime::now_utc()).await?;
    // Served until checked, and only a lookup each: first.
    due.sort_by_key(|server| !server.spec.settles_sign_in());
    for server in due {
```

### P4 (Minor, for the ledger, not this commit): an `auto` server that has challenged is still served at Sekisho's own address

`flows.rs:119-131`, older than this change. For an `auto` entry with
`challenged`, `record_check` stores `oauth` whatever the check found, a refused
address included. D261 says a server at one of Sekisho's own addresses isn't
served; its "later checks don't turn it off" is about sign-in, not the address.
So the same server at the same address is now out with `sign_in: oauth` and in
with `auto`. `mcp.md:563-566` and `running.md:96-98` document it as it is.

It wasn't asked for, so leave it. With P1's `UNRESOLVED` the fix is small: keep
`oauth` for every answer except a refused address. Ledger item (f) below.

## The three known effects

| Effect | My view |
|---|---|
| A failed lookup takes a settled server out | **Disagree**: P1 |
| A settled server at a private address without `allow_private_network` leaves after the upgrade | Agree. D261 ("whose address isn't allowed"), plan 5 `:1180-1181` and `catalogs.md:42` already say that setting is needed; serving it was the fault. Tell the owner, since it stops servers that work today, and fix P2 |
| A new settled entry is in the tools until its first check | Agree. Holding it back would take every settled server out for a round at the upgrade and change Task 7's ruling, to close a window that used to have no end. P3 keeps it short |

## Out-of-scope items

- **(b) overlapping replicas:** the same. It now applies to more entries.
- **(c) one after another:** worse, but not enough to hold this commit. When DNS
  works, a settled entry costs one lookup a day. When it doesn't, each costs 5 s
  a round: 60 of them hold the loop for 5 minutes, and
  `start_mcp_upkeep` (`app.rs:404-424`) revokes retired tokens only after it. I
  would do (c) next, in its own commit, with the `JoinSet` and `PROBES_AT_ONCE`
  that `probe_tools_due` has.
- **(e) no admin view:** a little more needed, since more servers can be left
  out. The warning covers it until plan 7.

**A trigger instead of daily.** A new entry and a changed URL already are
triggers: both are due in the next round. Nothing tells Sekisho that a DNS
answer changed, so that part has to be a poll, and daily is sound. One trigger is
missing: changing a source's `allow_private_network` makes nothing due. Turning
it off leaves its servers in for up to a day, and turning it on leaves them out
for up to 30 minutes. That is older than this change; ledger item (g).

## Checked, and right

- **The request.** Settled from the start, and come back after a refusal: both
  are now checked daily. Nothing but P1 goes past it. `settles_sign_in` holds the
  same condition `check_due` had.
- **D261.** "At one of Sekisho's own addresses, isn't served" now holds for
  settled entries.
- **D278.** `sign_in` still decides how people sign in: a pass stores `Unknown`,
  and `headers_and_sign_in` (`servers.rs:131-144`) then uses the entry. Nothing
  is sent to the server by this check.
- **Plan 5, Task 7's ruling** (`progress.md:81`: the reserved header, a recorded
  `Unsupported`, the personal header, `none`, the OAuth markers, the check).
  Kept; `servers.rs` isn't touched.
- **A refusal counting over `challenged`** for a settled entry fits that ruling.
- **Back to `auto`.** `unknown` with no failure counted comes only from an
  address pass: `record_check` always counts one with `unknown`.
- **The end-to-end suites.** Their shared source helper sets
  `allow_private_network` (`crates/sekisho-e2e/src/lib.rs:1003`), so by reading
  no settled mock leaves.
- **Public docs** name no plan, task or decision number.

## ACH and Obot

ACH `9881c9c` (2026-12-30) and Obot `a6cb57cfc` (2026-12-30), read only.

- **Obot** checks at use, not on a timer. `ValidateRemoteMCPURL`
  (`pkg/mcp/manager.go:483-527`) refuses loopback, private and link-local
  addresses when a server is saved and when someone connects. Since `2e2d32b44`
  (2026-12-08) proxied calls skip that check, and the dialer checks the
  addresses it really connects to (`pkg/safehttp/client.go:257-320`). A failed
  lookup fails that one request and the next one tries again. In its controller
  (`pkg/controller/handlers/mcpserver/mcpserver.go:391-397`) a URL that fails the
  check, a failed lookup included, returns without changing what is stored.
- **ACH** leaves remote MCP servers to LiteLLM and keeps only their names. I
  found no check of their hosts or addresses in its code. Its one probe, at
  consent (`internal/platformapi/auth/oauth_probe.go`), reads a failed request
  as "other", not as "no access".
- **What it suggests.** Neither removes a server from everyone's tools because a
  lookup failed, which supports P1. Obot's check at the dialer is the better
  design for addresses, since it can't be out of date. Sekisho can't do that:
  agentgateway makes the connection. So a daily check, with plan 8's egress
  rules behind it, is the nearest it gets.

## Text for the private notes

No new decision number: it amends D261 and D278. By the brief, **the owner
decided** that a settled entry's address is checked, and daily. I can't see that
answer myself, so check it before writing "the owner". **Our call:** the retry
times after a refusal for these entries, what a failed lookup does, that a
refusal counts over a challenge, and that a new entry is served until its first
check.

The text assumes P1 is fixed. If it isn't, leave out each sentence marked † (and
the dagger), and say in D261 that a failed lookup counts as a refusal. Drop the
dagger in any case.

**Design, section 9.7, D261** (`2026-11-08-sekisho-release-1-design.md:1690-1695`).
Replace "That doesn't bring back a server already refused ... **(our call,
2026-12-31)**." with:

> Sekisho then doesn't ask the server, but checks its host and address soon
> after the entry is new or its URL changes, and daily **(the owner,
> 2026-12-31)**. One at an address that isn't allowed, or at Sekisho's own, is
> left out and checked again at the same 1, 5 and 30 minutes; the entry's setting
> counts once it passes. †A failed lookup changes nothing and is tried again at
> those times, since it says nothing about the address and agentgateway resolves
> the name itself. Until its first check a new entry is served, usually for under
> 30 seconds **(our calls, 2026-12-31)**.

**Design, section 14** (`:4823-4825`), a new item after "(the owner, 2026-12-31;
amends D261, section 9.7).":

> - An MCP server whose entry settles its sign-in has its host and address
>   checked daily too, so one at Sekisho's own address isn't served (the owner,
>   2026-12-31; amends D261 and D278, section 9.7). †A failed lookup doesn't take
>   it out (our call).

**Design, section 14** (`:5442-5446`). Replace "which counts for a server refused
for its host or address only once they pass a later check (2026-12-31; amends
D261, section 9.7)" with:

> which counts while the server's host and address aren't refused; they are
> checked daily (2026-12-31; amends D261, section 9.7)

**Plan 5** (`2026-12-01-plan-5-mcp-and-a2a.md:1173-1176`). Replace the
parenthesis "(Amended 2026-12-31: not while ... setting counts.)" with:

> (Amended 2026-12-31: not while a refusal of its host or address is stored,
> which Task 7's ruling puts first. Such an entry's host and address are checked
> when it is new or its URL changes, and daily, without asking the server; after
> a refusal, after 1, 5 and then every 30 minutes. Once they pass, the state
> becomes `Unknown` and the entry's setting counts. †A failed lookup keeps the
> state and is tried again at the same times.)

Plan 5's ledger needs no change: the ruling stands.

**Plan 6** (`2026-12-21-plan-6-audit-and-alerts.md:3254`), after "once they pass
(F1b, 2026-12-31).":

> Every entry that settles its sign-in now has its host and address checked
> daily as well (F1c, 2026-12-31). †For those a failed lookup changes nothing.

**Plan 6's ledger** (`progress.md`), a new last line; fill in the brackets:

> F1c (2026-12-31, the owner's request): open item (d) is fixed, also for an entry that came back. A settled entry's host and address are checked when it is new or its URL changes, and daily, and at the retry times after a refusal; the server is asked nothing. †A failed lookup keeps the state and is retried at the same times (our call). Reviews: request 0C/1I/3M, correctness [..], tests and docs [..]; the judge: [..] (f1c-review-{plan,correctness,tests-docs,judge}.md). Store, mcp and catalog [..] passed on Windows, [..] failed. Committed at the owner's yes as [..]. (b), (c) and (e) stay open; (c) matters more now, since with DNS down each settled entry costs 5 s a round and revoking retired tokens waits behind them: next, in its own commit. New: (f) an `auto` entry whose server has challenged a call stays served even at Sekisho's own address, against D261 (`record_check`; older); (g) changing a source's `allow_private_network` makes no check due, so its servers stay in for up to a day or out for up to 30 minutes (older).

**`.private/state-log.md`**, after the F1b entry:

> - **Follow-up F1c (2026-12-31, `[..]`):** an MCP server whose entry settles its
>   sign-in was never checked, so one at Sekisho's own address was served. Its
>   host and address are now checked when it is new or its URL changes, and daily
>   (the owner's rhythm), and after 1, 5 and then every 30 minutes when refused.
>   †A failed lookup changes nothing. Such a server at a private address leaves
>   after the upgrade if its source lacks `allow_private_network`. Three reviewers
>   and a judge: [..]. Two older gaps went to plan 6's ledger, (f) and (g).

**`CLAUDE.local.md:29`**. Replace "and F1b (one ruled out comes back once its
`sign_in` is set) as `bccfc87` (open items are in the ledger)" with:

> F1b (one ruled out comes back once its `sign_in` is set) as `bccfc87`, and F1c
> (one whose entry settles its sign-in has its address checked daily) as `[..]`
> (open items are in the ledger)

The plans index needs no change. Run the audit afterwards (rule 5).
