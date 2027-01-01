# Review: tests and docs (issues #78 and #79, uncommitted on 1218057)

Read only: nothing was built or run. Where a finding rests on reasoning that
a run should confirm, it says so.

**Result: no Critical, 3 Important, 11 Minor.** The code's tests are mostly
sound; the new documentation section has two claims that the code contradicts.

## Important

### I1. During an outage the client gets the gateway's 403, mostly not Sekisho's 503

`docs/running.md:243-247`, and the same claim in D397 (design, section 9.5,
"new model requests are refused with a 503 anyway").

- The budget check takes a connection from the pool (`exhausted_budget`,
  `crates/sekisho-hooks/src/authz.rs:1183`). sqlx retries a refused connection,
  and waits on a silent one, until its `acquire_timeout`: 30 s, which Sekisho
  doesn't change (`sqlx-core` `pool/inner.rs` `connect`, `pool/options.rs:160`).
- agentgateway gives the hook 2 s (`ext_authz.rs:818-821` in our fork at
  `3bb4f713`). Then `failureMode: deny` answers `ExternalAuthorizationFailed(None)`,
  which is **403** "authorization failed" (`proxy/mod.rs:586`).

Scenario: PostgreSQL stops. Coding tools show a 403 without an `error` code,
which looks like a revoked key, while the operator looks for the documented 503.
The 503 comes only when connecting fails at once in another way, such as
"too many connections".

With `SEKISHO_HOOKS_FAIL_OPEN=authz` that timeout also lets the request
through, which the section doesn't say either.

Fix, either: say "agentgateway refuses model requests (usually a 403, since
Sekisho can't answer in time)" in both places; or limit the budget check to
about 1.5 s so the 503 is true. The second is better for users and could be
an issue of its own; the text must be right now. No test covers this.

### I2. "MCP and agent calls … are still checked against that copy" is largely untrue

`docs/running.md:245-248`, and D397 ("That matters for MCP and A2A calls").

- **Agent (A2A) calls:** the guard records the task and context IDs an answer
  names before releasing it, and ends the answer when the store can't be
  written (`a2a_guard.rs:9-14`, `remember_a2a_ids`). Nearly every A2A answer
  names one. A request that names a task or context is refused
  (`hooks/src/a2a.rs:172-184`), and so is one to an agent that is told who
  calls once the signing key kept for 30 s is gone.
- **MCP servers people sign in to:** the token exchange reads the session or
  key, the person and the environment from the database for each exchange
  (`sekisho-mcp/src/exchange.rs`, `may_still_call`), so no token, no call.

What still works from the copy: MCP servers that need no sign-in of a person,
running streams, and an agent call as far as reaching the agent. Scenario: an
operator reads that agent calls go on during an outage and plans on it; or
judges the exposure of a revoked key wrongly.

Fix: "MCP servers that need no sign-in, and streams already running, still
work and are checked against that copy. Servers people sign in to, and most
agent calls, need the database and fail." Correct D397 too, since the owner's
open question (refuse when stale?) rests on it.

### I3. `a_reload_slower_than_its_first_limit_still_succeeds` doesn't prove that the reload was slow

`crates/sekisho-hooks/tests/cache.rs:309-335`.

It waits only for the suspension, within 20 s. Nothing checks that the first
limit ran out. The view's `pg_sleep(6)` runs only if PostgreSQL's plan reaches
that part. The snapshot's query joins the view to `agents`
(`store/src/agents.rs:607`), and this test makes no agent, so that table is
empty. With a merge join, or a hash join with `agents` outside, PostgreSQL
stops at the empty side and never sleeps. The reload then takes milliseconds
and the test passes whatever the limits do, a fixed 5 s one included. Which
plan is used depends on estimates for tables never analysed; I couldn't run
`EXPLAIN` to see.

This test also passes on the old code, which had no limit, so "the new tests
failed on the old code" says nothing for it.

Fix: note the time before `suspend_and_notify` and assert at the end that at
least 11 s passed (5 s given up, then 6 s). Better, also make the sleep
certain: put it where no plan can skip it, for example a `materialized` CTE or
a set-returning function on a table with a row, or create one agent.

