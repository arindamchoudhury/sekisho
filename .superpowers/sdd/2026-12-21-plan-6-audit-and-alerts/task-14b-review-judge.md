# Task 14 Part B, review: the judge

BASE `e9ca92e`, the uncommitted change. Nothing but this file was written in
the checkout.

**Verdict: approve after fixes.** Upheld: 0 Critical, 1 Important, 11 Minor.
Dismissed: 3. No reviewer found a fault that leaks a secret, gives access or
loses a message, and neither did I.

The three reviewers wrote 26 findings; merged, they are 15. P = plan,
C = correctness, T = tests and docs (its T1 to T4 and D1 to D9).

| # | Point | From | Grade | When |
|---|---|---|---|---|
| J1 | The advice for a leaked secret doesn't stop its use | D4 | **Important** (was Minor) | now, and plan text |
| J2 | `docs/README.md` calls webhooks proven end to end; HTTPS was never tried | P1, D1, D2 | Minor | now; back after Step 8 |
| J3 | Pruning and deleting an endpoint can deadlock | P2, C-M1 | Minor | now, and plan text |
| J4 | `PATCH` of the switch alone is a 500 when the URL can't be opened | P3, C-M6, D9 | Minor | now |
| J5 | No test sees which `allow_private` goes to `Outbound::open` | P6, T3 | Minor | now, and plan text |
| J6 | In Mattermost a name can still call the channel or be a link | C-M4 | Minor | now, and plan text (a design choice) |
| J7 | No test has two claims meet | T1 | Minor | now |
| J8 | From the database to a `chat` or `teams` body, or a name: untested | T2 | Minor | now |
| J9 | `a_receiver_that_hangs_delays_no_other` races its own deadline | T4 | Minor | now |
| J10 | "Remember each `webhook-id` for at least 24 hours" is too short | D3 | Minor | now, and plan text |
| J11 | "A slow one doesn't delay the others", "within about a second" | P4, C-M2, D5 | Minor | now (docs) |
| J12 | The delivery log's table is wrong in three cases | P5, C-M7, D6, D7 | Minor | now (docs) |

What I ran: one SQL script in a scratch database on the shared test server,
dropped after, on tables of the same shape. No cargo test. Claims about what a
broken version would do come from reading, unless I say otherwise.

## Upheld

### J1. The advice for a leaked secret (Important; docs, and plan text)

`docs/alerts.md:179`: "don't rotate it: whoever has it could use it for 24
hours more. Add a new endpoint and delete the old one."

**True, and worse than Minor.** Whoever has the secret posts to the
**receiver**, not to Sekisho. What Sekisho signs with has no effect on them: only
the receiver can stop trusting the secret. The page never says so. Followed
word for word ("add", then "delete"), the receiver still takes the forged messages,
and one that was given both secrets for the change takes them for ever. "24
hours more" reads as if it ended by itself.

I looked for a reason to prefer a new endpoint and found none. After a rotation both
signatures are sent, so the receiver can change to the new secret at once and
no message is lost. From that moment the leaked one is worthless. A new endpoint
does the same with more steps and loses the waiting messages and the log.

Important by the brief's grades: steps for a security incident that leave it
open. The brief's own text asks for them, so the builder isn't at fault.

**Fix**, in place of lines 179-180:

```markdown
**If a secret leaked,** whoever has it can send your receiver messages that
look like Sekisho's, for as long as the receiver takes that secret. Nothing in
Sekisho ends that. Give the endpoint a new secret, and at once put it in the
receiver **in place of** the leaked one: don't keep both. No message is lost,
since Sekisho signs with both for the 24 hours.
```

Test: none, it is text.

### J2. "Proven end to end" (Minor; docs)

`docs/README.md:51-53` and `:83-86`. True: the suite was only compiled, and by
D386 it can't run before the push. The global constraints want this list
honest. Also true: every receiver in the tests is `http://`, while a real
install sends only over `https://`.

**Fix.** Take out "So are [webhooks](alerts.md) … after a failure." Replace the
clause "a [webhook's later attempts] … none of which was tried" by:

