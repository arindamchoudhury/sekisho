# Task 13b code review: the judge

2026-12-27, the uncommitted working tree on `9c53b50`, without the agentgateway pin bump. Judged by reading the code. I
ran no tests; the reviewers' runs are quoted as theirs. Only this file was written.

**Upheld: 0 Critical, 0 Important, 3 Minor. Rejected or left alone: 4. Nothing for the owner to decide.**
**Verdict: approved. Do J1 to J3, then meet the conditions before the commit.** The three fixes are docs, comments and
test guards, so they need no second review round.

## To change

### J1 (Minor, docs): disabling someone doesn't stop the audit keys they made

From tests and docs, Minor 2. True: `AuditKey::state` never looks at the maker, `PATCH` says nothing of such keys, and
the People section says that disabling "stops their keys". An admin who disables a taken-over admin account would think
that everything it could use is dead, while a key made from it reads everyone's records for up to 365 days. The
behaviour is as decided (D383); only the text is missing. Taking the admin mark away is the same case, which the
reviewer didn't name.

`docs/people-and-sign-in.md:326-330`. After the sentence that ends "but they have to connect their accounts again.",
add:

> The [audit keys](audit.md#audit-keys) they made as an admin go on working, whether you disable them or take their
> admin mark: `GET /api/v1/audit-keys` shows who made each (`created_by`), so revoke those they may still have.

Wrap it like its neighbours. No code, no test.

### J2 (Minor, tests): the route reader passes over some routes without a word

From tests and docs, Minor 1. True, and two access tests now rest on this reader. `.nest_service(` and
`.fallback_service(` match none of the guard's strings. A route with only `head(`, `options(`, `trace(`, `connect(` or
`get_service(`, or whose handlers are a variable, gives no method and no failure. None is used today.

1. `crates/sekisho-server/tests/audit_coverage.rs:68-69`: the comment becomes "The other ways a route could be added go
   unseen: none is used.", and the list
   `[".nest(", ".nest_service(", ".route_service(", ".fallback(", ".fallback_service("]`.
2. `crates/sekisho-server/tests/common/mod.rs:107`, in `routes`: the list becomes
   `["any(", "on(", "head(", "options(", "trace(", "connect(", "_service(", "MethodRouter", "method_routing"]`.
3. The same function: count the methods found for each `.route(` and, after the two loops, assert that there is at least
   one, with the message `"{path}: no method is read"`.
4. `audit_coverage.rs`, beside `the_reader_refuses_a_method_by_its_path`: two `#[should_panic]` tests, one for
   `.route("/one", get(a::list).options(a::ask))`, expecting `/one: unread method options(`, and one for
   `.route("/one", handlers)`, expecting `/one: no method is read`.
5. `crates/sekisho-server/tests/audit_keys.rs:136`: "Every route there is, from the router's source" becomes "Every
   route of the API, from its router's source". Sign-in's routes are merged in `app.rs` and aren't walked.

### J3 (Minor, comments)

From plan, Minors 1 and 3.

1. `crates/sekisho-store/src/audit/query.rs:151`: "The ID of the credential used: a key's, an audit key's, a session's
   or a token's."
2. The same file, `:157`: "The environment key or audit key a change is about, not the one a call used."
3. `crates/sekisho-core/src/audit.rs:410-414` and `crates/sekisho-server/src/api/audit.rs:304-305`: wrap the two
   comments again. The words stay.

## Conditions before the commit

They aren't defects: the builder reported them, and wasn't allowed to start the stack.

1. The full run in WSL2 on the final code is clean. That also settles the 8 `PoolTimedOut`.
2. The e2e suites `audit` and `people` pass. `docs/README.md:48-51` says the two new tests prove something, and they have
   never run. If either doesn't pass, take its words out (plan, Minor 2: a condition, not a finding).
3. The SIEM loop is run once by hand against the e2e stack, with a good key and then a revoked one.
4. The bookkeeping: the plan's boxes, the plans index, the ledger, `CLAUDE.local.md`.

## Rejected, or real but better left alone

1. **A refused audit key can wait up to 30 s for its 401** (correctness, Minor 1). Real, left alone. It needs a database
   that is down or a full pool, lets nothing in and answers rightly. The brief asks for exactly this one read.
   Waiting on the store before a 401 isn't new: `caller()` does it for an ended session, and `key_caller` for any
   well-formed `sek_` token. A time limit here alone would add a rule and a test for one of several equal places.
2. **`on_the_api.len() == 1` depends on the clock** (tests and docs, Minor 3). Real, left alone. The walk took 4.9 s of
   the 60 s, the test can only fail wrongly, and the exact count proves that over 100 refusals make one row. If it ever
   fails, the message says why.
3. **The docs name e2e tests that never ran** (plan, Minor 2): condition 2 above.
4. **Offboarding someone already disabled, with nothing left to end, records no `user.offboarded`** (noted by all).
   Not a fault: D378's rule that what changes nothing isn't recorded. The answer still lists the keys.

Also looked at and dropped: no API test for the 409 of a maker disabled meanwhile, and none for `bad_token` with the
database away. The store test covers the first; the second is one `matches!`. The builder's other deviations are fine.

## What I looked at myself

- **The router and its middleware.** `audits` is a router of its own and its `route_layer` covers its three routes only.
  The other routers never call `audit_key_caller`. A handler that takes `Extension<Caller>` could not run for a key even
  if one got in: the key's request has no `Caller`.
- **Do the walks prove it?** Yes, for the API's router. A route without a check, or one added after a `route_layer`,
  answers an audit key something other than 401 and lands in `opened`, which must equal the three. The checks run before
  bodies and path parameters are read, so `x` and an empty body hide nothing. What they can't see is J2. Outside
  the walk: the sign-in routes read no bearer token, and the hooks refuse the token as malformed.
- **`caller()` and `bad_token`.** An audit token can't verify as a JWT, so it never becomes a `Caller`. The ID is
  recorded only if the key exists, and no log line has the token.
- **`still_stands` and the end of an export.** Asked before every further page; both kinds are read afresh; a failed read
  cuts the export too. Every early return leaves without `Part::End`, so a cut file never looks whole.
- **Offboarding against a new key.** `FOR SHARE` against `FOR UPDATE`, and the list is read after the lock, so a key is
  listed or not made. An admin whose mark goes at that moment may still finish the key: every admin route has that.
- **Migration 0031.** `migrate` turns `lock_timeout` off, and no statement timeout is set, so a long check of
  `audit_events` can't be cut by Sekisho's own limits. Both checks are replaced in one statement and reach every
  partition. The rebuilt check on `users` keeps all of 0022's conditions.
- **Collapsing.** The key holds the credential's ID and the actor's kind, so two audit keys of one name stay apart.
- **The 8 `PoolTimedOut`.** I agree with the correctness reviewer: nothing in this change holds one connection while
  asking for another, and the migration runs on one it already has. Not proven; hence condition 1.

I found nothing the three missed beyond the admin mark in J1 and the handlers in a variable in J2.

## Re-check

2026-12-27, fix round 1. Read only: no cargo, no tests, no Docker. The builder's RED and GREEN are its own report.

**J1, J2 and J3 are met exactly. Approved.** The conditions before the commit stand.

- **J1.** The text is there as given, at the place given, and its link resolves.
- **J2.** All five parts are there. **The guards refuse nothing the router uses:** I ran the reader's rules, rewritten
  in Python, over the real `api/mod.rs`. Every route has a method (114 in all), no refused word appears in one, and none
  of the five other ways to add a route is used. By reading, both new tests reach the message they expect.
- **J3.** All four comments are right, and only their words and wrapping changed.
- **Nothing else changed.** I compared the tree, line by line, with the package that was reviewed. Besides the fixes
  there is the README table line (`c32a10b`) and the gateway pin in `e2e/docker-compose.yml`, which the package had left
  out on purpose.

**The pool timeouts.** The evidence supports that the failure is older than this task: BASE, run beside this tree under
the same load, failed as often (5 of 10 runs each), with the same logged error, and both were clean alone. It doesn't
support more than that:

- 5 failed tests against 8 is too few to say that this task makes it no likelier. I still see nothing in the code that
  would.
- That the three failures of the full run were the same is likely, not shown: their log is lost.
- Why a connection takes over 30 s under load isn't known.

So condition 1 stays as it is: a clean full run in WSL2 on the final code, with nothing else heavy running. If a pool
timeout comes back there on a quiet machine, look into it before the commit instead of running again until it passes.