## Minor

### M1. The session-mode pooler advice fails with PgBouncer's defaults

`docs/running.md:250-252`. Sekisho sends `options` (`idle_in_transaction_session_timeout`,
`lock_timeout`, `store/src/lib.rs:119`) and sqlx adds `extra_float_digits`.
PgBouncer refuses startup parameters it doesn't track ("unsupported startup
parameter") unless `ignore_startup_parameters` lists them; its documentation
gives exactly `options,extra_float_digits` as the example. So following the
docs, `serve` can't connect, in session mode as in transaction mode. With the
setting, PgBouncer drops those two limits silently.
The pooler sentence is new and was never tried. Fix: recommend only a direct
connection, or name the setting and what it costs (`idle_in_transaction…` and
`lock_timeout` must then be set on the role or database).
Close to Important: it is an instruction that doesn't work, but it fails at
once with a clear error.

### M2. `a_reload_that_hangs_is_given_up_and_tried_again` has under a second of room

`crates/sekisho-hooks/tests/cache.rs:303-307`. Counted from the notification:
5.0 s limit, up to 1.5 s pause, 2 s for the one dead idle connection in the
pool, then two connects and a whole snapshot: about 8.7 s at the worst pause on
a quiet machine. The deadline is at about 9.5 s. On a loaded runner it can
fail now and then.
The short deadline buys little: without a limit the refresh task hangs inside
the reload and never reads the listener's report, so nothing else can rescue
it. Only "given up, but not retried" could be rescued by the listener (at about
11 s), and `a_failed_reload_is_tried_again_soon` covers that. Fix: 20 s, and
change the comment.

### M3. Two tests sleep for a fixed time and hope the work is where they want it

`hooks/tests/cache.rs:299` (500 ms) and `server/tests/publisher.rs:30` (1 s) assume the
reload or save is already waiting on the lock. On a slow machine it may still
be elsewhere. The tests then pass for a weaker reason; the publisher one would
no longer prove the server-side `transaction_timeout`, its main point (the
abandoned save holds the shared advisory lock). Fix: poll `pg_locks` for a
waiter (`not granted`, this database, by name) before `stall()`.

### M4. No test for a reconnect or connect that hangs

`LISTEN_LIMIT` around connecting (`notify.rs:141`) and `CONNECT_LIMIT`
(`patience.rs`) have none. `Proxy::stall` lets new connections through, so the
"database host disappeared" case, where new connections hang too, is never
exercised. Removing `limited(...)` from `subscribe` would leave every test
green, and bring #78 back in another form. Fix: a proxy mode that accepts and
never answers new connections; the listener must recover once it is turned off.

### M5. No test that an outage leaves the work's limit alone

D397 and `patience.rs:11` rest on this ("It never grows: an outage says
nothing about how long the work takes"), and the research lists it as test 5.
A change that called `ran_out` there would pass everything. Fix: a unit-level
test of `within` on a store whose proxy is down, then assert `limit == LEAST`.

### M6. No test that the cache reloads while it can't listen

`refresh` in `cache.rs` now reloads in its first loop when `listen()` fails.
Nothing covers it, nor a hung read in the publisher (only the save).

### M7. Two test comments claim more than the tests do

`store/tests/pool.rs`: "The check of a quiet connection takes no notification
away" (`a_quiet_change_listener_stays_connected`) sends its notification after
the wait, not during a ping; "also when the listener's went silent"
(`the_change_listener_takes_none_of_the_pools_connections`) never makes the
listener silent. Test them (notify every ~100 ms across a few pings and count;
stall through the proxy) or shorten the comments.

### M8. An older test's text is now false, and the new one repeats it

`store/tests/providers_models.rs:668-683`: "close() waits for every connection,
including the listener's" and "the listener gives its connection back". The
listener's connection is no longer the pool's. The new
`closing_the_pool_ends_the_change_listener` tests the same thing and a bit more.
Keep one. Also, `store/tests/audit.rs:624` still has a second `Proxy` the
testkit's could replace (optional).

### M9. The caveat is on one page only

`docs/environments-and-keys.md:442` links to the new section; the page the
others point to for this, `docs/gateway.md:413-418` ("While a request runs"),
doesn't, nor do `people-and-sign-in.md:179` (a session that ends, the
offboarding case), `mcp.md:170` and `a2a-agents.md:350`. Fix: one sentence with
the link in `gateway.md` and one in `people-and-sign-in.md`.

