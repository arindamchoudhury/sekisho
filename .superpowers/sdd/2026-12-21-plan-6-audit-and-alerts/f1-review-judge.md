# F1 code review: the judge

Tried on a copy in the scratchpad, never in the checkout. The checkout holds
no change of mine but this file.

**10 findings merged to 7: 0 Critical, 0 Important, 6 Minor upheld (4 now, 2
later), 1 dismissed. Approve once J1 to J3 are in; J4 goes with the notes.** The
code change itself is right and needs no edit.

## Upheld

### J1 (Minor, now): `docs/running.md:87-91` still says "up to a day" (P1, M1, T1)

True: turning the setting on makes no check due, so the server comes back at
its next retry, at most 30 minutes plus the 30-second round. P1 graded it
Important. By effect it is Minor: the reader only expects too long a wait. It
must still go in this commit, since the owner asked for docs.

Replace "and comes back up to a day after you turn the setting on." with:

> and comes back within about half an hour of your turning the setting on.

No test (text). "At its next daily check" stays: right for a working server.

### J2 (Minor, now): `docs/mcp.md:562-563` says every such server is left out (P2, T2)

True, and new for "unknown". Two exceptions, both in the code:
- a server with one personal header and an unknown answer stays in
  (`servers.rs:135-136` comes before the stored answer; `render/mcp.rs:72-77`);
- a server that challenged a real call is recorded as `oauth` whatever the
  check finds, and so is asked daily (`flows.rs:119-125`).

Replace "In the last two cases ... checked again daily." with:

> In the last two cases the server is left out of the tools, and checked again
> after 1, 5 and then every 30 minutes. A known answer is checked again daily.
> Two kinds of server stay in the tools: one that takes a header of each
> person's own, when the answer is unknown, and one whose refusal of a call
> turned sign-in on (below), whatever a later check finds. That one is checked
> daily.

No test (text).

### J3 (Minor, now): no test joins a failed lookup to the retry (T3)

True: nothing in `crates/sekisho-mcp/tests` or `e2e` mentions `Unsupported`; the
store test hands the state in. A failed lookup is the very case the owner
named, so these few lines belong here. T3's larger test (turning the setting
on) isn't needed. In `crates/sekisho-mcp/tests/refresh.rs`,
`checks_tell_open_servers_from_those_that_sign_in`:

```diff
@@ -208,6 +208,7 @@ async fn checks_tell_open_servers_from_those_that_sign_in() {
             ("open", "/mcp/open".into(), &auto),
             ("oauth", "/mcp/b/auth-oauth".into(), &auto),
             ("down", late.url("/mcp/down"), &auto),
+            ("lost", "http://no-such-host.invalid/mcp".into(), &auto),
             ("never", "/mcp/c/auth-oauth".into(), &closed),
             ("forced", "/mcp/forced".into(), &forced),
         ],
@@ -218,6 +219,15 @@ async fn checks_tell_open_servers_from_those_that_sign_in() {
     assert_eq!(sign_in(&w, "open").await, ServerSignIn::None);
     assert_eq!(sign_in(&w, "oauth").await, ServerSignIn::OAuth);
     assert_eq!(sign_in(&w, "down").await, ServerSignIn::Unknown);
+    // No such host: left out, but asked again after a minute, not a day.
+    assert!(matches!(
+        sign_in(&w, "lost").await,
+        ServerSignIn::Unsupported(_)
+    ));
+    let lost = w.key("lost").await.entry;
+    let soon = time::OffsetDateTime::now_utc() + time::Duration::seconds(90);
+    let due = w.store.due_checks(soon).await.unwrap();
+    assert!(due.iter().any(|s| s.entry == lost));
     assert_eq!(sign_in(&w, "never").await, ServerSignIn::None);
     assert_eq!(sign_in(&w, "forced").await, ServerSignIn::OAuth);
 
```

Run: passes with the change; with the old rule put back it fails at the last
assertion.

### J4 (Minor, now, in the notes' commit): the notes keep the old rule (P3)

True: plan 5 lines 1157-1159 and 1174, plan 6 lines 3248-3250, design D261. Text
below. No new decision number: it amends D261.

### J5 (Minor, later): overlapping replicas can use up the 1 and 5 minute waits (M2)

True: nothing claims a due server, and each `record_check` adds 1. Three
replicas whose checks overlap record 1, 5, 30 at once, so one short failure can
cost 30 minutes. One replica isn't affected, `Unknown` always had it, and it is
still far better than a day. **Don't use M2's fix** (write only if still due): if
one replica records a good answer (due in a day) and another then records a
failure, the server would be out for the whole day again. The right one, in
`flows.rs`, leaves an already counted failure alone:

```sql
failures = case when not $3 then 0
    when failures > 0 and next_check_at > $4 then failures
    else least(failures + 1, 3) end,
next_check_at = case when not $3 then $4::timestamptz + interval '1 day'
    when failures > 0 and next_check_at > $4 then next_check_at
    else $4::timestamptz + case when failures = 0 then interval '1 minute'
        when failures = 1 then interval '5 minutes'
        else interval '30 minutes' end end
```

