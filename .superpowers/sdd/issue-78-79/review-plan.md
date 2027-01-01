# Review of issues #78 and #79: requirements and decisions

Read only; nothing was built, run or reproduced. Findings come from reading the code, sqlx 0.9.1's source,
the local ACH and Obot clones, and PgBouncer's documentation and source.

**Result: 0 Critical, 0 Important, 7 Minor.** Both issues are met in full.

## Minor

### M1. The new pooler advice is wrong for PgBouncer with its default settings
`docs/running.md:250-252` says a pooler in session mode works, and that in transaction mode Sekisho runs but
hears of changes only every 30 s.

`Store::connect` sends `options=-c idle_in_transaction_session_timeout=60s -c lock_timeout=30s` as a startup
parameter (`crates/sekisho-store/src/lib.rs:119-122,168`; the listener copies it). PgBouncer refuses startup
parameters it doesn't track ("All other parameters will raise an error",
https://www.pgbouncer.org/config.html, and `set_startup_options` in its `src/client.c`).

Scenario: an admin follows the page and puts PgBouncer in session mode in front. `sekisho serve` can't connect:
"unsupported startup parameter in options". The usual way round, `ignore_startup_parameters = options`, makes it
start but silently drops the 60 s and 30 s limits that design section 9.1 relies on. The parameter is older than
this change; the promise that a pooler works is new.

Fix: recommend a direct connection only. Or add that PgBouncer needs the two settings in
`track_extra_parameters` or `ignore_startup_parameters` and, when ignored, set on the database role instead. Say
that none of this was tried.

### M2. "MCP and agent calls are still checked against that copy" is only partly true
`docs/running.md:243-248` and D397 (design, section 9.5, "The 30 s reload stays").

- An A2A call that names a task or a context reads the database (`admit_a2a_ids`,
  `crates/sekisho-store/src/mcp/agents.rs:413-424`) and is refused as unavailable, a 503, when it can't
  (`crates/sekisho-hooks/src/a2a.rs:181-184`). Only a call without IDs passes on the cache alone.
- An MCP server that people connect accounts to needs the token exchange, which reads the store.
- A caller missing from the cache is read from the database too (`user_or_load`).

Scenario: during an outage an admin reads that agent calls go on, and sees every follow-up in a conversation fail.
The owner also decides the open question (refuse when stale?) from D397's text, which overstates what is exposed.

Fix: in both places, say that calls needing nothing else from the database go on, such as MCP calls to servers
without personal sign-in and new agent conversations, and that the rest is refused.

### M3. A busy pool can keep reloads from ever running, and can raise the limit
`crates/sekisho-store/src/patience.rs:55-76`.

- **No reload.** A connection must come within 5 s; before, it had the pool's 30 s. The pool's queue is in order
  and each retry joins its end. If the wait stays between 5 and 30 s, every try fails, so revocations stop
  reaching MCP calls and running streams that the cache answers for. The research says "the retry covers it";
  that is true only for a short peak. Before this change such a reload was late but happened.
- **A raised limit.** The connection that was tried is dropped, and `work` asks the pool again
  (`auth_snapshot_within`, `save_gateway_config_within`, and each read of `build_snapshot`). Waiting there counts as
  slow work and doubles the limit, which the research's point 4 wanted to avoid, and D397 says the limit is for the
  work after the connection. A raised limit makes the next silent connection noticed later.

Unlikely: with waits that long, `extAuthz` already fails most model requests. I didn't reproduce it.

Fix: for the reload and the save, keep the connection that was tried and run the work on it. For the rest, either
accept it in D397 in one sentence, or fail only when nobody got a connection in those 5 s.

### M4. D397 doesn't give the reasons for where it differs
Rule 7, as changed here, asks to say where Sekisho differs from others or a standard, and why. Design section 9.5
gives ACH's, Obot's and River's numbers but not the why. Missing:

- #78 asked for a check every 10 to 15 s with a short limit; built is 5 s of silence with a 5 s limit. The reason
  (found sooner, fewer false alarms) is only in the research.
- No growing pause between tries, against the Google SRE and Amazon advice the research cites. The research calls
  that deliberate; the design doesn't mention it.