```markdown
[webhooks](alerts.md) (proven inside Sekisho only, with receivers that speak
plain HTTP: no message was sent over `https://`, and no real chat tool was
tried);
```

**After Step 8 passes,** in the as-built commit: put the first sentence back,
and make the clause "a [webhook's later attempts](alerts.md#attempts), its 410,
its new secret and its refused addresses (proven inside Sekisho only), a
webhook over `https://`, and any real chat tool;".

### J3. The deadlock (Minor; code, and plan text)

`crates/sekisho-store/src/audit/retention.rs:228-257` against
`crates/sekisho-store/src/webhooks.rs:816` and `:552`. True. Two reviewers reproduced it
apart from each other. I checked its cause: pruning takes the messages and
deliveries of an endpoint that another transaction has locked for deletion. That breaks the
order the file's own head states ("then endpoints, then an outbox row, then
deliveries"). Minor stands: an hourly job must meet a deletion, the answer is a
500, nothing is lost, and a second try works. A charge can't be the victim: it
only adds rows.

**Fix:** pruning takes the endpoints first. In `delete_webhook_messages`,
after `deleting()`:

```rust
// The endpoints first, as everywhere: deleting one takes the same
// deliveries in another order.
sqlx::query("select 1 from webhook_endpoints order by id for share")
    .execute(&mut *tx)
    .await?;
```

`for share` lets charges and redeliveries go on, and a claim skips the endpoint
for that moment. I tried it: against a locked endpoint, pruning now ends at its own 1 s
lock timeout, which `in_use` reports as busy. `40P01` then needs no case in
`in_use`, and neither deletion changes. Nothing that holds an endpoint asks
for the settings' lock, so no new cycle appears.

**Test** (`tests/retention.rs`),
`the_delivery_log_waits_for_an_endpoint_that_is_deleted`: one old `delivered`
message; a transaction holds `select 1 from webhook_endpoints for update`;
`apply_retention(APRIL)` answers `busy == ["webhook_outbox"]` and
`webhook_messages == 0`, and `messages_left` is unchanged. After the rollback a second
run deletes 1. As built, the first run deletes it.

### J4. The 500 (Minor; code)

`crates/sekisho-server/src/api/webhooks.rs:347-350`,
`crates/sekisho-store/src/webhooks.rs:716-729`. True. The reviewers differ on
the field. Take `allow_private_network`: the request has only that one, and the
same call blames it when the stored URL leads somewhere private.

**Fix,** in `webhook_url`, in place of the `Decode` error:

```rust
open_url(secret_box, &sealed).ok_or_else(|| {
    let message = "the URL can't be opened with SEKISHO_ENCRYPTION_KEY; give `url` too";
    StoreError::Validation(vec![FieldError::new("allow_private_network", message)])
})
```

Say in its doc comment that it is a Validation then. **Test:** in
`an_unreadable_secret_sends_nothing`, in the `url_sealed` round before the URL
is given again: `refused(&hooks.patch(id, json!({"allow_private_network":
true})).await, "allow_private_network")`, and the message has
`SEKISHO_ENCRYPTION_KEY`.

### J5. The switch at connect time (Minor; one line, and plan text)

`crates/sekisho-server/src/alerts/deliver.rs:154` and `:174`. The code is right.
C says no finding, P and T say a gap. I side with them: this argument is all
that stops a host whose DNS answer changes between the two lookups, the
builder broke it, and nothing failed. No new seam is needed.

**Fix:** at a send, leave the rule for private addresses to `open`, which
judges the very addresses it connects to:

```rust
// Whether it may be private is `open`'s to say, below: it judges the
// addresses it connects to.
reachable(url, true, &self.own).await?;
```

Nothing is weaker: `open` runs the same `resolve_checked`, and metadata
addresses are refused with `true` as well. **Test:**
`private_hosts_need_the_switch_and_metadata_never_passes`, as it is, then
fails when `open` gets `true`. Confirm that once by breaking it.

### J6. Names in Mattermost (Minor; code, docs and plan text; a design choice)

`crates/sekisho-server/src/alerts/mod.rs:70`, `docs/alerts.md:81-82`. True.
Mattermost's page on incoming webhooks says that `text` is Markdown, and that
`@channel` and `@here` notify "like you would in other Mattermost messages".
The three escaped characters stop neither. The code does what the brief says; the
brief's reason for it ("so a name can't call a channel or disguise a link") fails for
one of the three tools it names.

