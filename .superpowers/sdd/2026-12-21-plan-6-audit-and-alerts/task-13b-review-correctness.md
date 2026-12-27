# Task 13b, code review: correctness and security

Reviewed 2026-12-27: the working tree on `9c53b50`, without the
agentgateway pin bump. Read only.

## Findings

### Minor 1: a refused audit key can wait 30 s for its 401

`crates/sekisho-server/src/auth.rs:144-148` (`Recorder::bad_token`), called
from `caller()` at `auth.rs:267` and `:271`.

- **Case:** PostgreSQL is away, or all 20 connections of the pool are taken.
  Anyone, with no valid credential, sends `GET /api/v1/me` with a well-formed
  but invented `sekaudit_<12>_<43>`.
- **What happens:** `find_audit_key` asks the pool for a connection before the
  answer is sent. The pool has sqlx's default `acquire_timeout` of 30 s
  (`sekisho-store/src/lib.rs:147` sets none), and sqlx 0.9 keeps trying a
  refused connection until then (`pool/inner.rs`, `connect`). So the 401 comes
  after up to 30 s. With the pool full, the request also stands in the same
  queue as the hooks and sign-in.
- **What should:** any other bad token on these routes gets its 401 at once,
  from the cache. The ID is only an extra: the brief says to leave it out when
  the read fails.
- **Fix:** a short time limit around the lookup (a second, say), and no ID when
  it passes.
- **Why only Minor:** nothing is let in and the answer is right. It opens no
  new way to load the server either: `GET /api/v1/me/spend` already reads the
  database once for any well-formed `sek_` token (`key_caller`, `auth.rs:385`).
  The read is one lookup by primary key.
- Found by reading the code and sqlx's source. Not timed.

No Critical and no Important finding.

## The builder's 8 `PoolTimedOut` failures

I found no cause in this change.

- **No connection is held while another is asked for.** `create_audit_key`,
  `revoke_audit_key`, `active_made_by` and `change_user` use only their own
  transaction. `find_audit_key` gives its connection back before the handler
  runs. An export holds none while `still_stands` asks.
- **No transaction leaks.** The early returns (a disabled maker, a key already
  revoked, a validation error) drop the transaction, which rolls it back, as
  the code around them does.
- **A slow 0031 can't give this error.** `Store::migrate`
  (`sekisho-store/src/lib.rs`) runs every migration on one connection it
  already holds, then drops it. Only `ensure_partitions`, `prune` and
  `prune_a2a_ids` ask the pool afterwards, one connection at a time out of 20.
- **What does give it:** sqlx turns 30 s of refused or hanging connects into
  `PoolTimedOut`. The test kit replaces a container only when the *first*
  connection fails, so a published port that dies later shows up exactly as
  `migrate: Db(PoolTimedOut)`. The test kit removes only containers older than
  two hours, so it doesn't remove a live one.
- **Runs here**, beside the other session's e2e stack: store `people` and
  `key_limits` 38 of 38 (6 of the 8 failures were there), store `audit_keys`
  6 of 6, server `audit_keys` 9 of 9.

This fits Docker's port publishing and not the change. It is still not proven:
I didn't reproduce the failure, and I didn't rerun store `mcp` or server
`agents`. The whole run in WSL2 has to be clean.

## Checked and found right

**What an audit key opens**
- Only the router `audits` has `require_audit_reader`; its three routes take
  `AuditCaller`. The other routers go through `caller()`, where a `sekaudit_`
  token isn't a JWT: 401. `/internal` compares with the gateway's token only.
  `an_audit_key_opens_nothing_else` walks every route and passes.
- The hooks: `parse_token` refuses it, it isn't shaped like a JWT, so it is
  `Malformed`, 401. Their cache never loads `audit_keys`. The token exchange
  for the gateway takes Basic only.
- Each layer is a `route_layer` of its own router, so merging doesn't mix them.
- `Bearer` in any case and spaces around the token are read as for other keys.
  `SEKAUDIT_`, an upper-case ID and a wrong length are no audit key and end in
  401. Of two `Authorization` headers the first counts, as before this change;
  the audit's check and `caller()` read it with the same function.

