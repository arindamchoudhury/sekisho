# Task 14 Part B, review: correctness and security

Working tree on `e9ca92e`. I read all the new code and what it calls
(`sekisho-outbound`, `address.rs`, `secret_box.rs`, `audit/mod.rs`, the
shutdown in `main.rs`). I ran no cargo tests. I ran the migration, the claim
query and the two deletions by hand in a database of my own on the shared
PostgreSQL, and dropped it after.

**Critical 0, Important 0, Minor 7. Verdict: approve; the Minors can be fixed
in this change or noted.**

## Findings

### M1. Deleting an endpoint can deadlock with the pruning (question 3: yes, reproduced)
`crates/sekisho-store/src/webhooks.rs:819` (and `:563`, for an environment);
`crates/sekisho-store/src/audit/retention.rs`, `delete_webhook_messages`.

The deletion takes the endpoint's deliveries in the order PostgreSQL scans
them. The pruning takes them message by message. Neither locks them in a
common order first.

Reproduced on 10,000 old messages for 20 endpoints, with the rows stored in a
shuffled order: in 1 of 6 tries the endpoint's deletion got `deadlock
detected`. The API answers that with a 500. Deleting an environment takes the
same path. Nothing is left half done, and a second try works. If PostgreSQL
ends the pruning instead, `in_use` doesn't know `40P01`: `apply_retention`
answers an error and skips `delete_ids` until the next hour.

It needs a pruning that is running at that moment, so it is rare. A fix: have
the pruning lock the endpoints of its messages first (`order by id for share`),
or try the deletion again on `40P01`. Count `40P01` as `in_use` too.

### M2. Many slow receivers with a backlog do delay the others
`webhooks.rs:993` (the oldest due delivery first), `alerts/deliver.rs:28` (8 at
once). `docs/alerts.md` says "a slow one doesn't delay the others".

Case: one replica. Eight endpoints on a dead host each have 100 messages due
at T. A healthy endpoint gets one at T + 1 s. Each time a place is free, the
oldest due message is one of the dead host's. So the healthy one waits until
those 800 first attempts are over: 100 × 15 s, about 25 minutes. One to seven
such endpoints delay nobody, which is what the tests check.

The brief asks for this order. Either say it in the docs, or prefer the
endpoint that was tried least recently.

Related: `run_due` starts at most one message for an endpoint at each look,
since its lease is still held when the loop asks again. A burst of 600 alerts
to one endpoint takes 10 minutes with one replica. "The first comes within
about a second" holds only for an endpoint with nothing waiting.

### M3. The old secret's 24 hours go by the replica's clock, the check by the database's
`webhooks.rs:837` and `:847` write `previous_secret_until` from
`OffsetDateTime::now_utc()`. `webhooks.rs:998` compares it with the database's
time.

Case: the replica that rotates runs 24 hours behind. The old secret stops
signing at once, and the receiver refuses every message until it has the new
one. With a clock a day ahead, it signs for 48 hours. `database_time`'s own
comment gives this reason for not trusting a host's clock. Fix: `now() +
interval '24 hours'` in the statement.

### M4. In Mattermost a name can still call the channel or be a link
`alerts/mod.rs:70` and `docs/alerts.md` ("so that a name can't call a whole
channel or pass for a link", for Slack, Mattermost and Google Chat).

Mattermost's page on incoming webhooks says that `@channel` and `@here` in
`text` notify as in any message, and that the text is Markdown. `chat_text`
escapes only `&`, `<` and `>`. An endpoint named `@channel [Sign in](https://x)`
passes unchanged, notifies everyone and shows a disguised link.

Today only an admin's own endpoint name is in the line. From Task 15 a
person's name can be, and that can come from outside. The brief asks for these
three characters only, so the code does what it says, but the docs' sentence
is wrong for Mattermost. Correct the docs now, and settle the escaping before
Task 15 puts names in.

### M5. An event type it doesn't know stops a replica's sending (question 4: yes)
`webhooks.rs:1064` (`EventType::stored(...)?`), `:87`.

The error undoes the claim, `run_due` ends, and the next look picks the same
endpoint again, since its message is still the oldest. In a rolling upgrade
this ends by itself: a newer replica sends that message, usually within a
second, and the older one goes on. So "until it is upgraded" in the report is
too strong. After a **rollback** nobody can send it, and no webhook goes out at
all until someone edits the database. The same `stored` in `from_row` makes
`GET /api/v1/webhooks` answer 500 for an endpoint that chose such a type, and
`delete_environment` fail.

Nothing can trigger it today: no type is newer. Fix before the first type is
added: let the claim keep the type's text, or end that one delivery as failed.

### M6. A 500 for a URL that can't be opened (question 5: yes)
`api/webhooks.rs:349`, `webhooks.rs:716`.

After `SEKISHO_ENCRYPTION_KEY` changed, `PATCH {"allow_private_network": true}`
answers the general 500, and only the log says why. It is the admin's to
solve, so it should be a 422 on `allow_private_network` that says to give `url`
too. Nothing leaks: the error holds neither the URL nor the key.

### M7. An attempt that was cut off isn't in the log
`webhooks.rs:1027` to `:1044`, `docs/alerts.md` ("`log`: Every attempt").

Case: a replica stops during attempt 1. The delivery then shows `attempts` 2
with one entry in `log`. If the eighth is cut off, the state is `failed` with
no entry that says why; only the server's log does. Add an entry with an
error there, or say it in the docs.

## The builder's other questions

1. **`docs/README.md`'s "proven end to end":** not true yet, since the suite
   never ran. It must not outlive a failed Step 8. I leave the grade to the
   docs reviewer; no behaviour depends on it.
2. **No test for the check when connecting:** no finding. `Outbound::start`
   resolves, judges and pins on every call, and
   `sekisho-outbound/tests/open.rs::the_same_address_checks_apply` tests that
   for `open`. What no test sees is only that `deliver.rs:174` passes the
   claim's own `allow_private_network`. It does. A unit test with a resolver
   that changes its answer would need a new seam.

## Checked and found right

- **Outbox:** `enqueue` writes on the caller's connection only, so it lives and
  dies with the event. `for share` makes it wait for an endpoint being
  disabled or deleted and look again; the other way round, the disabling waits
  and cancels. It can't leave a delivery behind.
- **Leases:** the claim takes the endpoint with `skip locked`, and PostgreSQL
  looks at `claimed_until` again after the lock, so two replicas can't take
  one endpoint. The lease compared is the one read back from the database, so
  no digits are lost. 15 s of sending fits well into 60 s. A crash sends again
  with the same ID; the attempt is counted before it is sent.
- **Late results:** the lease, `attempts` and `pending` are all compared. A
  redelivery, a pause or a lease taken over isn't undone.
- **410:** compares the sealed URL, whose nonce is new at each save, so any
  replaced URL counts as another. Disabling, cancelling and the one record are
  in one transaction.
- **Lock order:** environment, keys, budgets, endpoints, message, deliveries.
  Claiming, finishing, redelivering, disabling and enqueueing all follow it.
  M1 is the only cycle I found.
- **Pruning and redelivery:** both lock the message first, and the pruning
  looks for a waiting delivery again after it. The hold is read under its lock.
- **Schedule:** the gaps, 10 % jitter, `Retry-After` in both forms, the 8 h
  cap and the end after eight. An overlong number can't overflow.
- **Signature:** over the bytes sent, keyed with the decoded bytes, the new
  secret first, a new time at each attempt. The vector is the reference
  library's.
- **Secrets:** 32 random bytes, sealed with AES-256-GCM and a fresh nonce.
  Rotation in one statement, so the oldest goes at once. No `Debug`, error,
  audit record or answer has the URL or a secret. The libraries never log
  below `info`, whatever level an admin sets.
- **SSRF:** no redirect, no proxy. Connections go only to the addresses judged
  in that same call, so DNS can't move them. If any address of a host is
  refused, all are. IPv4 written as a number, mapped, NAT64 and 6to4 forms are
  judged as the IPv4 address. User info is refused twice. Sekisho's **own**
  addresses are checked just before that last lookup, not after it. With
  public addresses that gains nothing, and with `allow_private_network` the
  internal ports speak no TLS while only `https://` is sent. So it is no
  finding.
- **Limits:** the 15 s cover the lookups, TLS and the headers. The body is
  dropped unread, and the connection with it.
- **Routes:** all of them are on the router behind `require_admin`; an auditor
  gets a 403. Another endpoint's delivery is a 404. A page is at most 200.
- **Migration:** applied to a database at `0031` that had budgets. They got
  the default thresholds, and 0, 101 and a null are refused. Older replicas
  can go on writing budgets.
- **Shutdown:** nothing is claimed once it began. What is being sent may be
  cut, and is then sent again after the lease, as the docs say.
- **SQL cost:** with 20 endpoints, 200,000 old and 40,000 waiting deliveries,
  a claim read 148 pages and took under 1 ms, by the partial index. Finding
  the 10,000 old messages took 16 ms and deleting them about 1 s. No index is
  missing.

## Counts and verdict

Critical 0, Important 0, Minor 7. **Approve.** I would fix M1, M3 and M6 now,
since they are small, correct the docs for M2, M4 and M7, and settle M4's
escaping and M5 before Task 15.