Minor, because today only an admin's own endpoint name is in the line. From
Task 15 names from outside can be.

**Recommended (our call): fix the code now,** since every line already passes
this one function. A zero-width space shows nothing in any of the tools, while a
backslash would show in Slack:

```rust
.replace('@', "@\u{200b}")
.replace("](", "]\u{200b}(")
```

Update the doc comment: the first three are Slack's and Google Chat's marks,
the last two Mattermost's. Docs, in place of "The characters … for a link.":

```markdown
The characters `&`, `<` and `>` are escaped as Slack asks, and an `@` and the
`](` of a Markdown link get an invisible character, so that a name can't call a
whole channel or pass for a link.
```

**Test:** `a_chat_body_is_one_text_that_calls_nobody`, with an endpoint named
`@channel [Sign in](https://x)`: the text has neither `@channel` nor `](`. The
`teams` test stays: a text run reads no markup.

If the controller would rather wait for Task 15, the docs must say now that in
Mattermost a name can still do both.

### J7. Two claims at once (Minor; test)

`crates/sekisho-server/tests/webhooks.rs:521`. True, and tried: without `for
update skip locked`, two sessions both claimed the same endpoint; with it, the
second got nothing. `two_replicas_deliver_once` runs the second after the first
committed, so it proves the lease. That is the test the brief asks for. Minor:
the code is right, and a break would send twice, which receivers must bear anyway.

**Fix** (`crates/sekisho-store/tests/webhooks.rs`),
`an_endpoint_being_claimed_is_passed_over`: one test event; a transaction holds
`select 1 from webhook_endpoints for update`;
`tokio::time::timeout(5 s, w.nothing_due(now))` must end in time; after the
rollback, `w.claim(now)` gets the delivery. Without `skip locked` it waits, and
the test fails.

### J8. The stored format and name (Minor; test)

`crates/sekisho-store/src/webhooks.rs:1060-1069`. True: every delivery in the
server's and store's tests is `standard` with names off, and the claim in
`admin_changes.rs` never looks at its message. A claim that always said
`Standard` would pass every test.

**Fix** (`crates/sekisho-server/tests/webhooks.rs`),
`a_chat_and_a_card_reach_their_receivers`: a `chat` and a `teams` endpoint with
`include_person_names`, one `enqueue` with a person's name, one `send_now`. The
first got an object with `text` alone, the second a card
(`attachments[0].contentType`), and both have the name. It must fail with
`WebhookFormat::Standard`, `person_name: None` or `include_person_names: false`
in the claim.

### J9. The hanging receiver's test (Minor; test)

`crates/sekisho-server/tests/webhooks.rs:450-458`. True: the quick one may take
until just before 3 s, and the empty log of the other is read after that, when its own 3 s may
be over.

**Fix:** use `Holding` for the slow one and `hooks.deliverer()`. Wait for
`arrived()`, wait up to 5 s for the quick one to be `delivered`, check that the
slow one's log is empty, release, `idle()`. Move the deadline to a test of its
own, `a_receiver_that_hangs_is_cut_off`: `hangs` with a deadline of 200 ms;
`pending`, no status, "no answer within 200ms". The suite gets about 3 s
shorter.

### J10. How long to remember an ID (Minor; docs, and plan text)

`docs/alerts.md:167`. True. The gaps alone are up to 25 h 56 min. With
`Retry-After` they can be 5 × 8 h + 2 × 8 h 48 min = 57 h 36 min. Minor: the receiver
must have done the work and lost its answer first, and what comes twice is an alert.

**Fix:** "4. **Remember each `webhook-id` for at least three days**, and do
nothing for one you have seen: the last attempt can come more than two days
after the first." Keep the sentence about an admin.

### J11. Slow receivers and bursts (Minor; docs)

`docs/alerts.md:99` and `:106`; `deliver.rs:28`; the claim's order at
`store/src/webhooks.rs:993`. True on both points: eight hanging endpoints with
a backlog take every place, and one endpoint gets one message at each look,
so about one a second. The brief asks for both. Changing the order needs a
new column and isn't worth it now.

**Fix:** "The first comes within about a second" gets ", if nothing else waits
for that endpoint". Lines 106-107 become:

```markdown
One endpoint gets one message at a time, so a burst goes out at about one a
second from each Sekisho. Each Sekisho sends to eight endpoints at once: a slow
one doesn't delay the others, but eight that don't answer do.
```

### J12. The delivery log's table (Minor; docs)

`docs/alerts.md:109`, `:136` and `:139`. All three are true: an attempt that a stop cut off counts
in `attempts` and isn't in `log` (`a_restart_loses_nothing`); a redirect has a
status and an error (`deliver.rs:115`); a 410's own message is `failed` after
one attempt (`a_410_disables_the_endpoint`). No entry has to be written for the cut-off one:
Sekisho doesn't know what came of it.

**Fix:**
- `attempts`: "How many were begun. A redelivery begins again at 0. One that
  was cut off because Sekisho stopped counts, and isn't in `log`".
- `log`: "Every attempt that ended, …, the answer's `status`, an `error` when
  no answer came or it was a redirect, and `duration_ms`".
- Line 110: "The message that got the 410 has failed, and the waiting ones are
  cancelled."

## Dismissed

- **C-M3, the replica's clock in `rotate_webhook_secret`.** The failing case
  needs a host whose clock is a day wrong. Every end in the store is set by the
  host's clock (audit keys, sign-in codes, setup links, consents), so such a
  host is broken well before this. The usual skew takes seconds off 24 hours.
  `previous_secret_until` is answered, so the admin sees the end that counts.
  `database_time`'s warning is about **deleting** by a wrong clock.
- **C-M5 and question 4, an unknown event type.** Not reachable: all six types
  are in this version, and Task 15 adds none. Old and new replicas together are
  documented as unsupported. The effect described is right, so keep a note for
  whoever adds a type (below).
- **D8, an example and a constant-time comparison.** No failing case. The page
  says to use a Standard Webhooks library and links the specification, which
  has both. A sample secret in the docs would also set off secret scanners,
  which is why `sign.rs` splits its own.

P's remark that turning the switch off is refused while the URL is private
isn't a finding, as P says: the 422 names the address.

## The builder's questions

1. A finding: J2. 2. A finding, with a one-line fix: J5. 3. Real: J3. 4. Not
now; a note. 5. A finding: J4.

## What I looked for beyond the reports

Nothing serious was missed. I read for: an alert lost or doubled between
`enqueue`, a claim, a pause and a deletion; a lease that outlives its send; a
410 on a replaced URL; the URL or a secret in an answer, log, record or
`Debug`; a route outside `require_admin`; the claim's subquery after a lock;
locks taken against the order (J3 is the only one); migration `0032` on
existing budgets. All hold.

For the commit: `crates/sekisho-testkit/src/audit.rs` belongs in its paths,
though the brief doesn't list it.

## Later, not in this commit

- **Task 15:** the e2e tests leave endpoints for the whole install behind.
  Once alerts are sent, later suites on that stack queue to them. Delete them
  at each test's end.
- **As-built commit:** J2's second half, after Step 8.

## Text for the controller

In the plan, Task 14 Part B (and `task-14b-brief.md`, if it is kept in step):

1. Step 6, for receivers (J10): "keep each `webhook-id` for at least three
   days, since one can come twice, and more than two days later with
   `Retry-After`".
2. Step 6, for admins (J1): "after a leaked secret, rotate and at once put the
   new one in the receiver **in place of** the old: only the receiver can stop
   trusting it", in place of "after a leaked secret, the old one signs for 24
   hours more, so make a new endpoint and delete the old".
3. The store, locks (J3): "environment, budget or entry, then endpoints, then
   outbox rows, then deliveries, the deletion of old messages too".
4. The routes, "Each send checks the last two again" (J5): add "; there the
   rule for private addresses is `Outbound::open`'s, which judges the addresses
   it connects to".
5. The bodies (J6): "escapes `&`, `<` and `>`, and puts a zero-width space
   after `@` and between `]` and `(`, which Mattermost reads as mentions and
   links, so a name can't …".
6. Task 15, a line: "**Left by Task 14:** the `alerts` e2e tests delete their
   endpoints at the end."
7. The plans index, for a later plan: "Whoever adds a webhook event type:
   `EventType::stored` refuses one it doesn't know, and `claim_delivery` then
   sends nothing at all, `GET /webhooks` and `finish_attempt` fail. Make an unknown type
   end that one delivery first."

In the design, 9.6, "formats and repeats" (D363), after "Google Chat;" (J6,
our call, 2026-12-28): "names in it are defused, so that none calls a channel
or passes for a link;". Then run the `auditing-sekisho-docs` skill.

## Counts

Upheld: Critical 0, Important 1, Minor 11. Dismissed: 3. **Approve after
J1 to J12.** Each is small. J1 and J2 must be in this commit, since they are
about what it tells people.

## Re-check of fix round 1

**Verdict: approved for commit.** J1 to J12 are resolved. No new finding, and
nothing is left open for this commit.

I applied the reviewed package to a copy of `e9ca92e` outside the checkout and
compared it with the working tree: in `crates/`, `docs/` and `README.md` only
the nine files of `task-14b-fix-1.diff` differ.

| # | Now | Where, and what I checked |
|---|---|---|
| J1 | Resolved | `docs/alerts.md:182-186`: says that only replacing the secret in the receiver ends it |
| J2 | Resolved | `docs/README.md:46-51` no longer names webhooks as proven; `:82-84` says plain HTTP only, no `https://`, no chat tool. The second half waits for Step 8 |
| J3 | Resolved | `store/src/audit/retention.rs:232-236`, before the messages' lock. A timeout there is reported as busy, like the others |
| J4 | Resolved | `store/src/webhooks.rs:715-729`. Its one caller is `server/src/api/webhooks.rs:349`, so nothing else changes. The message quotes no URL |
| J5 | Resolved | `server/src/alerts/deliver.rs:154-156`; `open` still gets the claim's switch (`:171-179`). Saving still uses the real switch |
| J6 | Resolved | `server/src/alerts/mod.rs`, `chat_text`; `docs/alerts.md:79-83` says the same. The `teams` text is unchanged |
| J7 | Resolved | `store/tests/webhooks.rs`, `an_endpoint_being_claimed_is_passed_over` |
| J8 | Resolved | `server/tests/webhooks.rs:602-645`. The other direction, a name sent though names are off, was covered already (`no_body_in_the_delivery_log`) |
| J9 | Resolved | `server/tests/webhooks.rs`, `a_receiver_that_hangs_delays_no_other` and `a_receiver_that_hangs_is_cut_off` |
| J10 | Resolved | `docs/alerts.md:169-172` |
| J11 | Resolved | `docs/alerts.md:99-100` and `:107-109`; fits `AT_ONCE` and the claim |
| J12 | Resolved | `docs/alerts.md:111-113`, `:139`, `:141` |

**Do the new tests prove their point?** Yes, by reading, and the builder saw
each named break fail.
- J3: without the new lock the first run finds nothing locked and deletes the
  message. With it, the 1 s lock timeout always ends the wait, since the test
  itself holds the lock.
- J5: the send with the switch off is refused by `open` alone now, so the
  existing test sees a wrong argument there.
- J7: without `skip locked` it waits and the 5 s limit ends it; without any
  lock it claims. As built it doesn't wait.
- J8: both formats differ from `standard`, and both lines have the name.

**Do they depend on timing?** Not in a way that matters. J9's first test has a
held receiver, 5 s for the quick one and a deadline of 10 s for the held one.
Its second gives the same result however slow the machine is. J7 fails wrongly
only if one query takes 5 s.

**The controller's texts** (`git diff -- .private`, and the brief): all eight are
in and say what the code does. The plan no longer has the old advice on a leaked
secret or the 24 hours for IDs.

**What I ran,** on Windows, on the shared PostgreSQL, one cargo at a time:
- `sekisho-store`, `--test webhooks --test retention`: 16 and 15 passed.
- `sekisho-server`, `--lib alerts`: 9 passed; `--test webhooks`, three times:
  30 passed each time, about 7 s.
- The two new store tests and `a_redelivery_outlives_the_pruning_it_met`, five
  more times: all passed.

I didn't repeat the builder's breaks, clippy or the full crates. The e2e suite,
Linux and TLS stay untried until Step 8, as the docs say.