Test: two failures recorded at the same `now` are due after 1 minute, not 5; a
good answer, then a failure at the same `now`, is due after 1 minute. The
present test records several failures at one time, so it must pass a moving
time instead. That is why it isn't for this commit. I didn't run this SQL.

### J6 (Minor, later): hosts whose lookup hangs hold up the round every 30 minutes (M3)

True by reading: `check_due` asks one after another, 5 s each
(`address.rs:12`). It takes about 100 dead names to matter, and `Unknown` servers
that hang already cost 30 s each. Fix when it is wanted: ask 8 at once, as
`probe_tools_due` does in the same file (`PROBES_AT_ONCE`). Test: several
servers that never answer take about one timeout, not the sum.

## Dismissed

- **M4, servers already out at the upgrade wait out their old day.** True, but
  once only, nothing is released, and no reader is misled. A migration for it
  isn't worth it. (Two reviewers rightly listed it apart.)

## The older fault: true

`check_due` (`probe.rs:28`) skips an entry that settles its sign-in, while
`servers.rs:131` puts a stored `Unsupported` before the entry's own setting, and
nothing deletes the row (`mcp_server_sign_in` has no delete). So the server
stays out until its URL changes or the entry is `auto` again. Shown by a test:
with this commit's code, a good server set to `sign_in: none` is still
`Unsupported` after a due check.

**Not the one-line fix** (ignore the stored state when the entry settles
sign-in). The order was chosen in plan 5 (ledger, Task 7's ruling), and it would
let in a server that was refused for its address or as Sekisho's own just because
its entry was edited. The smallest safe fix checks the address only, and lets
the server back when it passes:

`crates/sekisho-mcp/src/probe.rs`:

```diff
@@ -22,13 +22,27 @@ const SESSION: &str = "mcp-session-id";
 
 /// Checks every server that is due.
 pub async fn check_due(s: &McpState) -> Result<(), StoreError> {
+    let refused = s.store.refused_servers().await?;
     for server in s.store.due_checks(OffsetDateTime::now_utc()).await? {
-        // Only where the answer would be used.
         let spec = &server.spec;
-        if spec.sign_in != SignIn::Auto || spec.static_oauth || spec.oauth_scopes.is_some() {
+        let settled =
+            spec.sign_in != SignIn::Auto || spec.static_oauth || spec.oauth_scopes.is_some();
+        let state = if !settled {
+            check(s, &server).await
+        } else if refused.contains(&(server.entry, server.url.clone())) {
+            // The entry says how people sign in, but a refusal recorded before
+            // it did still keeps the server out, until its address passes.
+            match reachable(s, &server).await {
+                Ok(_) => ServerState::Unknown,
+                Err(why) => ServerState::Unsupported(why),
+            }
+        } else {
             continue;
+        };
+        if let ServerState::Unsupported(why) = &state {
+            tracing::warn!(server = %server.key.name, reason = %why,
+                "an MCP server can't be used and is left out of the tools");
         }
-        let state = check(s, &server).await;
         s.store
             .record_check(server.entry, &server.url, &state, OffsetDateTime::now_utc())
             .await?;
```

`crates/sekisho-store/src/mcp/flows.rs`:

```diff
@@ -1,6 +1,8 @@
 //! Sign-ins at servers waiting for their answer, and the servers to check
 //! (D261).
 
+use std::collections::HashSet;
+
 use sekisho_catalog::model::{EntrySpec, McpRuntime, McpServerSpec};
 use sekisho_core::keys::hash_secret;
 use sekisho_core::secret::Secret;
@@ -99,6 +101,17 @@ impl Store {
         Ok(servers)
     }
 
+    /// The servers whose last check found that they can't be used, by entry
+    /// and URL.
+    pub async fn refused_servers(&self) -> Result<HashSet<(Uuid, String)>> {
+        let refused: Vec<(Uuid, String)> = sqlx::query_as(
+            "select entry_id, url from mcp_server_sign_in where mode = 'unsupported'",
+        )
+        .fetch_all(&self.pool)
+        .await?;
+        Ok(refused.into_iter().collect())
+    }
+
     /// Records a check and when the next is due: after 1, 5 and then every
     /// 30 minutes while it can't be used (a failed DNS lookup may be over
     /// soon), else daily. A server that has challenged stays `oauth`.
```

`docs/mcp.md`, after "An entry's `sign_in: oauth` or `sign_in: none` settles it,
and so does a scope cap or a required pre-registered client.":

> A server already left out for its address stays out until a later check finds
> the address usable.

Test, in `refresh.rs` (fails without the fix, passes with it):

```diff
@@ -333,3 +343,34 @@ async fn a_server_that_refuses_only_listing_signs_in_and_a_challenge_stays() {
         .unwrap();
     assert_eq!(sign_in(&w, "open").await, ServerSignIn::OAuth);
 }
+
+#[tokio::test]
+async fn an_entry_that_settles_its_sign_in_comes_back_once_its_address_passes() {
+    let closed = |s: &mut McpServerSpec| s.sign_in = SignIn::None;
+    let forced = |s: &mut McpServerSpec| s.sign_in = SignIn::Oauth;
+    let w = world(
+        vec![
+            ("open", "/mcp/open".into(), &closed),
+            ("oauth", "/mcp/b/auth-oauth".into(), &forced),
+            ("lost", "http://no-such-host.invalid/mcp".into(), &closed),
+        ],
+        true,
+    )
+    .await;
+    // Refused while each was still `sign_in: auto`.
+    for name in ["open", "oauth", "lost"] {
+        let key = w.key(name).await;
+        let refused = ServerState::Unsupported("its host didn't resolve".into());
+        w.store
+            .record_server_state(key.entry, &key.url, &refused)
+            .await
+            .unwrap();
+    }
+    sekisho_mcp::probe::check_due(&w.state).await.unwrap();
+    assert_eq!(sign_in(&w, "open").await, ServerSignIn::None);
+    assert_eq!(sign_in(&w, "oauth").await, ServerSignIn::OAuth);
+    assert!(matches!(
+        sign_in(&w, "lost").await,
+        ServerSignIn::Unsupported(_)
+    ));
+}
```

Run on the copy with all of the above: `sekisho-mcp` passed whole before the
log line was added, and `--test refresh` 11/11 and `sekisho-store --test mcp`
27/27 with it; fmt and clippy clean.

**Recommendation: a commit of its own right after this one**, at the owner's yes.
It needs this change (else its retry is a day), but wasn't asked for.

**What guards an entry that settled its sign-in from the start?** Not Sekisho's
check: it is never asked. The gateway is given it unless its URL is a loopback
or unspecified address, or has a query, fragment or user name
(`render/mcp.rs`, `refusal`). Sekisho's own requests (tool probes, connection
checks, OAuth) do obey the address rules, but the gateway's calls don't.
- For a private address this is documented (`docs/running.md:90-92`) and left to
  plan 8's egress rules.