### M10. A dead idle connection still costs a refused model request

Outside my angle, noted for the judge. `PING_LIMIT` is 2 s
(`store/src/lib.rs:126`), the same as the gateway's limit for the hook (I1).
After a NAT forgets the pool's idle connections, each request that draws one
waits 2 s and is refused with a 403 by the gateway before the new connection is
open. Better than the 30 s before, but 1 s would let the request succeed. The
comment and D397 could then say why.

### M11. Small wording

- `.claude/CLAUDE.md` rule 7: the second bullet still says "fetch the latest
  of ACH and Obot **first**", after a bullet that now comes before it. Drop
  "first" or say "before reading them".
- `store/src/notify.rs:100`: "noticed within [`QUIET`] and [`LISTEN_LIMIT`]":
  say "within the two together (10 s)".
- `docs/running.md:234`: "A connection that drops" means the one it hears of
  changes on; connections for queries are checked when next used. Say which.
- `.private/state-log.md` has no entry for this work yet, which
  `CLAUDE.local.md` asks for.

## Checked and right

**Tests**
- `the_change_listener_notices_a_connection_that_went_silent`: 11.5 s at most
  against a 20 s limit. Nothing else reports every kind, so it can't pass by
  accident.
- `the_change_listener_waits_between_tries_to_reconnect` with the new random
  pause: more than 5 tries in 2.5 s would need every pause at its very
  shortest, so still stable.
- `a_quiet_change_listener_stays_connected`: a false alarm at the first ping
  would show at 11.5 s at the latest, inside its 13 s.
- `a_failed_reload_is_tried_again_soon` checks that the reload did fail first;
  the 30 s reload can't rescue it.
- `a_save_that_hangs_is_given_up_and_tried_again`: fails without the client's
  limit, and without `transaction_timeout` (the advisory lock would be held for
  the 60 s idle limit, past its 20 s), given M3.
- `queries_given_up_…`, `a_silent_idle_connection_…` and
  `closing_the_pool_…`: right reason, 3 s or more of room.
- The proxy: a stalled connection stays open on both sides, new ones work, and
  its tasks end with it.

**docs/running.md, claim by claim**

| Claim | Against the code |
|---|---|
| Two more connections per replica | Right: `listen()` is called in the auth cache and the publisher only |
| Noticed within about 10 s, reconnects, reloads everything | Right: 5 s quiet and 5 s limit; every kind is reported |
| A reload is given up and retried about a second later | Right: 0.5 to 1.5 s |
| The limit starts at 5 s and grows | Right: doubles, at most 5 min |
| Publishing works the same way | Right for its reads and its save |
| Logs `the auth cache keeps its previous data` at each try | Right: `reload` in `cache.rs` |
| 503 for model requests | **Wrong in most outages (I1)** |
| MCP and agent calls go on against the copy | **Largely wrong (I2)** |
| Running streams are checked against the copy | Right |
| Session-mode pooler | **Refused by PgBouncer's defaults (M1)** |
| Transaction mode: only the 30 s reload | Right once connected |

- `running.md:14` quotes the old log line; it describes an older replica, which
  still logs that, so it stays.
- Design 9.4 and 9.5: the numbers match the code apart from I1 and I2. ACH's
  commit `9881c9ca` exists, and its listener has no ping, a connection of its
  own and the 5-minute refresh described.
- `decisions.tsv` D397, the "D1–D397" line and the
  `Patience` comments match the code. `transaction_timeout` needs PostgreSQL 17
  or later; 18 is required.
- Rule 7 in `.claude/CLAUDE.md` says what the owner asked for (M11 aside); the
  skill that refers to "rule 7" still fits.
