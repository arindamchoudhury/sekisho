# Task 8 review: account and sign-in events

Base `4d97baa`, uncommitted working tree. Read: the whole source package, the
new and changed assertions of the tests package (mechanical
`&AuditContext::system()` call-site changes were skimmed), and the code around
both. No test was run by the reviewer; the test results in the report are
its author's claims.

**Final verdict: Needs fixes** (0 Critical, 2 Important, 9 Minor). One of the
Important findings is plan-mandated and needs a ruling.

## Spec compliance

**Compliant with the brief**, apart from I2 below (docs) and the plan-mandated
I1. Checked against the code:

- Every row of the event table is written where the brief says, with its actor,
  target, credential and reason. Every write of `end_reason` goes through
  `end_sessions!`/`ended()` in `sessions.rs`, and connections are deleted only
  in `retire` and `Store::disconnect`; all of them record.
- Once each: `ended_at is null` guards the session update; `retire` locks its
  rows and skips those already gone; the idle purge uses `for update skip
  locked`.
- Change records are in the change's transaction; a rolled-back connection
  leaves none. A sign-in is a success only with its last write.
- Lock order holds: person, sessions, Dex token, connections. The new
  `end_user_sessions` locks the person first; the purge never waits on a lock.
- `migrate` makes the partitions before it prunes.
- `EVENTS`, `REASONS`, `COLLAPSING` and the collapse key are as the brief says;
  no `logout`, `admin` or `cap_narrowed` is left as a reason.
- No token, code, `state`, cookie, verifier, header value or server error text
  reaches a row.
- Every test the brief names exists, and each asserts what it is named for.

**Not verified:** the test runs themselves, and what a live Dex v2.46.1 does
after a wrong password (the e2e test pins it). The report says itself that no
test shows that a sync an admin starts names that admin, and that six e2e
suites weren't run.

## Critical

None.

## Important

**I1. Anyone can write unlimited permanent audit rows through the device flow
(plan-mandated in part).** `crates/sekisho-store/src/oauth_state.rs:569`
(`deny_device`), reached from `crates/sekisho-auth/src/device.rs:251` and `:293`.

- What is wrong: `deny_device` writes `auth.failed` with `audit::record`, so
  it never passes the collapsing writer. The brief says that `deny_device` gets
  a transaction of its own, and also that `auth.failed` must collapse because
  otherwise "anyone could make a row per request". For devices the two
  conflict, and the second loses.
- Scenario: a script with no account loops over `POST
  /oauth/device_authorization` (`client_id=sekisho-cli`, no rate limit;
  only client registration has one) and `POST /oauth/device/confirm` with
  `decision=deny`. The form check (`device.rs:199`) only compares a cookie with
  a form field, and a script sets both. Two requests make one row in an
  append-only table kept 365 days; no API can delete them. `continue` followed
  by a callback with `error=access_denied` does the same as `idp_refused`.
  It also buries real `auth.failed` rows, and contradicts `docs/audit.md`
  ("A client that keeps trying doesn't fill the database").
- Fix: let `deny_device` only change the row, and after the commit send the
  refusal through `sign_in_failed` in both cases (its `false` branch in `deny`
  already does). Nothing is granted by a denial, so D358's reason for one
  transaction hardly applies; say so in D376. Alternatively limit
  `device_authorization` per address, as registration is. Add a test: 100
  denied devices from one address are one row with `count` 100. The paragraph
  in `docs/audit.md` on what isn't logged then loses its device half.

**I2. `docs/audit.md:129` gives `no_environment` a false meaning.** It says
"no environment of the person has the server any more". `prune`
(`crates/sekisho-store/src/mcp/connections.rs:264-323`) compares with the
servers of **all** environments and never looks at the person's access.

- Scenario: a person is moved out of the only group that gave them an
  environment with the server. Their connection, with its refresh token,
  stays and nothing is recorded. An admin who trusts this page takes the
  missing record for a fault, or believes that the access ended.
- Fix: "no environment has the server any more", and a sentence saying that
  losing access to an environment doesn't remove the connection. The code is
  as the brief says.

## Minor

1. `docs/audit.md`, `reused`/`code_reused`: "the address is the sender's". When
   a code is replayed while its first redemption is still running, the row is
   written by `record_code_session` (`tokens.rs:362-367`) from the first
   request, so the address is the first redeemer's and not the replayer's.
   Say "the address of the request that ended it".
2. `auth.failed` from `deny_device` and `account.client_denied` from
   `delete_consent` have no `route`; the same events through the writer have
   `oauth`. A filter on the route misses half of them.
3. `refusals.rs`, `known()` builds `Actor` by hand and so skips the length cut
   of `Actor::person`.
4. `device.rs:251-259`: *Deny* on a device answered meanwhile (`Ok(false)`)
   leaves no record, while `deny()` below records that case.
5. `oauth.rs:603`: when the client can no longer be resolved after a
   successful sign-in, the person gets `access_denied` and there is an
   `auth.succeeded` but no `account.client_denied`.
6. A scope with a NUL character from a remote server (`flow.rs:303`,
   `split_whitespace` keeps it) becomes `\u0000` in `details`, which `jsonb`
   refuses. That server can so suppress its own `scope_beyond_cap` record; it
   is counted as lost. Strip control characters in `listed`. Found by reading,
   not reproduced.
7. `sessions.rs:332`: `id in (select ... limit $3 for update skip locked)` may
   exceed the limit if the planner re-runs the subquery. Harmless here; a
   materialized CTE is certain.
