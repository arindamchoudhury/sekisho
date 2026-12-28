# Task 14 Part B, review: the plan and decisions

BASE `e9ca92e`, uncommitted working tree. I compared the code with
`task-14b-brief.md` line by line, and with `global-constraints.md`, D362, D363
and the design's sections 9.3, 9.6 and 10. I read the code itself, not only the
builder's report.

**Verdict: approve. 0 Critical, 0 Important, 6 Minor.**

I ran no cargo tests: every claim about a test comes from reading it. I ran one
experiment of my own, in a scratch database on the shared PostgreSQL (Minor 2).
The database is dropped again.

## Findings

### Minor 1. `docs/README.md` says webhooks are proven end to end; nothing has proven it

`docs/README.md:51-53`. The `alerts` suite was only compiled. The plan runs it
after the commit and the push (Step 8), so the sentence is untrue from the commit
until then, and for good if the suite fails. `global-constraints.md` asks that the
"not yet proven end to end" list be honest. The same thing was found in Task 13b.

The list of what isn't proven (lines 83-86) also leaves out a delivery over
`https://`. The e2e receiver is `http://mock-model:8000`, and so are the server
tests' receivers. `https://` is the only scheme a real installation can use.

Fix: keep webhooks in the "not proven" list in this commit, and move them in the
as-built commit after Step 8 passes. Add "over TLS" to what stays unproven.

### Minor 2. Pruning breaks the one lock order, and an admin's deletion can fail

`crates/sekisho-store/src/audit/retention.rs:228-257`, against
`crates/sekisho-store/src/webhooks.rs:816-826` and `:552-568`. The brief says
locks go "endpoints, then deliveries" everywhere. Pruning locks messages, and its
cascade then locks deliveries without their endpoint. Deleting an endpoint
cascades to the same rows in the table's physical order.

Those orders differ whenever an older delivery was written last, which is what a
retried delivery is.

I reproduced it with the migration's real tables and the same kind of statements,
typed by hand (not through the Rust functions):

- one endpoint with three old deliveries, the older two updated last;
- a third session held the middle row for a second, to line the two up;
- the deletion got `deadlock detected`, and pruning got its lock timeout.

So the admin gets a 500 from `DELETE /api/v1/webhooks/{id}` or from deleting an
environment. Nothing is lost, and a repeat works. Pruning runs once an hour, so
this is rare. No charge is affected: a charge only adds rows.

Fix: in both deletions, lock the endpoint's old messages in ID order before the
endpoint goes (after the endpoint, as `redeliver` does); or prune with `skip
locked` on the deliveries.

### Minor 3. `PATCH` of `allow_private_network` alone answers 500 when the URL can't be opened

`crates/sekisho-server/src/api/webhooks.rs:347-350`, through
`crates/sekisho-store/src/webhooks.rs:716-729`. State: `SEKISHO_ENCRYPTION_KEY`
was changed. Request: `{"allow_private_network": false}`. Answer: 500 with no
reason. The delivery log explains this same state well ("give it again").

It should be a 422 on `allow_private_network` that says to give the URL again.

Related, and as the brief asks, so not a finding: turning the switch off is
refused (422) while the stored URL leads to a private host. `docs/alerts.md`
doesn't say so. One sentence would help: give a new URL with it, or turn the
endpoint off.

### Minor 4. "A slow one doesn't delay the others" is true only below eight slow ones

`docs/alerts.md:106-107`; `crates/sekisho-server/src/alerts/deliver.rs:28,83-90`;
the claim's order at `crates/sekisho-store/src/webhooks.rs:993`.

Case: one replica, and eight endpoints on a host that takes connections and never
answers, each with several waiting messages. All eight places are taken for 15
seconds at a time. The claim takes the oldest due message first, so the slow
endpoints' older messages win the places again. A healthy endpoint with a newer
message waits until those have each had an attempt.

The code is what the brief asks for (eight at once, oldest first), and the test
it names has one hanging receiver. Only the sentence promises too much. Say "up to
eight at once from each Sekisho", or leave it out.

### Minor 5. The delivery log's `error` is described wrongly for a redirect

`docs/alerts.md:139` says `error` "says why there was none", meaning no answer.
A redirect has both a `status` and an error, "redirects aren't followed"
(`deliver.rs:115-118`, checked by `a_redirect_is_a_failure`).

### Minor 6. No test sees which `allow_private` a send passes to `Outbound::open`

`crates/sekisho-server/src/alerts/deliver.rs:174`. If that argument became
`true`, a host that resolves to a public address for `reachable` and to a private
one a moment later would be reached with the switch off. No test would fail. See
question 2.

## The builder's five questions

