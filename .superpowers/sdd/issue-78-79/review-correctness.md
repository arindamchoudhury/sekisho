# Review: correctness (issues #78 and #79)

Read only: nothing was built or run. Every scenario below comes from reading the working tree and the source of
sqlx-core and sqlx-postgres 0.9.1, so none is reproduced. No Critical finding. Both issues' main cases are fixed.

## Important

### C1. The publisher's read meets one dead idle connection after another, and its limit grows for the wrong reason
`crates/sekisho-store/src/patience.rs:55-67`, `crates/sekisho-gateway/src/snapshot.rs:162` (`build_snapshot`),
`crates/sekisho-store/src/lib.rs:174-176`

`within` takes a connection, drops it, and then runs the work, which takes connections of its own. Two facts in sqlx
mean the work gets a different one:
- a dropped connection goes back in a spawned task, after the `after_release` ping and sqlx's own ping;
- the idle queue is first in, first out (`ArrayQueue`, `PoolInner::pop_idle`), so the next acquire takes the oldest idle
  connection, and a fresh one goes to the back.

`build_snapshot` makes at least five pool acquires one after the other, plus one per provider in use. When the database
host or a NAT drops everything at once, which is #78's own case, each acquire can meet another dead connection and pay
2 s and a reconnect.

Scenario: 19 idle connections, all silent, little other traffic. Try 1: the probe clears one, then about three more
in the 5 s limit, which runs out. Try 2 (10 s limit) clears about six. Try 3 (20 s limit) clears the rest. A provider,
model or environment change is published after roughly 40 s, not "about a second later", and the log blames a
slow database. The growth is the misclassification the 5 s connect limit was meant to prevent. Other traffic clears
dead connections too, so a busy replica recovers sooner. The auth reload is hit less: it makes one acquire (at most 2 s
inside its limit).

The research note says "One dead connection costs 2 s, not 2 s times the pool". That holds for one acquire, not for
work that makes several.

The same 2 s ping limit equals agentgateway's default 2 s limit for `extAuthz` (v1.8.1, `ext_authz.rs:554`, `:821`), so
each request that meets a dead idle connection is refused.

Fix, either:
- remember in the `Store` when a ping last ran out, and have `before_acquire` return an error at once for a connection
  whose `idle_for` says it was idle since before then. One dead connection then clears them all at the cost of a
  reconnect each; or
- give the work the connection that was just checked, and run `build_snapshot` on that one.

Also set the check before use to 1 s, so a hook can still answer inside the gateway's 2 s.

### C2. A reload loses its place in the pool's queue every 5 s, so a pool that stays busy starves it
`crates/sekisho-store/src/patience.rs:14`, `:55-64`

The pool's semaphore is fair: whoever waits longest is next. Before this change the reload waited up to sqlx's 30 s for a
connection. Now it gives up its place after 5 s, pauses 0.5 to 1.5 s, and joins the back. `CONNECT_LIMIT` never grows.

Scenario: a small pool, or one kept full by long exports, retention or slow queries, where the wait for a
connection stays between 5 and 30 s. The old reload got its turn each time. The new one is given up each time, for as long
as the load lasts, so a revoked key keeps working on that replica. That is the harm #79 is about.
When the wait is under 5 s, the reload still queues twice (probe, then work), and the second wait counts as
slow work and doubles the limit.

The research note accepts "a pool kept full for 5 s by real work also fails here; the retry covers it". The retry doesn't
cover it, because it starts again at the back of the queue. Confidence: high on the mechanism, medium on how often the wait
stays above 5 s; requests cancelled by the gateway after 2 s leave the queue and shorten it.

Fix: don't treat waiting for a place as an unreachable database. Simplest: give reload and publish a
connection of their own, like the listener. Otherwise let the connect limit grow when the pool is full (`size()` at its
maximum and `num_idle()` 0), and hand the checked connection to the work, so it queues once.

## Minor

### C3. A connection given up in the middle of a large write still keeps its pool place for about 15 minutes
`crates/sekisho-store/src/lib.rs:180-182`

When `after_release` returns an error, sqlx calls `close_hard()`, which has no limit. It runs `BufferedSocket::shutdown`,
and that flushes the write buffer first (`self.flush().await?`). If the query was given up while its bytes were still
being written, the buffer isn't empty and the socket takes no more, so the flush waits until TCP gives up, holding the
pool's permit. `pool.close()` waits for it too.

Scenario: saving the gateway config. The config is 10.8 to 20.4 MB at 3,000 environments
(`.private/research/gateway-config-shrink.md`), far more than a socket's send buffer. If the path dies during the
`insert`, the save is given up after 5 s, as intended, but the place stays taken. With `SEKISHO_DATABASE_MAX_CONNECTIONS=1`
the replica can't use the database until TCP gives up; with 20 it loses one place. The new test uses `select pg_sleep(600)`,
whose bytes are all sent, so it can't show this.

Fix: for the save, take a `PoolConnection`, call `close_on_drop()` on it and begin the transaction there: that path has a 5 s limit
(`CLOSE_ON_DROP_TIMEOUT`). At the least, correct the comment, which says the hook solves this.

### C4. Closing a returned connection after 2 s lets PostgreSQL run more backends than the pool's size
`crates/sekisho-store/src/lib.rs:180-182`

A healthy connection whose caller gave up in the middle of a slow query can't answer the ping until the query ends. It used
to keep its place until then, which kept the number of backends at the pool's size. Now the place is free after 2 s and a new
connection opens, while the old backend goes on: PostgreSQL doesn't notice a lost client during a query or a lock wait, since
`client_connection_check_interval` is off by default.