- For **Sekisho's own address** it contradicts plan 5 (lines 134-142 and
  1170-1171) and the design (D261: such a server "isn't served"). From
  reading, not run. Only someone who can write a catalog
  source and get the entry applied can do it.

That is a separate gap; the fix above neither opens nor closes it. Later: check
such entries for Sekisho's own address only, so that a DNS failure doesn't take
them out. Tell the owner, and put it in the ledger's open items.

## The other older point: an admin can't see why a server is missing

True. The reason is stored, but nothing logs it and no API returns it
(`api/connections.rs` lists only servers that sign people in), and asking for a
link says "this server needs no connection", though `docs/mcp.md:462` promises
the reason.
- **With the older fault's commit:** the `tracing::warn!` in the diff above, one
  line at each failed check.
- **Later, with plan 7's web UI:** the state and reason in an admin's view, and a
  true answer to a connect request for a server that is left out.

## Text for the private notes

Dated clauses; the times are the owner's choice.

**Design, D261** (`...release-1-design.md:1683`): after "tools, and again
daily." add:

> A server whose answer is unclear, whose host doesn't resolve or whose
> address isn't allowed is asked again after 1, 5 and then every 30 minutes
> **(decided, 2026-12-31)**, so a short DNS failure doesn't take its tools away
> for a day.

**Design, section 14**, in the owner's list, after the D395 item:

> - An MCP server that can't be used, a failed DNS lookup included, is checked
>   again after 1, 5 and then every 30 minutes, not a day later (the owner,
>   2026-12-31; amends D261, section 9.7).

**Plan 5, line 1159**, after "Servers are checked again daily.":

> (Amended 2026-12-31, the owner: an `Unsupported` server is tried again after
> 1, 5 and then every 30 minutes too. Only a known answer waits a day.)

**Plan 5, line 1174**, after "one that fails becomes `Unsupported`":

> (and is tried again as above, since 2026-12-31)

**Plan 6, line 3250**, after "is asked again only after a day.":

> Done 2026-12-31 (F1, the owner's times): it is asked again after 1, 5 and
> then every 30 minutes, as when the answer is unknown.

**Ledger**, one line: F1 built and reviewed, with J5, J6 and the own-address gap
as open items. `CLAUDE.local.md`: drop "after follow-up F1 (...)" once it is
committed. Then run the audit.

## Re-check (2026-12-31)

Read from the working tree; no tests run by me this time.

- **J1 resolved.** `docs/running.md:87-90` gives about half an hour, and no
  longer contradicts `docs/mcp.md`.
- **J2 resolved.** Both exceptions are stated and match the code. The new
  paragraph break before "Sekisho looks for servers to ask" is fine.
- **J3 resolved.** The test is the one I tried; the controller saw it fail with
  the old rule and pass with the new one.
- **J4 resolved.** Design D261 and section 14, plan 5 (both places) and plan 6
  say the new rule. No page or note still gives the day as today's rule, except
  `CLAUDE.local.md`'s "after follow-up F1 (...)", to drop once this is
  committed. The ledger lists the open items correctly.

`flows.rs` and the store test are as reviewed. **Approved for commit; no fix
needed.** Optional: rewrap `docs/running.md:90`, now a long line.