1. **`docs/README.md`:** a finding, Minor 1.
2. **The check at connect time:** a test gap, Minor 6, not a fault in the code.
   The code passes the right value. `Outbound` resolves, checks and connects only
   to what it checked, and its own refusal is tested in
   `crates/sekisho-outbound/tests/open.rs:84`. Only the flag passed to it is
   untested.
   One limit to know of: the check for Sekisho's own addresses is not repeated on
   the addresses `Outbound` connects to. With `allow_private_network` on, DNS that
   changes between the two lookups could lead to Sekisho itself. The brief asks
   for the check before each send, and that is built. Changing `sekisho-outbound`
   is ruled out by the brief.
3. **The deadlock:** real and reproduced, Minor 2.
4. **An older replica and an unknown event type:** not a finding. All six types
   are in this version's enum, and Task 15 adds none. Old and new replicas running
   together is documented as unsupported. Newer replicas go on sending. Remember
   it when a seventh type is added.
5. **`PATCH` and 500:** a finding, Minor 3.

## The builder's deviations

- `Deliverer` also holds the `SecretBox`, and has `run_due_while`: needed. The
  second is how "claims nothing once shutdown began" is met.
- `{"status": 410}` on `webhook.disabled`: harmless, documented in
  `docs/audit.md`, holds nothing secret. Keep it.
- `a_receiver_that_hangs_delays_no_other` waits out 3 s: it is a deadline, not a
  schedule, so it doesn't break the brief's rule.
- `format` may be left out: the brief gives the column that default. Fine.
- `webhook.` in the testkit's `CHANGES`: a file outside the brief's list, and
  right. **Add `crates/sekisho-testkit/src/audit.rs` to the commit's paths**,
  since commits here are made by path.
- Not listed by the builder, all harmless: an index on `environment_id`; a check
  that the previous secret and its end go together; repeated event types are
  stored once; errors in the log are cut to 300 characters; a `PATCH` that changes
  nothing writes no record.

I found nothing built that goes beyond this.

## Checked and found as written

- **Migration `0032`:** every table, column, default, check, cascade and index;
  `events` and `environment_id` as specified; `thresholds` 1 to 100 with no null;
  `alerts_sent` and its key. `spend` is never pruned by age, so `alerts_sent`
  isn't either. IDs of the three tables come from `now_v7`.
- **`EventType`:** six names, five to choose, 422 on `events` for another.
- **`enqueue`:** the filter, `order by id for share`, nothing written with no
  endpoint. No caller outside tests yet, as planned.
- **`claim_delivery`, `finish_attempt`:** the 60 s lease, `skip locked`, attempts
  counted at the claim, the lost eighth, the lease compared, `attempts` and
  `pending` compared, the attempt's row kept after a redelivery.
- **How deliveries end:** 2xx, eighth attempt, 410, disabled; the endpoint stays
  on after `failed`; a 410 for a replaced URL counts as a plain failure; enabling
  brings nothing back.
- **`delete_environment`:** environment, keys, budgets, then endpoints, so it
  waits for a charge in the right order; one record each, `no_environment`.
- **Retention:** usage days, pending kept, through `deleting()`, not recorded.
- **Routes:** all under `require_admin`; 201, 202, 204, 404, 409, 422; `limit` 50
  and 200; `environment` can't be patched; the answer's fields; the URL is never
  answered, the secret only by `POST` and `rotate-secret`.
- **The URL's checks:** scheme, host, user info, fragment, a query allowed, own
  addresses, `resolve_checked`, at saving and again at each send. Plain HTTP only
  with `allow_plain_http`; the switch doesn't open it.
- **Audit:** the five events, `Writer::By` for `webhook.disabled`, `Nothing` with
  the brief's exact words, `WebhookRecord`'s eight fields, `url_replaced` never
  compared, `secret_replaced`.
- **Bodies and signature:** the three bodies as given; control characters to
  spaces; one escaping function for `chat`; a person's name only by opt-in;
  `{id}.{ts}.{body}`, the new secret first, the key's bytes, this attempt's time,
  the bytes signed are the bytes sent.
- **Schedule:** 0, 5 s, 5 min, 30 min, 2 h, 5 h, 8 h, 8 h, each 10 % either way;
  `Retry-After` in seconds or as a date, up to 8 h, never an extra attempt.
- **Delivery:** 15 s, eight at once, every second on the database's clock, no
  redirect, the body dropped unread, no connection held.
- **The receiver:** every answer the brief names; merged in the mock.
- **Tests:** all 34 named tests exist under their names, 32 to run and 2 e2e. I
  read them, and they check what their names say.
- **D362, D363, 9.3, 9.6, 10:** no contradiction. Severity, one alert per window,
  and alerts in the audit are Task 15's.
- **Constraints:** no new crate or dependency, `sekisho-outbound` untouched, LF in
  the four new files I checked, no earlier migration changed.
- **Docs of Step 6:** every point is there, but for Minor 1, 4 and 5.

## Not checked

The e2e suite, Linux, a delivery over TLS and any real chat tool. The builder's
run of 997 tests and its 21 broken behaviours are its own claims; I didn't repeat
them.

## Counts

Critical 0, Important 0, Minor 6. **Approve;** Minor 1 is best settled before the
commit, since it is about what the commit says.