8. Two servers refused within a minute for the same person and reason are one
   row that names only the first (concern 1). `docs/audit.md` says that the
   rest is the first refusal's, but its list there (environment, coding tool,
   address) doesn't mention the server.
9. No test shows that an admin's sync names the admin as the actor of
   `server_moved` (the report says so). The store test covers `apply_source`
   only; one server test would cover deviation 8.

## Deviations

| # | Verdict |
|---|---|
| 1 | Sound: `approve_device` is that flow's last write |
| 2 | Sound: goes through the writer and collapses |
| 3 | Sound, and tested |
| 4 | Sound: the two causes can't be told apart |
| 5 | Sound |
| 6 | Acceptable and more useful than nothing; the doc needs Minor 1 |
| 7 | Sound: needed, since `details` over 4,096 bytes is dropped whole |
| 8 | Sound; untested (Minor 9) |
| 9 | Sound; not done everywhere (Minor 2) |
| 10 | Sound: fails closed |
| 11 | Sound: enabling ends nothing |
| 12 | Sound |

## Concerns

1. A second server counted into the first one's row: Minor 8.
2. Redirect URIs recorded with their query: acceptable. They are what the client
   registered, not a secret of the person's.
3. `rows_but_sessions`: tests only, no risk.

## Strengths

- One macro and one function for ending sessions make it hard to add an ending
  that isn't recorded.
- The tests check the stored reason against the row, the two hands behind each
  ending, absences (refresh, rollback, leave) and hidden values, with rows
  read from the database.
- Two purges at once, 3,000 sessions and a missing partition are tested.
- The person is named only after their browser proves itself; before that the
  row is `anonymous`.
- The docs say plainly what Dex never reports, and an e2e test pins it.

## Re-review, round 1

Read: the whole `task-8-fix1-review-package.diff`, "Fix round 1" of the report,
and the code the new docs sentences speak of. No test was run by the reviewer.

**Verdict: Approved.** Every asked finding is addressed; no new Critical or
Important finding.

| Finding | Verdict | Where |
|---|---|---|
| I1 | ADDRESSED | `crates/sekisho-store/src/oauth_state.rs`, `deny_device` only updates the row; `crates/sekisho-auth/src/device.rs:283-293`, `deny` sends the refusal to the collapsing writer; all three callers (`:251`, `:326`, `:374`) use it. Two tests: 100 denials, one row, `count` 100. D376 is amended in the design (from line 2850) |
| I2 | ADDRESSED | `docs/audit.md`, "no environment has the server any more" and the paragraph after it; `docs/mcp.md`, "Connecting your accounts" |
| Minor 1 | ADDRESSED | `docs/audit.md`, `reused`/`code_reused` |
| Minor 2 | ADDRESSED | `crates/sekisho-store/src/consents.rs`, `answered` (approvals keep no route, as before); the device half went with I1 |
| Minor 3 | ADDRESSED | `crates/sekisho-auth/src/refusals.rs`, `known`; tested with an email over 256 characters |
| Minor 4 | ADDRESSED | `crates/sekisho-auth/src/device.rs:251`, through `deny`; tested with a real race on the row |
| Minor 6 | ADDRESSED | `crates/sekisho-core/src/audit.rs:201`, `listed`; the report says that the test reproduced the lost record |
| Minor 8 | ADDRESSED | `docs/audit.md`, "Identical refusals are one record" |
| Minor 9 | ADDRESSED | `crates/sekisho-server/tests/git_mode.rs`, `connections_a_sync_ends_name_the_admin_who_started_it`: checks actor, session and target, for `cap_changed` (background sync) and `server_moved` (apply) |

Minors 5 and 7 are deferred, as ruled.

**New breakage looked for:**

- *A denial recorded twice or not at all:* none. `deny` records exactly once,
  whether the update hits, misses or fails. In `finish`, `deny` and
  `failed.record` are the two arms of one `match`, so only one runs.
- *A refusal recorded although the row wasn't updated:* sound. The record says
  that the person chose *Deny*, or that the identity provider or Sekisho
  refused, and that is true whatever the row holds. Nothing in the record or
  the docs claims that the device's status changed. If the update failed, the
  device stays pending and the person sees an error; a second try adds to the
  count. Losing the record would be worse.
- *Leftovers of the mutation for Minor 9:* none. `sync_in_background` and
  `apply` in `crates/sekisho-server/src/api/catalog_sources.rs` (`:197`,
  `:421`) pass the caller's context. The only `system()` left in the server's
  source are the hourly purge (`app.rs:443`) and the scheduled sync
  (`catalog/sync.rs:287`).
- *The docs on lost access:* true. A session gets `no_access` at the MCP route
  and `may_still_call` (`crates/sekisho-mcp/src/exchange.rs:169`) checks the
  person's groups for sessions and keys alike before a token is given. The list
  and the delete go by person only, never by environment, so the connection
  stays listed and can be deleted. A connection is found by server, URL and cap,
  so it serves another environment with the same three.

**Deferred minors:**

1. `listed` drops control characters without a trace, so a granted scope
   `ad\0min` is recorded as `admin`, a scope the server didn't grant. Putting
   U+FFFD in their place would keep the difference visible.
2. Not new, missed in the first review: `docs/audit.md`, "Identical refusals
   are one record", doesn't say that a client a person turns down
   (`delete_consent`, saved with its change) is never collapsed. Each needs a
   signed-in person, so it isn't an open flood.
