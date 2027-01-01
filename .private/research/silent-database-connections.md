# Silent database connections and late revocations (research, 2027-01-01)

Questions: how should Sekisho notice that its listening connection is dead
(#78), and how should a failed or hung reload, or publish, be limited and
retried (#79)? Done by an Opus subagent at high effort. Sekisho was read at
`1218057`, ACH at `9881c9c` (2026-12-30), Obot at `ad06e3400` (2026-12-31)
with its storage library kinm at `2231aa14b6a7`, sqlx at 0.9.1. All links
were read on 2027-01-01. **Nothing was run or reproduced**: every claim about
Sekisho's or sqlx's behaviour comes from reading the source. Conclusions of
ours that no source states are marked *(inference)*.

## Short answer

The candidate design is right in outline. Obot's library and River do the
same for the listener. Five changes:

1. **Limit the check sqlx makes when a connection goes back to the pool.**
   Cancelling a query with a timeout, which the design introduces, is the
   trigger of an open sqlx bug (#4349): the connection's pool slot stays taken
   until the operating system gives up, about 15 minutes on Linux. An
   `after_release` ping limited to 2 s closes nearly all of it.
2. **Limit the listener's connect and `LISTEN` too** (5 s). The candidate
   limits only the ping, so a reconnect could hang instead.
3. **Ping after 5 s of silence with a 5 s limit**, rather than 10 s and 2 s:
   found sooner (10 s, not 12 s), and fewer false alarms on a busy database.
4. **Let the reload's limit grow only when the queries were slow**, not when
   no connection could be had. Getting one has its own fixed 5 s.
5. **Tell PostgreSQL the limit as well** (`set local transaction_timeout`), so
   an abandoned transaction ends there and releases its locks.

What a replica should do when it can't refresh at all is a separate question
for the owner (section 5).

## The design, element by element

| # | Element | Verdict | Numbers | Why |
|---|---|---|---|---|
| 1 | Listener on its own connection, outside the pool | **Keep** | 2 per replica (cache, publisher) | ACH and Obot both do it. A hung `UNLISTEN` can then hold no pool slot. |
| 2 | Limit on connect and `LISTEN` | **Add** | 5 s for both together | Linux gives up on a connect only after about 131 s. River uses 10 s. |
| 3 | Ping a quiet listener | **Keep, other numbers** | after 5 s, limit 5 s | See "The ping's numbers". 10 s and 2 s would also work. |
| 4 | Reconnect, then report every kind | **Keep** | first try at once | PostgreSQL's own rule: listen first, then read the state. |
| 5 | 1 s between reconnects | **Keep, add jitter** | random 0.5–1.5 s | Backoff isn't needed for a few replicas *(inference)*. |
| 6 | Limited ping in `before_acquire` in place of sqlx's | **Keep** | 2 s | Needed for #79: otherwise one dead idle connection takes the whole acquire limit. |
| 7 | Limited ping in `after_release` | **Add** | 2 s, then close hard | sqlx #4349. |
| 8 | Reload limit: 5 s, doubling, then max(5 s, 3x), at most 5 min | **Change** | 5 s fixed to get a connection; the adaptive limit for the queries only | See "Why two limits". |
| 9 | The same limit on the server | **Add** | equal to the query limit | Ends the abandoned query and frees its locks. |
| 10 | Publish limit | **Change** | its own adaptive limits on the reads and on the save, none on render and validate | A tokio timeout can't interrupt CPU work. |
| 11 | Retry a failed reload after 1 s | **Keep, add jitter** | random 0.5–1.5 s | The publisher already retries after 1 s. |
| 12 | 30 s safety net | **Keep** | 30 s | Obot, River and ACH all keep one. |

Elements 1–6, 8, 10 and 11 fix the two bugs. Element 7 belongs in the same
change because that change adds the cancellations. Element 9 is a few lines
and best done with it, mainly for the publisher's lock.

What to expect afterwards *(inference)*:

- listener silently cut: noticed within 10 s, then a reconnect and a reload.
  Today: up to 30 s, and longer if that reload hangs.
- connection dies during a reload: about 5 s, a pause of about 1 s, a new
  connection, a reload. Today: many minutes.
- the whole database away: changes apply within about 6 s of its return, plus
  the reload.

### The ping's numbers

| Who | Silence before the check | Limit |
|---|---|---|
| River (Go), `internal/notifier/notifier.go` | 5 s | 10 s |
| Obot's kinm, `pkg/db/listener.go` | 60 s | 10 s |
| lib/pq's documented example | 90 s | none |
| Kubernetes clients, HTTP/2 | 30 s | 15 s |
| Envoy's xDS example, HTTP/2 | 30 s | 5 s |
| HikariCP's validation | n/a | 5 s |

Nobody found here uses a limit as short as 2 s for a listener. A false alarm
is expensive in Sekisho: a reconnect and a full reload, probably while the
database is already slow, and every replica may do it at once *(inference)*.
A longer limit paid for by a shorter silence gives a better bound and more
tolerance. The cost is one tiny round trip per 5 s per listener.

The pool's ping can stay at 2 s: a caller is waiting, and a false alarm costs
only one new connection.

### Why two limits for a reload

With one limit over everything, an outage looks like slow queries. Each
attempt times out while getting a connection, and the limit goes 5, 10, 20,
40 s, where the pool's own 30 s `acquire_timeout` starts to answer first.
When the database returns, an attempt in flight may still wait out those 30 s,
and the next one runs under a 40 s limit, so a second failure then is noticed
late *(inference from sqlx's `pool/inner.rs`)*.

So:

- **Getting a connection: 5 s, never grows.** That leaves room for one failed
  2 s ping and a new connection. A failure here doesn't change the query
  limit. A pool kept full for 5 s by real work also fails here; the retry
  covers it, and the log should say which limit was hit.
- **The queries: starts at 5 s, doubles only when the queries time out**, then
  after a success max(5 s, 3x what the queries took), at most 5 min.

Keep the adaptive part. A fixed limit would leave a large or slow install
never able to reload, which is worse than the bug. The one measured query of
the snapshot takes 38–43 ms at 3,000 environments (plan 6), so 5 s is probably
far above normal, but the whole snapshot's time wasn't found: measure it. Log
a warning when the limit passes 30 s.

For the publisher, `build_snapshot` takes a pool connection for each of several
reads. Take one connection under the 5 s limit first, as a probe, and grow the
limit only if that worked.

## Notes for the implementation

**The listener**

- sqlx has no public way to receive notifications on a plain `PgConnection`.
  "Dedicated" therefore means a fresh pool of one connection, without idle
  timeout or maximum lifetime, and `PgListener::connect_with` on it.
- **Build a new listener on every reconnect.** After a failed or cancelled
  `LISTEN`, a reused one can lose later notifications
  ([sqlx #4592](https://github.com/transact-rs/sqlx/issues/4592), open).
- `.ping()` can be called on the connection `PgListener::acquire` gives.
  Notifications that arrive during it are kept.
- Today the forwarder ends because the main pool closes. A separate
  connection must watch the main pool's `close_event()` instead.
- `docs/running.md` explains `SEKISHO_DATABASE_MAX_CONNECTIONS`. It must say
  that each replica opens two more.

**The pool**

- On a timeout, `before_acquire` and `after_release` must return `Err`, which
  closes hard. `Ok(false)` asks for a polite close.
- When `before_acquire` fails, sqlx opens a new connection at once; it doesn't
  try the other idle ones. One dead connection therefore costs 2 s, not 2 s
  times the pool.
- `after_release` runs before sqlx's own unlimited ping, which still follows.
  A connection that dies between the two still leaks. It costs one more round
  trip per release, after the caller has its answer.
- Remove the hook when sqlx limits the whole return (open pull requests
  [#4350](https://github.com/transact-rs/sqlx/pull/4350) and
  [#4407](https://github.com/transact-rs/sqlx/pull/4407)).

**The server-side limit**

- Use the statement `SET LOCAL transaction_timeout`, after the isolation level
  is set. `SELECT set_config(...)` is a query, and PostgreSQL refuses to change
  the isolation level after the first query.
- It ends the session (`25P04`), not just the statement. That is fine here:
  the client has already given up on that connection.

**The publisher**

- The save waits on an advisory lock that all replicas share, so one
  abandoned save can hold up every replica. Element 9 bounds that.
- Retrying a save whose outcome is unknown is safe: saving the same config
  again returns the existing version.
- Validation takes about 0.9 s at 3,000 environments and doesn't yield, so a
  timeout around it would only fire afterwards. tokio's documentation says
  this about futures that don't yield.

**Tests to have**

1. A proxy that stops forwarding without closing, on a quiet listener: a
   revocation applies well before 30 s.
2. The same in the middle of a reload, and in the middle of a save.
3. Several timeouts in a row: all of the pool's slots can be used afterwards.
4. Queries slower than 5 s but healthy: a reload succeeds in the end.
5. An outage of a minute or more: the first reload after it is prompt, and the
   query limit hasn't grown.

## 1. PostgreSQL's guidance

- **Listen, commit, then read the state in a new transaction**, then rely on
  notifications. Registrations end with the session, so a reconnect must read
  everything again ([LISTEN](https://www.postgresql.org/docs/18/sql-listen.html)).
- A notification is delivered after commit, and only between transactions of
  the listening session
  ([NOTIFY](https://www.postgresql.org/docs/18/sql-notify.html)). Nothing tells
  a listener that it missed one.
- **Keepalives.** libpq turns TCP keepalive on by default and offers
  `tcp_user_timeout` for data that stays unacknowledged
  ([libpq](https://www.postgresql.org/docs/18/libpq-connect.html)). sqlx
  doesn't use libpq and sets neither (`connect_tcp` sets only `TCP_NODELAY`).
- Linux's defaults are far too slow: 2 h plus 9 x 75 s for keepalive, at least
  924.6 s for unacknowledged data, about 131 s for a connect
  ([ip-sysctl](https://www.kernel.org/doc/html/latest/networking/ip-sysctl.html)).
  The 924.6 s is the "many minutes" of #79.
- **On the server**, `client_connection_check_interval` is off by default; until
  something is sent, the server doesn't notice a lost client. It exists only on
  some systems, not Windows. `tcp_keepalives_*` cover idle sessions
  ([connection settings](https://www.postgresql.org/docs/18/runtime-config-connection.html)).
- `statement_timeout` counts each statement, and a reload has about 15.
  `transaction_timeout` (PostgreSQL 17 and later) covers the whole transaction.
  The documentation advises against setting either for every session
  ([client settings](https://www.postgresql.org/docs/18/runtime-config-client.html)).
- Don't use frequent `NOTIFY` as a heartbeat: a commit with a notification takes
  a lock across the whole server
  ([DBOS's analysis](https://www.dbos.dev/blog/postgres-listen-notify-scalability)).
  A ping needs none.

## 2. What drivers and libraries do

**Obot (kinm) is the closest precedent** (added 2026-09-03 in place of polling
every 2 s). One dedicated connection per process; a ping after 60 s of silence
with a 10 s limit; backoff from 1 to 30 s. It wakes every watch when the
connection is lost **and** when it is back, and polls every 2 s while it is
disconnected, every 2 min otherwise. A new connection counts only after a
notification it sent itself has come back, because a pooler in transaction mode
accepts `LISTEN` and delivers nothing. Gaps: no limit of its own on connect or
`LISTEN`.

**ACH** (`internal/db/listen.go`) has Sekisho's first bug, and partly the
second: a dedicated connection but no ping; no reload after a reconnect; a
failed refresh waits for the next change or a 5-minute tick; no limit on a
refresh; a backoff from 100 ms to 30 s that never resets. Go's default TCP
keepalive (about 150 s) softens it *(inference)*.

**River** (Go) met this same bug: its ping had no limit, so the notifier never
reconnected after a silent loss. Fixed with a 10 s limit
([changelog](https://github.com/riverqueue/river/blob/master/CHANGELOG.md),
issue #1579). It also began checking queue settings once a minute, because a
change sent during a reconnect was lost.

**sqlx 0.9.1** (the repository is now `transact-rs/sqlx`):

- [#4349](https://github.com/transact-rs/sqlx/issues/4349) (open, 2026-07-23):
  dropping a pooled connection that is silently dead keeps its slot, since the
  check on return has no limit. After as many such drops as the pool has
  connections, every acquire fails. A comment of 2026-10-15 says a query that
  is merely still running has the same effect.
- For Sekisho: a hung reload already holds one slot today, so the candidate
  isn't worse in a single failure. But every query cancelled midway takes
  another, and hooks use the same 20 *(inference)*.
- [#3559](https://github.com/transact-rs/sqlx/pull/3559) (open since 2024-10)
  and [#4483](https://github.com/transact-rs/sqlx/pull/4483) (open) add
  keepalive and `tcp_user_timeout`. One user there reports an outage of 17
  minutes without them and 25 s with them.

**Others**

| Library | Listener | Pool |
|---|---|---|
| [lib/pq](https://pkg.go.dev/github.com/lib/pq/example/listen) | example pings after 90 s and looks for work again | n/a |
| pgx, pgxlisten | no ping; listens first, then reads the backlog | pings if idle over 1 s; no limit unless `PingTimeout` is set |
| [Npgsql](https://www.npgsql.org/doc/keepalive.html) | `Keepalive` query for waiting connections, off by default, preferred over TCP's | n/a |
| HikariCP | n/a | 5 s validation limit, skipped if used within 500 ms; keepalive every 2 min |
| pgjdbc | n/a | `socketTimeout` and `tcpKeepAlive` off by default |
| psycopg 3 | `notifies(timeout=...)` | no check unless `check=` is given |
| deadpool-postgres | n/a | default only asks whether the socket is closed; `Verified` queries |
| bb8 | n/a | an empty query on check-out |
| Graphile Worker | backoff with jitter up to 60 s, no ping found; also polls | n/a |
| Oban | reports a node that receives nothing as isolated | n/a |

pgx's documentation warns that a short ping limit can discard healthy
connections when the database is overloaded. That supports being more generous
where a false alarm is expensive.

## 3. Networks and failover

| Where | Idle limit | What the client sees |
|---|---|---|
| [AWS NAT gateway](https://docs.aws.amazon.com/vpc/latest/userguide/nat-gateway-troubleshooting.html) | 350 s | reset, only when it next sends |
| [AWS NLB](https://docs.aws.amazon.com/elasticloadbalancing/latest/network/network-load-balancers.html) | 350 s (60–6000) | reset, only when it next sends |
| [Azure Load Balancer](https://learn.microsoft.com/en-us/azure/load-balancer/load-balancer-tcp-reset) | 4 min (4–100) | nothing by default; reset is optional |
| [GCP Cloud NAT](https://docs.cloud.google.com/nat/docs/tune-nat-configuration) | 1200 s | not checked |
| [GCP firewall tracking](https://docs.cloud.google.com/compute/docs/troubleshooting/general-tips) | 10 min | dropped |

- A listener never sends, so it never gets even the reset. That alone explains
  #78 on a quiet install behind a NAT *(inference)*.
- The shortest limit anyone can configure here is 60 s. A ping every 5 or 10 s
  therefore also **prevents** these drops. Only a dead host, a failover or a
  broken path then needs detecting.
- TCP keepalive can be answered by a proxy or Docker Desktop's forwarder rather
  than the database. Azure recommends application-level checks in that case. A
  database ping tests the whole path.
- **RDS Multi-AZ** failover takes typically 60–120 s, and existing connections
  must be made again
  ([AWS](https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/Concepts.MultiAZ.Failover.html)).
  Retrying about once a second through that is harmless for a few replicas.
- **Aurora**'s failover guide uses keepalives that detect a loss in about 5 s, a
  2 s connect limit, and equal client and server limits so that no query is left
  running
  ([AWS](https://docs.aws.amazon.com/AmazonRDS/latest/AuroraUserGuide/AuroraPostgreSQL.BestPractices.FastFailover.html)).
  That is the precedent for elements 2 and 9.

## 4. Deadlines and retries

- **Choose a limit from measured latency**, for example the p99.9 for 0.1%
  false timeouts; limit both connecting and the request; add jitter to timers
  and periodic work
  ([Amazon Builders' Library](https://builder.aws.com/content/3EumjoZascWd1oZiEgL8ORlv3qE/timeouts-retries-and-backoff-with-jitter)).
- **Always set deadlines, and pass them on**, so nobody works on an answer
  nobody waits for. Retry with randomized exponential backoff
  ([Google SRE](https://sre.google/sre-book/addressing-cascading-failures/)).
- Sekisho departs from exponential backoff on purpose. The load is one attempt
  per second per replica, and a late retry is a late revocation. The growing
  query limit already slows retries when the database is overloaded. With tens
  of replicas, back off to at most 5 s *(inference)*.
- Kubernetes' client backs off from 800 ms to 30 s with jitter, and ends its
  watches every 5–10 min so that none hangs forever.
- **Abandoned queries.** Dropping a future in Rust sends nothing to PostgreSQL;
  the query runs on. A cancel request needs another connection, and sqlx has no
  call for it. `transaction_timeout` needs neither and works when the network
  is down.

## 5. How fresh, and what to do when stale

### What standards and products say

No standard found gives a number.

- [RFC 7009](https://datatracker.ietf.org/doc/html/rfc7009): revocation is
  immediate; a propagation delay is accepted but should be small.
- [RFC 7662](https://datatracker.ietf.org/doc/html/rfc7662) section 4: caching
  trades freshness for speed; very sensitive services may not cache.
- [NIST SP 800-63B-4](https://pages.nist.gov/800-63-4/sp800-63b.html):
  invalidate promptly; leaving a compromised authenticator valid is usually
  worse than wrongly blocking someone.
- [NIST SP 800-207](https://nvlpubs.nist.gov/nistpubs/specialpublications/NIST.SP.800-207.pdf):
  replicate the policy parts against outages; no staleness limit.
- [CAEP 1.0](https://openid.net/specs/openid-caep-1_0-final.html) sets no
  latency. [Shared Signals 1.0](https://openid.net/specs/openid-sharedsignals-framework-1_0-final.html)
  has verification events that test delivery end to end.

| Product | Normal delay | When its source is away |
|---|---|---|
| [Microsoft CAE](https://learn.microsoft.com/en-us/entra/identity/conditional-access/concept-continuous-access-evaluation) | near real time, up to 15 min | [resilience defaults](https://learn.microsoft.com/en-us/entra/identity/conditional-access/resilience-defaults): goes on with old data; can be switched off per policy |
| [Google Cloud IAM](https://docs.cloud.google.com/iam/docs/access-change-propagation) | about 2 min, can be 7 or more | not checked |
| [Consul](https://developer.hashicorp.com/consul/docs/reference/agent/configuration-file/acl) | 30 s | default `extend-cache`: goes on past expiry; `deny` can be chosen |
| [Kubernetes webhooks](https://kubernetes.io/docs/reference/command-line-tools-reference/kube-apiserver/) | caches 2 min (authentication), 5 min (allowed), 30 s (refused) | entries expire |
| [Envoy xDS](https://www.envoyproxy.io/docs/envoy/latest/api-docs/xds_protocol) | pushed | keeps the last config; optional expiry per resource |
| [SpiceDB](https://authzed.com/docs/spicedb/concepts/consistency) | 5 s by default; callers can ask for fresh | not checked |

Sekisho's documentation promises "within about a second". A worst case of
10–15 s when a connection dies is good next to these. The documentation should
say that the second holds while the database connection works.

### The choice for the owner

**Decided 2027-01-01 (D399, issue #84): C and a trimmed D.** The code showed
that D is less cheap than this section says: Sekisho has no metrics or health
endpoint (issues #92 and #91), and a cut-off replica can't send an alert,
since alerts are queued in PostgreSQL. The metric and readiness wait; another
replica sends the alert. The details are in the design, section 9.5.

Today a replica that can't refresh keeps serving from its cache with no limit.

| Option | For | Against |
|---|---|---|
| **A. Keep serving** (today) | A database outage doesn't stop any agent. Same default as Envoy, Consul and Entra, and AWS's [static stability](https://builder.aws.com/content/3K9SiqiJ369TGkkGzqPM95BuYWI/static-stability-using-availability-zones). | A cut-off replica honours a revoked key for as long as it is cut off. |
| **B. Refuse after a time T** (503, not 401) | A firm bound that can be documented. | Every agent stops when the database is away longer than T. |
| **C. B as a setting, off by default** | Each install chooses; Consul, Envoy and Entra work this way. | One more setting, and both paths need tests. |
| **D. Keep serving, but show it** | The cache's age as a metric, a log warning and an alert; a stale replica reports not ready, so the load balancer avoids it. | No hard bound by itself. |

Points that matter *(inference)*:

- When the database is away for everyone, nobody can revoke through Sekisho
  either. Refusing then protects only against revocations made just before.
- Refusing matters when **one** replica is cut off while others take
  revocations. That replica can't tell which case it is in.
- With D's readiness, a database outage makes every replica not ready at once.
  Whether the load balancer then sends nothing or sends to all depends on it,
  so D needs that checked first, or it becomes B by accident.
- Candidates for T: 5 min (Kubernetes' allowed cache), 15 min (Microsoft), or
  65 min (Sekisho's access-token life plus its margin). T must be longer than an
  RDS failover (2 min).

D's metric, log and alert are cheap and fit with A, B or C.

## Separate work, not needed for the two bugs

- The choice above, and readiness.
- A check that notifications really arrive, as Obot does after connecting. A
  pooler in transaction mode never supports `LISTEN`
  ([PgBouncer](https://www.pgbouncer.org/features.html)), and a ping can't see
  that. Until then, one sentence in the docs: use a direct or session-mode
  connection.
- TCP keepalive and `tcp_user_timeout`, once sqlx has them.
- Server-side `tcp_keepalives_*`, for example 60/10/3, so PostgreSQL drops lost
  clients sooner. `client_connection_check_interval` is riskier as a
  connection option: servers that don't support it refuse the value.
- One listener per replica, shared by the cache and the publisher.
- Limits on the first load at startup and the first publish.
- A faster safety net while the listener is down, like Obot's 2 s poll. It
  would help only if the listener can't connect but the pool can.

## Not checked

- Nothing was reproduced. In particular, #4349 was not tried against Sekisho.
- The time of a whole auth snapshot at 3,000 environments.
- Vault's behaviour, and the Zanzibar paper itself.
- RDS's own keepalive defaults: only second-hand figures (300/30/2) were found.
- Library sources were read at their main branches, so released versions may
  differ.
