# Drafts: issues and comments to post at the owner's yes

Nothing here is posted yet.

## New issue 1 (label: question)

**Title:** Should a replica that can't reach the database stop trusting its old copy?

**What happens**

Each replica checks requests against a copy of the keys, people and access. While it can't reach PostgreSQL it keeps that copy, however old. Most calls are refused then anyway, because they need the database. These go on: calls to MCP servers nobody signs in to, model and MCP streams already running, and new agent (A2A) calls as far as reaching the agent.

So if only some replicas lose the database, a key revoked through another one keeps working there: a session until its access token expires (1 hour by default), a key until its own expiry, or for ever if it has none.

**To decide**

- Keep serving, as today. A database outage stops as little as possible.
- Refuse with a 503 once the copy is older than some time. That gives a firm limit for revocations, but everything stops when the database is away longer.
- Keep serving, and alert that a replica's copy is old.

No standard we found gives a number.

## New issue 2 (label: bug)

**Title:** When the database is down, a model request gets the gateway's 403 instead of Sekisho's 503

**What happens**

The `authz` hook reads budgets from the database and waits up to 30 seconds for a connection. agentgateway waits only 2 seconds for the hook, then answers its own 403 without Sekisho's error code. That looks like a revoked key, and tools don't try again.

After a NAT forgets idle connections, each dead one can also slow a request by a second.

**Where**

`exhausted_budget` in `crates/sekisho-hooks/src/authz.rs`, and the other database reads the hooks make.

**What should happen**

The hooks limit their database reads to about 1.5 seconds, so the client gets Sekisho's 503.

Found by reading the code; not reproduced with a test yet.

## New issue 3 (label: enhancement)

**Title:** What is left to harden against dying database connections

- The first load of the keys at start has only PostgreSQL's 5-minute limit. If its connection goes silent, `serve` waits without one.
- Nothing checks that change notifications arrive, only that the connection answers. Behind a pooler in transaction mode none do, and nothing is logged.
- The connections set no TCP keepalive of their own.
- How long a reload takes with 3,000 environments isn't measured. Its first limit of 5 seconds is a guess, which grows when it is too short.

## Comment on #29

Since the fix for #79, changes that don't affect the config no longer put the retry off, and the pause is random between 0.5 and 1.5 seconds. Still open: waiting longer after each failure.

## Comment on #47

The fix for #79 tests that a publish whose save hangs is given up and tried again. Still without a test: that a publish that fails with an error is tried again, that a read that hangs is given up, and that the cache reloads while it can't listen for changes.
