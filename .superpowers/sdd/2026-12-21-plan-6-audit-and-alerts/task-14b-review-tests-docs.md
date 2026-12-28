# Task 14 Part B, code review: tests and public docs

Reviewed: the uncommitted change on `e9ca92e`. Read only. I ran no Rust test
(the builder's runs are on this code). I ran three things of my own: a script
over every link and anchor in `docs/` and `README.md`, the reference signature
computed again in Python, and one SQL experiment in a scratch database on the
shared test server, dropped after.

## Critical

None.

## Important

None.

## Minor: tests

**T1. No test has two replicas claim at the same moment.**
`crates/sekisho-server/tests/webhooks.rs:521` (`two_replicas_deliver_once`),
`crates/sekisho-store/src/webhooks.rs:995`.
The second deliverer runs only after `first.run_due(now).await` returned, so
the first claim is committed. That proves the lease, not `for update skip
locked`. No other test runs two claims together.
Failing case: take `for update skip locked` out of the inner select. I tried
that shape of statement in PostgreSQL 18 with two sessions: the second waits,
then claims the same endpoint too. It would then read the delivery, still
pending, and send it a second time. By reading, every test still passes. The
e2e test would see it only if both replicas tick within the same few
milliseconds. Today's code is right; a break would send messages twice in a
normal install.
Fix: a store test that holds one claim's transaction open (or a row lock on the
endpoint) and asserts that `claim_delivery` answers `None` without waiting.
Minor because delivery is at least once anyway.

**T2. The way from the database to a `chat` or `teams` body, or to a person's
name, is untested.** `crates/sekisho-store/src/webhooks.rs:1060-1069`.
The body tests build a `Message` by hand. Every delivery in
`tests/webhooks.rs` is to a `standard` endpoint with names off. The only other
claim, in `admin_changes.rs`, doesn't look at the message.
Failing case: `claim_delivery` with `person_name: None`, with
`include_person_names: false`, or with `format: WebhookFormat::Standard` fails
no test. A Slack endpoint would then get the `standard` JSON. The switched-off
direction is covered (`no_body_in_the_delivery_log`).
Fix: one server test that enqueues an alert with a person's name to a `chat`
and a `teams` endpoint with names on, and reads what the receiver got.

**T3. The address check at connect time (open question 2).**
`crates/sekisho-server/src/alerts/deliver.rs:154` and `:174`.
The builder is right that passing `true` to `Outbound::open` fails no test.
What it would hide: a host name that answers a public address to `reachable`
and a private one a moment later. `Outbound` itself is tested to refuse a
private address (`sekisho-outbound/tests/open.rs:84`), so only the argument is
uncovered.
Fix without a fake DNS: at a send, leave the private-address rule to `open`
alone and check only "is it Sekisho itself" before it. Then
`private_hosts_need_the_switch_and_metadata_never_passes` covers the argument.

**T4. `a_receiver_that_hangs_delays_no_other` depends on the machine's speed.**
`crates/sekisho-server/tests/webhooks.rs:450-458`.
The hanging receiver's deadline and the time the quick one may take are both
3 s, and the hanging one's log must still be empty when it is read after that.
Failing case: a loaded machine where the poll sees `delivered` at 2.9 s; the
next request finds the cut-off attempt in the log, and the test fails with
correct code. `Holding`, already in this file, gives the same proof without a
race: hold one, see the other delivered, release. A short deadline can then
have its own check.

## Minor: docs

**D1. `docs/README.md:51` says webhooks are proven end to end (open question
1).** The `alerts` suite has never run, so the sentence is untrue when it is
committed and pushed; the suite can only run after the push. I expect the
suite to pass (below), but the page is about what was proven.
Fix: list webhooks under "Not proven end to end" now, and move them in the
commit that follows the green run.

**D2. Nothing says that no delivery over HTTPS was ever made.**
`docs/README.md:83-86`, `docs/alerts.md:90`.
HTTPS is the only way a real install sends. The tests' receivers and the e2e
mock speak plain HTTP, which only the e2e build allows. No crate has a test
with a TLS server. "None of the chat tools was tried live" doesn't tell this.
Fix: add it to the "Not proven" list.

**D3. "Remember each `webhook-id` for at least 24 hours" is too short.**
`docs/alerts.md:167`.
The gaps add up to 23 h 35 min, or 25 h 56 min with the tenth added. With
`Retry-After`, each of the seven gaps can be 8 hours or more: over two days.
Failing case: a receiver does the work but answers after 15 s, each time. It
remembers the ID from the first request for 24 hours. The eighth attempt comes
at 25 h and the work is done twice. The task's text asks for "at least 24
hours", so the design needs the same change.
Fix: "for at least three days", or "for 24 hours after you last saw it".
Line 101's "about a day in all" should add "without a `Retry-After`".

**D4. The advice for a leaked secret gives the wrong reason and leaves out the
step that matters.** `docs/alerts.md:179`.
Someone with the secret forges messages straight to the receiver. Sekisho's
24 hours don't limit that, nor does deleting the endpoint: only the receiver
can stop trusting the secret. "Could use it for 24 hours more" reads as if the
danger ends by itself.
Failing case: the admin adds a second endpoint with a second secret, deletes
the old one in Sekisho, and the receiver still accepts both. The leaked secret
works for ever.
Fix: say to take the old secret out of the receiver at once, whatever is done
in Sekisho. Graded Minor because most receivers hold one secret, which the new
one replaces.