- Issue #29 asks for exactly that growing pause in the publisher and stays open, while D397 states 0.5 to 1.5 s for
  the publisher as settled. Whoever takes #29 will find a decision against it.

Fix: one sentence for each, and "#29 may change the publisher's pause".

### M5. What was left out is not in an issue
The owner's rule since 2027-01-01 is that open items are GitHub issues. `gh issue list` (15 to 83) has none for:
whether a stale replica should refuse (D397: "open for the owner"), limits on the startup load, a check that
notifications arrive, TCP keepalive, and measuring how long a whole auth snapshot takes at 3,000 environments (the
research asks for it, since the 5 s start rests on a guess). They are only in the research, the brief or D397.

Scenario: the owner's question is never asked, and the 5 s start is never checked against a large install.

Fix: draft them for the owner's yes, the stale-replica question first. #47 also lists "a failed publish is tried
again after a second" as untested: narrow or update it when #79 closes.

### M6. `Store::save_gateway_config` is now only used by tests
`crates/sekisho-store/src/gateway_config.rs:30`. The one production caller moved to `save_gateway_config_within`,
so a public function with a 5 minute limit stays that nothing in the product calls. A later caller could pick it
and hold the lock all replicas share for 5 minutes.

Fix: give `save_gateway_config` the `limit` parameter and drop the second function; the tests pass a limit.
(`auth_snapshot` is different: the startup load uses it.)

### M7. Notes to finish in the same commit
- `.private/state-log.md` has no entry. `CLAUDE.local.md` asks for one, and #73's commit had it.
- `CLAUDE.local.md` says ACH and Obot were last fetched 2026-11-15 at `f3e9348` and `7df51969c`. The clones are at
  `9881c9c` and `ad06e3400`, which this research used.

## Checked and found right

**#78**
- A quiet listener is checked, with a limit; on failure a new listener is made and every kind is reported. Detection
  within about 10 s, inside what the issue asks. The reconnect and its `LISTEN` are limited too.
- There are only two users of `listen()` in the product, the auth cache and the publisher, so "two per replica" and
  the `max_connections` note are right, and config changes are covered as well.
- The listener copies the pool's connection options, so section 9.1's "every database connection" limits still hold.
- The test asked for is there: a proxy that stops forwarding without closing, all kinds reported.

**#79**
- The reload, the publisher's reads and its save have limits; failures are retried after 0.5 to 1.5 s. Both tests the
  issue asks for exist, and one for a save that hangs.
- The growing limit (up to 5 min) differs from "a few seconds". It is justified, since a fixed one could keep a large
  install from ever reloading, and it is recorded in D397 and the docs.
- Rendering and validating are not limited; they wait on nothing. The reason is in the code.
- The server's limit is 1 s above the client's, not equal as in the research; the code says why.
- A reload while the listener can't connect at start is needed: before, that loop had no 30 s reload at all.

**Not more than needed.** The pool's two limited checks go beyond the issues' text, but follow from them: the first
keeps one dead connection from using up the reload's time, the second is needed because this change starts to cancel
queries (sqlx#4349; `return_to_pool` and `check_idle_conn` read, `Err` closes hard).

**Other decisions**
- PostgreSQL 18 (D350) has `transaction_timeout` (17 and later), and the docs require 18.
- The pool's size and limits (2026-11-14), the publisher's text in section 9.4 and the 30 s reload agree with D397.
- #61 isn't made worse: an abandoned save can't insert once its client is gone, and one already committed was ordered
  by the lock.
- D397 is marked "our call" in section 9.5, section 14's right list and `decisions.tsv`. The owner's open question isn't
  marked decided.

**Rule 7** says what the owner asked: always research the industry standard and the best approach, bug fixes included,
with primary sources. It keeps the old duties and agrees with the `writing-sekisho-plans` skill. The research followed
it. ACH's claims (own connection, no replay, 5 min refresh) and the kinm version in Obot's `go.mod` match the clones; I
didn't check River's or the cloud providers' numbers.

**Rules 1 to 3.** The public docs don't link private notes, and I saw no secret in the change.
