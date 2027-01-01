# Judge: reviews of issues #78 and #79

Read only. Checked against the working tree, sqlx-core and sqlx-postgres 0.9.1, and agentgateway `3bb4f713`.
Nothing was run, so every timing is read from the code. 0 Critical. "Now" = fix in this change.

## Verdicts

| Finding | Verdict | Cause | When |
|---|---|---|---|
| C1 | UPHELD, lowered to Minor | older; improved by this change | now, with C2 |
| C2 + plan-M3 | UPHELD, Important | caused by this change | now |
| C3 | UPHELD, Minor | older; the code comment claims it is solved | now, with C2 |
| C4 | UPHELD, Minor | caused by this change | now |
| C5 | UPHELD, Minor | older | now |
| C6 | UPHELD, Minor | caused by the growing limit | now, text only |
| C7 | UPHELD, Minor | caused by this change | now |
| C8 | UPHELD, trivial | caused by this change | now |
| I1 | UPHELD, Important; its "too many connections" example is wrong | older behaviour, new false text | text now; limit separate |
| I2 + plan-M2 | UPHELD, Important; plan-M2's "a 503" is wrong, the client gets a 403 | new false text | now |
| I3 | UPHELD, lowered to Minor | new test | now |
| tests-M1 + plan-M1 | UPHELD, Minor | new text; the parameter is older | now |
| tests-M2, M3 | UPHELD, Minor | new tests | now |
| tests-M4, M5, M6 | UPHELD, Minor | new code without a test | M4 and M5 now; M6 may go to #47 |
| tests-M7, M8, M9, M11 | UPHELD, Minor | this change | now (the second `Proxy` in audit.rs is optional) |
| tests-M10 | UPHELD, Minor | older | now, one constant |
| plan-M4, M5, M6, M7 | UPHELD, Minor | this change | now; M5's issues need the owner's yes |

Nothing was rejected whole.

## Evidence

- **C1.** `release` pushes to the back of an `ArrayQueue`, `pop_idle` takes the front, and a dropped connection returns in a
  spawned task. `build_snapshot` has at least six acquires, each up to 2 s on a dead connection. Before this change each could
  wait 30 s on sqlx's unlimited ping. It needs many idle dead connections and little traffic, and it ends by itself: Minor.
- **C2.** The semaphore is fair, and `within` gives up its place after 5 s, where sqlx waited 30 s. The second acquire runs inside the work's limit, so waiting
  there doubles it. A regression on the path #79 is about.
- **C3.** `BufferedSocket::shutdown` flushes first, and `close_hard` has no limit. Only the save writes enough to matter.
- **C4.** The old ping on return had no limit, so a place stayed taken until the query ended. Now it is free after 2 s and the backend runs on.
- **C5.** `sleep(retry_pause())` is made again after each `continue`; the old code did the same.
- **C7, I1.** sqlx's `connect` retries `ConnectionRefused`, 53300 (too many connections) and 57P03 (starting up, shutting down) until 30 s.
- **I3.** The sleeping subquery is volatile, so it stays in the plan, but a join whose first side is the empty `agents` never
  runs it. Whether that plan is chosen needs `EXPLAIN`. `Patience`'s growth has a unit test: Minor.
- **PgBouncer.** Its config.md: startup parameters it can't track raise an error unless `ignore_startup_parameters` lists
  them. plan-M1's other way, `track_extra_parameters`, doesn't work: PostgreSQL doesn't report these two to clients.

## One fix for C1, C2, C3 and plan-M3

| Candidate | Connections | Code | Fixes | Risk |
|---|---|---|---|---|
| (a) work on the checked connection | 0 | about seven store reads need a connection argument | C1, double queueing | C2 stays: still behind requests |
| (b) connections of their own | +2 per replica | about 30 lines, store methods unchanged | C1, C2, M3; C3 if replaced after a failure | four outside the pool, to document |
| (c) growing connect limit | 0 | a few lines | C2 in part | an outage grows it too, so recovery is slower; C1 stays |
| (d) reject all idle since before a failed check | 0 | about 10 lines | C1, and helps requests | one slow ping makes the whole pool reconnect; C2 stays |

**Pick (b), with one connection for the cache's reload and one for the publisher** (its read and its save share it), not one
shared pool: a slow publish must not hold up a revocation. Each is a `Store` clone whose pool is
`max_connections(1)`, lazy, with the same connect options and checks, as the listener already does. `within` passes that handle to the work.

- **Replace the pool after a try that failed or ran out.** Otherwise C3 would block the only place until TCP gives up.
- Both loops must still stop when the main pool closes: a clone's own pool doesn't close with it.
- Document four connections per replica outside the pool, not two.

## When a replica can't reach its database at all

"Can't reach" = refused, silent, full or starting. A failure sqlx doesn't retry, such as a DNS error or a wrong
password, returns at once, and then Sekisho's own 503 does arrive.

| Traffic | What happens |
|---|---|
| New model request | The budget read waits up to 30 s; the gateway gives up after 2 s and answers its own **403**, without Sekisho's error code. With `SEKISHO_HOOKS_FAIL_OPEN=authz` it goes on without a budget check |
| MCP tool call, server without personal sign-in | Works, checked against the copy |
| MCP tool call, server with personal sign-in | Fails: the token exchange reads the database; the gateway waits 10 s |
| MCP `initialize` | Works without the servers people sign in to. If a server the caller can use has `keep_instructions`, 403 after 2 s |
| MCP `tools/list` | Sekisho's own server reads the database, so the list should take about 30 s, then come without it and the personal servers |
| A2A call that names a task or context | 403 after 2 s |
| A2A call to an agent told who calls | 403 after 2 s, once the signing key kept for 30 s is gone |
| Other A2A call | **Reaches the agent**, which does the work; the answer ends at the first task or context ID, after up to 30 s |
| Running model and MCP streams | Go on, checked against the copy. Spend is tried three times, then lost (logged as an error) |
| Running A2A stream | Ends at the next event that names an ID |
| A person the cache doesn't have yet | 403 after 2 s on every route |

