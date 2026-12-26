# Task 11 review: correctness and security

Reviewer's angle: the uncommitted Rust and SQL. Read only: nothing was built
or run, so everything below comes from reading the code.

**Verdict: approve.** Critical 0, Important 0, Minor 0.

## What was checked, and what held

**Nothing issued outlives the end**
- Session tokens: only `tokens()` (`sekisho-auth/src/tokens.rs:184-211`) makes
  them, for the code, device and refresh grants. `exp` is capped at the end.
  The end is in whole seconds and `now < end` at each caller, so `expires_in`
  is at least 1.
- Endpoint and delegated tokens copy or are capped by the subject token's
  `exp` (`exchange.rs:126-134`, `:299-311`), after `session_live`.
- The gateway's private exchange asks `session_live`
  (`sekisho-mcp/src/exchange.rs:176`).
- Every verifier compares `exp <= now` with no leeway (`session_token.rs:427`,
  `delegated_token.rs:162`), and the cache of verified tokens looks at `exp`
  again (`cache.rs:580`, `:644`). At the exact end, `exp`, `session_live`
  (`end > now`) and `begin_refresh` (`end <= now`) all refuse.
- Tokens from before the upgrade: the first tick ends their sessions, and
  ended sessions are known for 65 minutes, longer than any such token lives.

**Running streams and calls**
- `ended()` announces `Sessions` in the ending's transaction. The hooks' cache
  reloads on it, also reloads right after it subscribes (`cache.rs:1070`), and
  has a periodic reload. So the first tick at startup can't be missed.
- `ext_proc` (`extproc.rs:177-203`) and the agents' tools (`tools.rs:637`,
  `:655`) ask `session_ended` for sessions and for `--as`.

**Refresh that crosses the end** (`tokens.rs:460-473`)
- The token Dex rotated to is committed in `ask_dex` (`revalidate.rs`) before
  this check, so ending the session here loses no Dex token and can't make
  the person's keys invalid at the next daily check.
- The row is held `for update` from `begin_refresh`, so there is one
  `session.ended`. If the client hangs up or the commit fails, it rolls back
  and the next tick or refresh ends the session.

**Races and locks**
- Two replicas: a row the other one ended is rechecked after `skip locked`
  against `ended_at is null`, so it is neither ended nor recorded twice.
- Sign-out, disabling or offboarding against the minute's look: whichever
  comes second finds `ended_at` set, and the first reason stays.
- `end_expired_sessions` never waits for a session row and takes no person or
  Dex token lock, so it can't be part of a deadlock.
- The purge deletes only sessions that ended over 7 days ago. A registered
  client is purged 30 days after its last use, never before the end of a
  session it opened, the maximum being 720 h rounded down.

**The loop.** Each pass is its own committed transaction and ends at least one
row, or the loop returns. Rows others hold don't block those behind them,
since the limit counts only rows it locked. The partial index fits the query.
A database error is logged and the task goes on.

**Setting.** Read on the session's own transaction, not cached; an unreadable
or out-of-bounds value is an error, so no session opens. The setter reads
`before` under `lock_settings` and records in the same transaction. Both
routes are inside the router under `require_admin`
(`api/mod.rs:194`, `:270`).

**Migration.** sqlx sets each connection's time zone to UTC, so `interval '7
days'` is 168 hours. Ended rows get a value too, so `set not null` holds. No
code outside old migrations and the upgrade test still names
`idle_expires_at`.

**Secrets.** The new records hold the session's ID, client and end, or the
number of hours. No token or hash is recorded or logged.

## Looked at and not raised

- *A tick can skip a session whose refresh is waiting for Dex.* If Dex then
  fails, the session is ended by a later tick. A refresh waits about 20 s at
  most, so a stream runs on for roughly 80 s at worst rather than 60. That
  fits "within about a minute", and the brief asks for `skip locked`.
- *A subject token from before the upgrade, exchanged just before the end,*
  gives a token that works until the next tick (the report's concern 4). It is
  bounded by the same minute and happens only in the hour after an upgrade.
- *The `PUT` can't repair an unreadable setting* (the report's concern 2). It
  follows from the brief's rules, and only a hand edit in SQL can write such a
  value.
- *If the database is down, running streams go on past the end* until it is
  back. New requests still stop, by `exp`. The brief accepts this, and it is
  so for every other way a session ends.