**What an auditor opens**
- `caller.auditor` is read in two places only: `reads_everything` and `/me`.
  `require_admin` and every `caller.admin` check are unchanged. The two tests
  of what an auditor may do pass.

**Revoked, expired, role lost**
- Key and person are read from the database at every request. The cursor
  carries no rights: the reader is worked out again each time.
- `still_stands` is asked before each further page of 1,000. For a key it looks
  at revocation and expiry; for a person, that who read everything still does.
  An admin turned auditor goes on, as asked.
- A cut export ends in an error, never in a clean end: only `Part::End` closes
  the body well. `losing_the_role_ends_it` and
  `a_revoked_audit_key_ends_its_export` pass.
- An export of fewer than 1,000 records, or its last page, isn't asked about
  again. That is what the brief says.
- Edges: a key is expired from its `expires_at` on, the same rule in requests,
  exports, the list and offboarding (`expires_at > now`).

**The secret**
- `Debug` of `GeneratedAuditKey` hides it; `AuditKey` holds neither it nor the
  hash. Only the answer to `POST` has it. Errors and log lines name the ID.
  `the_token_is_shown_once` captures the log at TRACE and passes.
- Compared in constant time by `verify_secret`, and before the state, so a
  wrong secret for a revoked key says "unknown key", as an unknown ID does.
- The record keeps an ID only if that key exists.

**The shared token code**
- `split_token` and `new_token` do what `parse_token` and `generate_key` did:
  same order of checks, same alphabet, lengths and randomness. `sek_` keys
  didn't change. Neither kind parses as the other.

**Races and locks**
- `FOR SHARE` in `create_audit_key` conflicts with offboarding's `FOR UPDATE`
  and with `change_user`'s `FOR NO KEY UPDATE`. Offboarding reads the keys in a
  statement after its lock, so it sees one made just before. The test holds
  both orders and passes.
- No deadlock found: making a key locks the person, then `audit_events`;
  revoking locks the key, then `audit_events`; offboarding never locks
  `audit_keys`. Two creations by one admin share the lock and don't raise it.
- Two revocations at once: the second waits, sees `revoked_at`, records
  nothing.

**Migration 0031**
- Partitions are made with `LIKE ... INCLUDING ALL` and attached. PostgreSQL
  then counts their checks as inherited, so dropping them on the parent drops
  them on each partition, and adding them reaches each. The test has a
  partition with a record from 0030 and one made afterwards, and passes.
- `users_agent_is_no_person` keeps every condition of 0022 and adds one.
- Nothing deletes a user, so the reference holds.

**What is recorded**
- `AuditContext`: a person's `Caller` first, else the audit key; neither is an
  error (500), not a record without an actor.
- One `audit.viewed` per read by a key, with kind, name and credential and no
  actor ID. The collapsing key holds the credential's ID, so two keys of one
  name stay apart.
- Refusals: `unknown_key` anonymous; `revoked` and `expired` with the key as
  the actor; `invalid_token` elsewhere, anonymous, with the ID.
- The three marks in one `PATCH` are three records in one transaction, and a
  refused one changes nothing.

**The size of a state**
- The largest person's state is about 16,250 bytes: 14,000 of groups, 354
  characters of email and name at 6 bytes each, and the frame with `auditor`.
  The limit is 16,384. It fits, with little to spare: the next field needs this
  sum again.

**Looked at, not a finding**
- Offboarding someone who was already disabled and has nothing left to end
  writes no `user.offboarded`, so the count isn't on record; the answer has the
  keys. That is the rule from before this task, and the builder says so.
- A bad secret with a known ID puts that ID in the refusal's record, so someone
  who knows an ID can make a key look leaked. Environment keys do the same, and
  the brief asks for it.

## Not checked

The e2e tests (not run, by the rules), a large `audit_events` under 0031, and
Linux.

## Counts and verdict

Critical 0, Important 0, Minor 1.

**Approved** for correctness and security. Minor 1 is a small fix and doesn't
hold the commit. The clean WSL2 run and the two e2e tests are still needed
before it.