How long a revoked credential can go on there: a session's access token until it expires (1 h by default; refreshing needs
the database), an environment key until its own expiry, or for ever if it has none.

**For the owner:** the exposure is MCP calls to servers without personal sign-in, running model and MCP streams, and the sending half of new A2A calls.

## Other fixes, now

- **C4, tests-M10:** two limits: 1 s before use, so a request can still succeed inside the gateway's 2 s; 10 s after use, where nobody waits.
- **C5:** make the sleep once after each publish and wait in an inner loop, as `cache.rs` does.
- **C6:** say in D397 and `running.md` that a raised limit (at most 5 min) can delay noticing a dead connection.
- **C7:** "couldn't connect and subscribe within 5 s", and name `max_connections` in the docs.
- **C8:** `.persistent(false)`.
- **PgBouncer:** recommend a direct connection only.
- **I3:** create an agent, and assert that at least 11 s passed.
- **tests-M2:** a 20 s limit. **tests-M3:** poll `pg_locks` for the waiter.
- **plan-M6:** one `save_gateway_config` that takes the limit.

## Separate work (issues, at the owner's yes)

- Whether a stale replica should refuse.
- A limit of about 1.5 s on the hooks' database reads, so clients get the 503.
- Candidate (d) for requests: each dead idle connection still slows one.
- plan-M5's list: startup limits, TCP keepalive, a check that notifications arrive, measuring a snapshot at 3,000 environments.

## Re-check

Of the fix round, on the working tree, 2027-01-01. By reading only: I ran no test and saw no test result.

**Approved.** No Critical or Important finding is left. Three new Minor ones, below.

### The upheld findings

| Finding | Now |
|---|---|
| C1, C2, plan-M3 | Fixed: `OwnConnection` for the reload and for the publisher |
| C3 | Fixed: after any failure the next try gets a new pool, so a hanging flush can't hold it up |
| C4, tests-M10 | Fixed: 1 s before use, 10 s after |
| C5 | Fixed: inner loop, one pinned sleep |
| C6, C7, C8 | Fixed |
| I1, I2, plan-M2, tests-M9 | Fixed in D397 and the docs, but see R2 |
| I3 | Fixed: an agent is created, and the reload must take at least 11 s |
| tests-M1, plan-M1 | Fixed: a direct connection only |
| tests-M2, M3, M4, M5, M7, M11 | Fixed |
| tests-M8 | Fixed: the duplicate is gone; `closing_the_pool_ends_the_change_listener` in `tests/pool.rs` proves the same |
| plan-M4, M6, M7 | Fixed |
| tests-M6, plan-M5 | Left for issues, as agreed. The drafts match the code, except that two claims weren't checked: "no TCP keepalive", and that tools don't retry a 403. The state log says one test is missing, the #47 draft names three |

### Trying to break `OwnConnection`

- **Two connections at once:** no. `auth_snapshot_within` and `save_gateway_config` each do everything on one transaction.
  `build_snapshot`'s reads (`list_providers`, `list_models`, `list_environments`, `env_servers`, `env_agents`,
  `agent_credentials`, `provider_with_credential`) run one after the other, and each uses one connection: the helpers take
  the connection they are given. The type's comment states the rule. Nothing enforces it: a later read that breaks it
  would run out of time on every try.
- **Leaks:** a replaced pool lives until its connection's return task ends (10 s, or until TCP gives up if a flush hangs), then closes.
- **Closing:** `do_until` cancels the work and gives `None` at once on a closed pool. Both loops then end, since the
  change stream ends. At most one misleading "reloading again" line is logged at shutdown.
- **Cancelled work:** the transaction's rollback is queued, and the whole pool is replaced anyway.
- **Silence between the probe and the work:** the limit runs out once and doubles, then a new pool is used.

### New findings

- **R1, Minor** (`crates/sekisho-store/src/lib.rs`, `with_own_pool`; `docs/running.md:182`). The own pool keeps sqlx's
  defaults: an idle connection is closed after 10 min, any after 30 min. So after a quiet spell the next reload must open
  a new one. Scenario: another application fills PostgreSQL's `max_connections`; a key is revoked; the listener hears it, but the
  reload can't connect, so this replica takes the key until there is room, although its requests still have
  connections. It is logged at each try. Fix: `.max_lifetime(None).idle_timeout(None)`, as the listener has, and name the reload
  in the docs row. A failed try still needs room.
- **R2, Minor** (`docs/running.md:253`, and D397). "Calls to MCP servers nobody signs in to go on" is true of a tool
  already running. One just starting may not get there: if a server it can use has `keep_instructions`, `initialize` is
  refused after 2 s, and `tools/list` should take about 30 s. Fix: one sentence under the table.
- **R3, Minor, can be accepted** (`crates/sekisho-gateway/src/snapshot.rs`). The snapshot's reads have no
  `transaction_timeout`. When one is given up, PostgreSQL may go on with the query while the next try opens another
  connection, so a replica is briefly over "up to four more". Fix: say "about four", or leave it.

### Tests

They prove what they say. The busy-pool test holds the only shared connection, so it fails without an own one. The publisher
test waits for the blocked save itself (`pg_locks`), and its 20 s is below the 60 s idle limit, so only
`transaction_timeout` can end it. The reconnect test's 30 s is shorter than the roughly 40 s it would take without the limit.
Not tested: a reload when PostgreSQL has no room (R1).
