# F1b review, reviewer 3: tests and docs

By reading only: I ran no cargo, so the diffs below are not compiled.

**0 Critical, 0 Important, 4 Minor.** The test proves the fix and the new
paragraph in `docs/mcp.md` is true. Nothing here blocks the commit.

## Findings

### T1 (Minor): the test refuses only for DNS, and doesn't check the retry

`crates/sekisho-mcp/tests/refresh.rs:349-376`. The brief says the change must
not let in a server refused *for its address*. The only server that stays out
in the test is `lost`, whose host doesn't resolve. Two plausible wrong versions
would pass:

- one that only asks whether the host resolves now, so a cloud metadata address
  or Sekisho's own is let in once the entry is edited;
- one that skips a server that is still refused (`Err(_) => continue`), so it is
  looked up every 30 seconds instead of after 1, 5 and 30 minutes, and never
  logged.

Today's code does neither (`reachable` covers all three cases, and
`record_check` runs for both results), so this guards against a later change.
Both new addresses are literals, so they need no DNS and nothing is sent.

```diff
-    let w = world(
+    let mut w = world(
         vec![
             ("open", "/mcp/open".into(), &closed),
             ("oauth", "/mcp/b/auth-oauth".into(), &forced),
             ("lost", "http://no-such-host.invalid/mcp".into(), &closed),
+            ("metadata", "http://169.254.169.254/mcp".into(), &closed),
+            ("own", "http://127.0.0.1:9/mcp".into(), &forced),
         ],
         true,
     )
     .await;
+    w.state.own = std::sync::Arc::new(sekisho_outbound::OwnAddresses {
+        urls: Vec::new(),
+        internal: vec![("127.0.0.1".into(), 9)],
+    });
     // Refused while each was still `sign_in: auto`.
-    for name in ["open", "oauth", "lost"] {
+    for name in ["open", "oauth", "lost", "metadata", "own"] {
@@
-    assert!(matches!(
-        sign_in(&w, "lost").await,
-        ServerSignIn::Unsupported(_)
-    ));
+    // Still refused: out, and asked again after a minute, not every round.
+    let now = time::OffsetDateTime::now_utc();
+    let at_once = w.store.due_checks(now).await.unwrap();
+    let soon = now + time::Duration::seconds(90);
+    let soon = w.store.due_checks(soon).await.unwrap();
+    for name in ["lost", "metadata", "own"] {
+        let found = sign_in(&w, name).await;
+        assert!(matches!(found, ServerSignIn::Unsupported(_)), "{name}");
+        let entry = w.key(name).await.entry;
+        assert!(!at_once.iter().any(|s| s.entry == entry), "{name}");
+        assert!(soon.iter().any(|s| s.entry == entry), "{name}");
+    }
```

### T2 (Minor): the new warning is false for a server that a real call turned to sign-in

`crates/sekisho-mcp/src/probe.rs:42-45`. For a `sign_in: auto` server whose
refusal of a call turned sign-in on, a failed lookup gives `Unsupported`, and
the warning says it "is left out of the tools". `record_check` then keeps it as
`oauth` (`flows.rs:125-136`, `challenged`), so it stays in, as
`docs/mcp.md:564-566` says. An operator would look for missing tools that aren't
missing. Fix, wording only:

```rust
            tracing::warn!(server = %server.key.name, reason = %why,
                "an MCP server failed its address check: unless a refused call \
                 turned its sign-in on, it is left out of the tools");
```

### D1 (Minor): the docs don't say where an admin sees why a server is out

`docs/mcp.md:568-570`. The paragraph says the server is out until its host and
address pass, but not how to learn which of the two failed. The log line this
change adds is the only place that says so. Add to the end of the paragraph:

> Each check that finds a server can't be used logs a warning with its name and
> the reason ([Logs](running.md#logs)).

### D2 (Minor, older): `docs/gateway.md:278-280` lists the wrong reasons

It says "ones Sekisho hasn't checked yet or can't sign in to, are left out". A
server with `sign_in: none` that is refused for its address is neither. The
sentence was already incomplete, but this change is about exactly that server.
Replace with:

> Quarantined servers, and ones Sekisho hasn't checked yet, can't use or can't
> sign in to ([why](mcp.md#how-sekisho-knows-a-server-signs-people-in)), are left
> out, as are ones whose URL names the gateway's own computer.

## Checked and fine

**The test**
- It fails if the stored refusal is ignored for settled entries, or cleared
  without a check: `lost` would be `None`.
- It fails if settled entries are never checked again: `open` and `oauth` would
  stay `Unsupported`. That is the old code.
- No timing: `record_server_state` leaves `next_check_at` null
  (`0017_mcp_connections.sql:11`), so all are due at once whatever the clocks say.
- Network: `open` and `oauth` are on loopback. `lost` needs a resolver that
  doesn't answer `.invalid`; a slow one ends at the lookup timeout with the same
  result. A network that answers every unknown name would fail it, as it would
  the older test at `refresh.rs:211`.
- The wait times themselves (1, 5, 30, 30 minutes) are covered in
  `sekisho-store/tests/mcp.rs:1138`.
- Scope caps and required clients aren't in the test. They share the one
  `settled` condition, so I don't ask for them.

**The docs**
- The new paragraph matches the code: only the host and address are checked, at
  the 1, 5 and 30 minute times, and the server is back when they pass. It names
  no plan, task or decision.
- `running.md:87-97`: still true. Its "two kinds stay" is about servers that
  were working at the upgrade, and its half hour now holds for settled entries too.
- `running.md` Logs: the new line fits what `warn` is said to hold, and holds no
  secret (entry name, and a reason that names at most an address).
- `catalogs.md` (`sign_in`), `environments-and-keys.md`, `audit.md`, `cli.md`,
  `agents.md` and the README say nothing this change makes wrong.

**The known open items:** none gets worse in tests or docs. For (e), the log line
is a small gain once D1 tells people about it.