**D5. "A slow one doesn't delay the others" holds for fewer than eight.**
`docs/alerts.md:106`, `deliver.rs:28`.
Failing case: one Sekisho, eight endpoints that hang. A ninth endpoint's
message waits up to 15 s for a place. Fix: say that each Sekisho sends to eight
endpoints at once.

**D6. The `log` row is wrong in two cases.** `docs/alerts.md:139`.
- "Every attempt": one cut off by a stop is counted in `attempts` and isn't in
  `log` (`a_restart_loses_nothing` ends with `attempts` 2 and one entry). An
  admin who sees 2 and one entry will look for a bug.
- "an `error` that says why there was none": a redirect has both a `status` and
  an `error` (`deliver.rs:115`).

**D7. A 410's own message isn't explained.** `docs/alerts.md:109` and `:136`.
The waiting ones are `cancelled`; the one that got the 410 is `failed`, after
one attempt. The page ties `failed` only to the eighth attempt.

**D8. Missing for a receiver's developer.** `docs/alerts.md:146-170`.
There is no example of the check, in code or as numbers. The recipe in words
is right: I followed it by hand and got the reference signature. Two things
are missing for whoever writes it without a library: compare in constant time,
and a sample (secret, ID, time, body, signature) to test against.

**D9. Changing `allow_private_network` alone answers 500 when the URL can't be
opened (open question 5).** `crates/sekisho-server/src/api/webhooks.rs:349`.
Failing case: `SEKISHO_ENCRYPTION_KEY` was changed, then `PATCH
{"allow_private_network": false}`. The answer is an internal error, which tells
the admin nothing, though the fix is known. `docs/alerts.md:182` has the right
steps, so nobody is stuck. Better: a 422 on `url` that says to give it again.

## The other open questions

- **3, the deadlock.** Possible by reading: pruning deletes deliveries by
  message, deleting an endpoint deletes them by endpoint. Both must meet on two
  or more old deliveries of one endpoint in opposite order. Pruning gives up
  after 1 s and runs hourly; the admin can repeat the request, and nothing is
  lost. Not reproduced. I count it as a Minor for the correctness reviewer to
  grade, and not in my totals.
- **4, an older replica and a new event type.** Not a finding now. All five
  types exist already, and `docs/README.md` says that old and new replicas
  together aren't supported. When a later task adds a type, note a second
  effect: `finish_attempt` reads the endpoint's `events`
  (`store/src/webhooks.rs:1110`). An old replica that meets an endpoint which
  chose the new type would send, fail to store the result, and send again
  every minute, up to eight times.

## The e2e suite, traced

I expect both tests to pass.

- **Found by CI.** `alerts` passes the workflow's name check; `make e2e-suites`
  looks for `tests/alerts.rs`, which exists; `all` takes it in by itself.
- **Reachable.** The mock listens on `mock-model:8000` inside and on
  `127.0.0.1:18000` outside. `webhooks::router()` is merged, and `/_…` isn't
  recorded as a provider's request. Its two paths don't clash.
- **Allowed.** Both replicas share `SEKISHO_E2E_PLAIN_HTTP`, the encryption key
  and the database. The mock's address is private, which the switch allows. It
  isn't one of Sekisho's own: those are `sekisho:9080` to `9082` and the public
  URLs.
- **Assertions.** `timestamp` and `occurred_at` are the same stored value in the
  same format. The second attempt comes after 4.5 to 5.5 s, inside the 30 s. The
  key is decoded from base64, and the HMAC is over the raw bytes.
- **What it proves about two replicas** is little (T1): they rarely tick
  together.
- **Note for Task 15.** The tests leave behind whole-install endpoints that take
  every type. Once alerts are sent, later suites on the same stack will queue to
  them. Delete them at the end of each test.

## Checked and found right

- **Tests the brief names:** all exist and test what their names say, but for
  T1. Both sides of the deletion and disabling races really wait for a lock.
  Leases are tested at the microsecond. The log and the database are searched
  for the URL and both secrets, in clear and as hexadecimal, with a check that
  the log was read at all.
- **Independence:** each test has its own database and receivers. The one shared
  thing is the log, and its markers are unique to their tests. Times are passed
  in. `a_redelivery_outlives_the_pruning_it_met` runs the real `redeliver`.
- **Signature:** the vector in `sign.rs` is independent of the code; Python gives
  the same value from the page's recipe.
- **`docs/alerts.md`:** the fields and defaults, the five types, 201, 202 and
  409, `limit` 50 and 200, `before`, the gaps, the 15 s, the 8 h limit, the
  60 s lease, the 24 h of the old secret, the 410 and the replaced URL, pausing,
  the three bodies, `created_by`, the audit events, and the steps after a
  changed encryption key.
- **The other pages:** the routes in `api.md`; the events, the reason, the OCSF
  row, the retention row and the hold in `audit.md`; the egress, the address
  table and the settings in `running.md`; the deletion in
  `environments-and-keys.md`; the clause in `README.md`.
- **Links:** 683 relative links and anchors, none broken. No page names a plan, a
  task or a decision, or links a private note.

## Counts and verdict

Critical 0, Important 0, Minor 13 (4 tests, 9 docs).

**Approved.** Before the commit I would fix D1, D3 and D4, which are a line or
two each, and add the tests of T1 and T2.