Scenario: the database is overloaded and a hook's query takes 20 s. The gateway cancels each request after 2 s, the
place is free 2 s later, and so each place starts a new query about every 4 s. A pool of 20 can have about 100 backends
running, which is PostgreSQL's default `max_connections`. Every replica, and the listeners' reconnects, can then be
refused, and the extra queries slow the database further.

Fix: nobody waits for the check after use, so give it its own, longer limit, such as 10 s. Also recommend
`client_connection_check_interval` on the server in `docs/running.md`.

### C5. Other changes can keep postponing the publisher's retry
`crates/sekisho-server/src/app.rs:697-701`

`sleep(retry_pause())` is made anew on every turn of the loop, and a change that doesn't alter the config takes `continue`.
After a failed publish, sign-ins, key changes and MCP connections that arrive less than about a second apart restart the pause each
time, until the 30 s timer fires. This was so before, but #79 is about exactly this, and the cache's loop was fixed for it.

Fix: as in `cache.rs:1116`, make the sleep once after each publish, pin it, and wait in an inner loop.

### C6. A reload already running isn't interrupted when the listener finds the connection dead
`crates/sekisho-store/src/patience.rs:20`, `:83`; `crates/sekisho-hooks/src/cache.rs:1113`

Idle backends answer a ping without touching the disk, so during a storage stall the probe passes, the queries hang and the
limit doubles: 5, 10, 20 and so on. If the host then disappears (a failover), the reload in flight waits out its whole limit, up
to 5 min, although the listener has reconnected within about 10 s and its reports are waiting in the channel. The extra delay is at
most about as long as the stall before it, so this is bounded; `docs/running.md` doesn't say so.

Fix: let the listener's reconnect end a running reload, or document the bound.

### C7. The listener's log hides why it can't connect
`crates/sekisho-store/src/notify.rs:128-141`

sqlx's pool retries "connection refused" and "too many clients" by itself until its 30 s `acquire_timeout`, so the 5 s limit always
comes first and the log says "PostgreSQL didn't answer within 5 s". Since each replica now needs two more connections, "too many
clients" is a likely first failure after an upgrade. It also makes `serve` stop at start, because `start_publisher` returns that error.

Fix: say "couldn't connect and subscribe within 5 s" for this step, and name the server's connection limit in the docs as a cause.

### C8. Each new limit leaves a prepared statement behind (trivial)
`crates/sekisho-store/src/patience.rs:97`, used at `keys.rs:568` and `gateway_config.rs:44`

The limit is part of the SQL text, and after work slower than 1.67 s it is a new number of milliseconds each time. Each text is
prepared and kept in the connection's statement cache (100 entries), pushing out useful ones. Fix: `.persistent(false)`.

## Checked and found right

- **Notifications around the ping.** `PgStream::recv` puts a notification it meets during a ping into the listener's buffer, and
  `try_recv` empties that buffer first. None is lost and the order is kept.
- **Giving up `try_recv`.** Reading is cancel-safe (`recv_unchecked` takes only whole messages), and with `eager_reconnect(false)` the
  error path has no await, so a timeout can't stop it halfway.
- **Reconnect.** A new listener subscribes before every kind is reported, so a change made between the two is either read by the reload
  or announced. A cancelled `LISTEN` is never reused (sqlx#4592).
- **Draining a burst.** `timeout(ZERO, next())` polls the stream first. The end of the stream stops the drain, and the next
  `next()` returns `None` again, so the loop ends. A change during a reload stays in the channel.
- **Cache retry loop.** The pause is pinned outside the inner loop, so other changes can't postpone it. A failed reload after a drained
  burst is retried. The 30 s ticker uses `Delay`, so a long reload causes no burst. While `listen()` fails at start, reloads go on.
- **A reload given up halfway** leaves `loaded` alone and never swaps in half a snapshot: `finish_reload` has no await.
- **Permits.** Dropping `acquire()` during a ping or a connect drops the guard, which lowers the size and releases the permit. An error from
  `before_acquire` closes hard and connects at once under the same permit.
- **sqlx's own second ping after `after_release`** has no limit, but only a connection that dies between the two pings meets it.
- **TLS.** Closing a silent TLS connection with nothing left to write doesn't wait for the peer in 0.9.1.
- **Pool of size 1.** The probe is dropped before the work starts, so there is no deadlock. The listener no longer takes a place.
- **Closing the pool** ends the forwarder and the stream, and no longer waits for the listener. In the reconnect loop it is noticed
  after at most one pause and one try (about 6.5 s).
- **The listener's leftover `UNLISTEN`** on a silent connection holds only its own one-connection pool, one per loss.
- **`transaction_timeout`.** It comes after `set transaction isolation level`, as it must, is local to the transaction, and starts when it is
  set, so PostgreSQL always ends it after the caller has given up. It also covers waiting for the advisory lock. The docs require PostgreSQL 18.
- **The advisory lock.** A save given up while waiting sends nothing more, so it can't write later. One given up at `commit` holds the lock until
  it ends, so a newer save from the same replica can't be overtaken; the next save finds the same config.
- **Migrations.** `set lock_timeout = 0` is followed by `reset`, on the same held connection, and the hooks don't run while it is held.
- **Session state.** No other caller relies on state kept on a pooled connection, so closing one early loses nothing.
- **Limits.** Growth, reset and bounds are as described, and an error from the work itself leaves the limit alone.
