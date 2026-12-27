# Task 13b review: tests and docs

Reviewed against BASE `9c53b50` (uncommitted working tree), 2026-12-27. Read
only; this file is the only one written.

## Findings

### Minor 1. The two route walks can miss a route added in another way

`crates/sekisho-server/tests/audit_coverage.rs:69`,
`crates/sekisho-server/tests/common/mod.rs:107`,
`crates/sekisho-server/tests/audit_keys.rs:138`

`an_audit_key_opens_nothing_else` and `an_auditor_changes_and_reads_nothing_else`
learn the routes from the text of `api/mod.rs`. The guard for what that reader
can't see lists `.nest(`, `.route_service(` and `.fallback(`, and says "the
three other ways a route could be added". There are more:

- `.nest_service("/api/v1/x", svc)` and `.fallback_service(svc)` match none of
  the three strings (`.nest(` isn't in `.nest_service(`). A route added so is in
  neither walk, and all tests pass.
- `.route("/api/v1/x", head(h))`, `options(`, `trace(` and `connect(` are in
  neither `METHODS` nor the list of unread methods, so the reader finds no
  method there and says nothing. It should fail, as it does for `any(`.

None of these is used today, so nothing is missed now. The gap is older than
this task, but two access tests now rest on it. Fix: add the two calls to the
guard, and the four methods to the reader's refused list.

The comment "Every route there is" is also too wide: sign-in's own routes
(`crates/sekisho-auth/src/lib.rs:119`, merged at `app.rs:317`) aren't walked.
"Every route of the API" is what it proves.

### Minor 2. Disabling someone is said to stop "their keys", with no word on audit keys

`docs/people-and-sign-in.md:326`

"Disabling ends their sessions, stops their keys and removes their connected
accounts." Case: an admin's account is taken over; another admin disables it
with `PATCH`. An audit key made from that account goes on reading everyone's
records for up to 365 days. The `PATCH` answer doesn't list such keys, unlike
offboarding, and this section doesn't say so. `docs/audit.md:651` says a key
outlives its maker, but names only offboarding. The behaviour is as decided
(D383); the text should say here that audit keys they made go on, and that
`GET /api/v1/audit-keys` shows them by `created_by`.

### Minor 3. One assertion depends on the walk taking under 60 seconds

`crates/sekisho-server/tests/audit_keys.rs:168`

`assert_eq!(on_the_api.len(), 1, "one row a minute")` comes after more than 100
refusals. They collapse in a 60 s window that starts at the first. If the walk
takes longer, there are two rows and the test fails with nothing broken.
Measured here: 4.9 s for the whole test alone; all nine tests of the file
together took 15.4 s. So it needs a machine many times slower, but the builder's
last run was loaded enough for 8 `PoolTimedOut`. It can only fail wrongly, never
pass wrongly. Asserting that there is at least one row, and that every row has
the same reason, actor and credential, would prove the same without the clock.

## Condition before the commit (not a finding)

`docs/README.md` now lists the auditor's export and the audit key's refusal at
the gateway as proven end to end. The two e2e tests have never run. By reading I
expect them to pass, and they compile, but the sentence is true only once they
have passed in WSL2.

## Observations, not counted

- The API's 409 for a maker disabled between the check and the insert is tested
  in the store only. Through the API it needs a race.
- `bad_token` leaves the key's ID out when the database can't be asked. No test.

## Checked and found right

**Run by me** (Windows, one cargo at a time), all passing:
`sekisho-server` `audit_keys` 9/9, `audit_coverage` 6/6, `people auditor` 2/2,
`--lib config` 18/18; `sekisho-store` `audit_keys` 6/6; `sekisho-core --lib
audit` 5/5. The e2e `audit` test binary was compiled and listed, not run.

**Tests, by reading.** Every test the brief names is there with the assertions
it asks for: the five core tests, the store tests, the auditor's tests, the
audit key's nine, the settings' cases, the coverage list and the two e2e tests.
- The key's walk can't pass on nothing: it needs exactly the three audit routes
  to answer other than 401 and more than 100 refusals, so a 404 or 405 fails it.
- The auditor's walk needs more than 70 admin routes, each with 403 and its
  message.
- `the_token_is_shown_once` first proves that the log is captured.
- The offboarding race is tested both ways.

**The two e2e tests, by reading.** Helpers, statuses, waits and recorded rows
match the hooks (`malformed_credential`, anonymous, routes `model`, `mcp`,
`a2a`). Names are unique, the audit key is revoked and the auditor signs out of
the desk container, so nothing is left that another test reads.

**Docs.** Checked against the code: statuses, codes, fields, the 90 and 365 day
limits, `SEKISHO_AUDITOR_GROUPS`, the filters, who reads what, how reads and
refusals collapse, why an export is cut, the scanner pattern, the OCSF rows,
`audit_keys_made`, the 422 for an agent in an auditor group, the CLI's help and
the upgrade note. I searched `docs/`, `README.md`, the help and code comments
for the old wording ("only an admin reads", "every call needs a session token")
and found none left.
- A script checked 640 relative links and their anchors: none broken. No page
  names a private path, and none holds a token of real shape.
- The "not proven end to end" list has the auditor by a group, expiry,
  replacement and a cut export. I found nothing missing from it for this task.

**The SIEM loop.** The block is the brief's, character for character. I took it
from the page and ran it against a stub: a page, a cut page, a 503, an empty
page, a page, then 401. It stored each record once, asked again with the same
cursor after the cut page and the 503, slept after the empty page, and stopped
with exit 1 at the 401 with the last cursor kept. With a session token in the
file it stopped before sending anything. The key went only in the header.

**Not checked:** the e2e tests against the running stack, and anything in Linux.
The gateway pin's changes ("four fixes") are out of scope and weren't reviewed.

## Counts and verdict

Critical 0, Important 0, Minor 3.

**Approved for tests and docs**, on the condition that both new e2e tests pass
before the commit.
