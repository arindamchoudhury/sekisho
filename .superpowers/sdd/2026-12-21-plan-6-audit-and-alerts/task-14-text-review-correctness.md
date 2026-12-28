# Task 14 text review: correctness and security

Text reviewed: "### Task 14: Webhooks (D362, D363)" at `fa87375`. Nothing was
built or run. The Standard Webhooks spec was fetched today (last changed
2026-11-18, `3d65b182`). ACH and Obot were not read for this angle: the
plan's rule-7 table says ACH has no webhooks and Obot's are MCP filters, and I
did not check that again.

## Critical

None. The Important findings below are all settled by text; none exposes data
that is live today.

## Important

### I1. `webhook_deliveries` can't be both the retry state and the log

**Text:** "`webhook_deliveries (… attempt smallint, next_attempt_at, status
…, error …, duration_ms, delivered_at)`, unique `(endpoint_id, outbox_id)` per
delivery chain", with "the log keeps status, duration and a one-line error"
and "`POST …/deliveries/{delivery}/redeliver`".

**Failing case:** if a row is an attempt (as `attempt`, `status` and
`duration_ms` say), the second attempt's insert breaks the unique constraint.
If a row is the chain (as the constraint says), each retry overwrites the last
status and error, so the log of a receiver that answered 500, 500, 200 shows
one 200; and a redelivery must erase the row it repeats, since a second row
for the pair is refused. There is also no state for "given up": a row whose
eighth attempt failed looks like one that waits, unless `next_attempt_at` is
read as a hidden flag. `webhook_id text` repeats `outbox_id` ("`webhook-id` is
the outbox row's ID").

**Proposed:**
> `webhook_deliveries (id uuid primary key default uuidv7(), endpoint_id uuid
> not null references webhook_endpoints on delete cascade, outbox_id uuid not
> null references webhook_outbox on delete cascade, state text not null check
> (state in ('pending','delivered','failed','cancelled')), attempts smallint
> not null default 0, next_attempt_at timestamptz, claimed_until timestamptz,
> claim uuid, created_at, finished_at, unique (endpoint_id, outbox_id))`: one
> row for each event and endpoint, the retry state;
> `webhook_attempts (id uuid primary key default uuidv7(), delivery_id uuid
> not null references webhook_deliveries on delete cascade, started_at,
> status smallint null, error text null, duration_ms integer, manual
> boolean)`: the log, one row for each attempt. `next_attempt_at` is null
> unless `state = 'pending'`; a partial index on `(next_attempt_at) where
> state = 'pending'`. `webhook-id` is `outbox_id`; there is no column for it.
> Redeliver sets a finished delivery back to `pending` with `attempts = 0`,
> due now; its attempts stay in the log. One that is still pending becomes due
> now.

### I2. Nothing says who turns an outbox row into deliveries, and the outbox lacks what that needs

**Text:** "`webhook_outbox (id uuid, event_type, payload jsonb, created_at)`",
and Task 15's "An endpoint receives an alert when its `events` include the
type (empty means all) and, if it names an environment, the alert is about
it."

No step inserts into `webhook_deliveries`. Two implementers would differ (in
the event's transaction, or in the loop), and the obvious loop is wrong:

- "outbox rows with no delivery for this endpoint" sends a **new endpoint the
  whole history**. The outbox has no "fanned out" mark to prevent it.
- `webhook.test` for one endpoint has no target column, so the fan-out sends
  it to **every** endpoint whose `events` is empty.
- The environment rule can't be applied: the outbox has no environment
  column, and Task 15 only promises "environment" somewhere in `data`.
- `include_person_names` differs by endpoint, but one `payload` serves all. A
  name in `payload` reaches endpoints that did not opt in; a name left out
  can't be added for those that did.

**Proposed:**
> `webhook_outbox (id uuid primary key default uuidv7(), event_type text not
> null, environment_id uuid null, payload jsonb not null, person_name text
> null, created_at timestamptz not null)`. `payload` never holds a person's
> name; `person_name` does, and the body takes it only for an endpoint with
> `include_person_names`. `queue_alert(&mut tx, &Alert)` in
> `sekisho_store::webhooks` inserts the outbox row and, by one `insert …
> select` in the same transaction, a delivery due now for each endpoint that
> is enabled, whose `events` is empty or holds the type, and whose
> `environment_id` is null or the alert's. So an endpoint gets only what
> happens after it is made. An alert about no environment goes only to
> endpoints for the whole install. `webhook.test` inserts its outbox row and
> one delivery, for that endpoint alone, whatever its `events`.
> Tests: `a_new_endpoint_gets_no_old_events`,
> `a_test_reaches_only_its_endpoint`,
> `an_environments_endpoint_gets_only_its_alerts`,
> `a_name_is_sent_only_to_an_endpoint_that_opted_in`.

### I3. `FOR UPDATE SKIP LOCKED` as written holds a transaction across the HTTP call

**Text:** "Delivery: one replica at a time per row (`FOR UPDATE SKIP
LOCKED`), … with a 15 s deadline".

The row lock lasts as long as its transaction, so "one replica at a time per
row" by this alone means a transaction open for up to 15 s:

- it holds one of the pool's 20 connections, which the API, the hooks and
  sign-in share (`crates/sekisho-store/src/lib.rs:95-110`; the comment at
  `:133-135` explains why charges are limited to a quarter);
- PostgreSQL ends a transaction idle for 60 s (`lib.rs:117`,
  `idle_in_transaction_session_timeout`). A batch of five hanging receivers
  sent one after another in one transaction passes that; the session ends,
  every result is lost, and the ones already sent go out again;
- a crash between send and record rolls the attempt back, so a payload that
  crashes the process is retried forever, uncounted.

The code already has the right pattern: `claim_due_source` commits a
`claimed_until` lease chosen with `for update skip locked`
(`crates/sekisho-store/src/catalog/sources.rs:527-545`). The schema has no
column for one.

**Proposed:**
> A replica claims a due delivery in one short statement: `update … set
> claimed_until = now() + interval '60 seconds', claim = $new, attempts =
> attempts + 1 where id = (select … where state = 'pending' and
> next_attempt_at <= now() and (claimed_until is null or claimed_until <
> now()) order by next_attempt_at limit 1 for update skip locked) returning
> …`, by the database's clock. No transaction or connection is held while it
> sends. The result is written only `where id = $1 and claim = $2`, with the
> attempt's row, in one transaction; if that matches nothing (deleted,
> cancelled, or claimed again) only a debug line is logged. A crash after the
> send means a second send after the lease with the same `webhook-id`:
> delivery is **at least once**, and `docs/alerts.md` says so. An attempt is
> counted when it is claimed.
> Tests: `two_replicas_deliver_once` (no crash),
> `a_claim_left_behind_is_taken_after_its_lease`,
> `no_connection_is_held_while_sending` (a pool of 2, a receiver that hangs,
> and a store read that still answers).

### I4. One hanging receiver delays every other endpoint

**Text:** the delivery loop in `app.rs`, with no tick, concurrency or order
given; the existing loops all work one item at a time.

**Failing case:** a receiver that hangs costs 15 s an attempt. With 40 alerts
due for it (a day-window reset over 40 budgets), a sequential loop spends 10
minutes on it while a critical `budget.exhausted` for a healthy endpoint
waits; `order by next_attempt_at` puts the older, failing rows first. The
existing code met the same problem before: `start_tool_probes` has a task of
its own because "a server that hangs costs 30 s, which must not delay the
checks" (`crates/sekisho-server/src/app.rs`). The schedule's 5 s step also
needs a tick of a second or two, which the text never says.

**Proposed:**
> `start_webhook_delivery` runs in its own task, ticks every 1 s and sends at
> most 8 deliveries at once per replica, and at most one at a time for each
> endpoint across replicas: the claim skips an endpoint that has another
> delivery with a live lease. Due rows are taken by endpoint in turn, not all
> of one endpoint's first. It takes no new claim once shutdown has begun.
> Test: `a_hanging_receiver_does_not_delay_another`.

(The claim's "no other live lease for the endpoint" check races between two
replicas; locking the endpoint row `for no key update skip locked` in the same
statement closes it. If the plan would rather not promise one at a time per
endpoint, say so.)

### I5. `Outbound::send` turns a delivered webhook into a failure

**Text:** "`crates/sekisho-outbound/src/lib.rs` (callers may pass a deadline
under 30 s)"; "2xx is delivered"; "410 disables the endpoint"; "never a body".

`send` reads the whole body inside the deadline, and answers `Err("the answer
is larger than {limit} bytes")` when it is over `limit` (`lib.rs:130-165`).
The status is then gone. So:

- a receiver that answers `200` with a body over the limit (an HTML page, or
  `ok` with `limit` 0, the natural choice for "never a body") counts as
  failed and is sent the alert eight times;
- a `200` whose body trickles past 15 s times out, with the same result;
- a `410` with a large error page never disables the endpoint.

`open` (`:167-190`) returns the status and headers once they are in, which is
all delivery needs; its deadline is the fixed `TIMEOUT` too.

**Proposed:**
> `sekisho-outbound`: `open` takes a `deadline: Duration` (at most `TIMEOUT`;
> existing callers pass `TIMEOUT`); `send` is unchanged. Delivery uses `open`
> with 15 s, judges the attempt by the status and the headers, and drops the
> body unread.
> Tests: `a_2xx_with_a_large_or_endless_body_is_delivered`,
> `a_410_with_a_body_disables`.

### I6. "`https://` only unless `allow_private`" does not work, and if made to work sends to public hosts in clear text

**Text:** "`https://` only unless `allow_private`; `sekisho-outbound` …".

- `Outbound` refuses `http://` unless it was made with `allow_plain_http`,
  documented as "tests and the e2e build only" (`lib.rs:84-87`, `:201-205`),
  and in a release build that is always false (`SEKISHO_E2E_PLAIN_HTTP`,
  `crates/sekisho-server/src/config.rs:336-349`). As written, an
  `http://` URL is accepted when saved and every delivery then fails with
  "only https:// is reached".
- An implementer who fixes that with `Outbound::new(endpoint.allow_private)`
  lets plain HTTP reach any host: `allow_private` *permits* private addresses,
  it does not require one. The URL (often itself the secret, as the research
  says of chat tools) and names of people would cross the internet unencrypted.
- D362 and design 9.6 say "sent only through `sekisho-outbound` over
  `https://`, private hosts only when an admin allows". The switch is about
  the address, not the scheme. Every other caller works that way (MCP
  servers, catalog sources).

**Proposed:**
> A URL must be `https://`, private or not; `http://` only where
> `state.catalog().allow_plain_http` (tests and the e2e build), at saving and
> at sending. `allow_private` only lets the host be on a private or loopback
> address. `docs/alerts.md`: a private receiver needs a certificate the
> system's store trusts.

**For the owner, if wanted:** plain HTTP to private receivers would be a
change to D362. If chosen, it must hold only when every resolved address is
private.

### I7. The address ranges: no class given, metadata addresses missing, and a trap in how NAT64 is unwrapped

**Text:** "It does not cover 0.0.0.0/8 …, 192.0.0.0/24, 198.18.0.0/15,
240.0.0.0/4, 255.255.255.255, multicast, NAT64 `64:ff9b::/96` or 6to4 …; this
task closes those", and the test "(metadata never)".

The list is right about today's `classify` (`address.rs:247-283`), but:

1. **`Never` or `Private` is not said** for any of them. It matters beyond
   webhooks: `judge` serves providers (`providers.rs:410`), MCP checks, probes
   and flows, catalog syncs and every `Outbound` call. 198.18.0.0/15 as
   `Never` would leave no way to reach a lab or proxy that uses the range;
   as `Private` the existing switch covers it.
2. **"Metadata never" is false as built.** `METADATA_V6` holds only
   `fd00:ec2::254`. Google's metadata server on IPv6-only instances is
   `fd20:ce::254`
   (https://docs.cloud.google.com/compute/docs/metadata/querying-metadata),
   and the EKS Pod Identity agent, which hands out credentials, is
   `fd00:ec2::23`
   (https://docs.aws.amazon.com/en_us/eks/latest/userguide/pod-identities.html).
   Both are in fc00::/7, so `allow_private` reaches them. (Their IPv4 forms
   are link-local, already `Never`.)
3. **Ranges left out:** NAT64's local-use prefix `64:ff9b:1::/48` (RFC 8215),
   which exists to reach private IPv4 and which the plan's own research lists
   (`plan-6-standards.md`, the OWASP SSRF row); IPv4-compatible
   `::a.b.c.d`; Teredo `2001::/32`; site-local `fec0::/10` (a test asserts it
   `Public` today, `address.rs:446`). All are `Public` now.
4. **The trap:** `resolve_checked` connects to `as_ipv4_if_mapped(ip)`
   (`:155`). Extending that function to NAT64 and 6to4, the shortest way to
   "judged by their embedded IPv4", would make Sekisho connect to the IPv4
   address itself, which an IPv6-only network can't reach. Only the judging
   may unwrap.

**Proposed:**
> Never, even with `allow_private`: 0.0.0.0/8, 192.0.0.0/24, multicast
> (224.0.0.0/4, ff00::/8), 240.0.0.0/4 with 255.255.255.255, Teredo
> `2001::/32`, and as metadata `fd20:ce::254` (Google) and `fd00:ec2::23`
> (EKS Pod Identity). Private: 198.18.0.0/15, `fec0::/10`, `64:ff9b:1::/48`
> (unless its last 32 bits are an address that is Never). `64:ff9b::/96`,
> `2002::/16` and IPv4-compatible `::/96` (after `::` and `::1`) get the class
> of the IPv4 address inside, in `classify` only: the connection still goes to
> the address the lookup gave. Documentation ranges stay as they are; tests
> use them. These apply to every caller of `judge`: providers when saved, MCP
> servers, catalog sources, registries, agent cards.

### I8. The `chat` body does not work with Teams, and its extra keys break Google Chat

**Text:** "`chat`: `{ "text": "<one line>" }` plus the same `type` and `data`
(D363; Slack and Teams workflow webhooks read `text`; whether each ignores the
other keys is checked in Step 4 …)".

- **Teams.** Microsoft's connector reference gives the webhook trigger two
  bodies, a `"type": "message"` with an `attachments` array of Adaptive Cards,
  or a Message Card; a bare `text` is not among them
  (https://learn.microsoft.com/en-us/connectors/teams/; I read the first
  100,000 of its 164,242 characters). The plan's own research says the same:
  "Teams Workflows webhooks expect Adaptive Cards" (`plan-6-standards.md`,
  "Chat tools"). A third-party guide notes that the trigger answers 202 when
  the run starts, not when the message is posted
  (https://watchgoose.com/guides/microsoft-teams-alerts-for-cron-jobs/). So
  the delivery log would say "delivered" and nobody would see the alert.
- **Google Chat** refuses unknown keys with 400 even beside a valid `text`:
  https://github.com/pydantic/logfire/issues/1540 (user reports; I found no
  Google page that says it). `type` and `data` would make every alert to it
  fail.
- Checking in Step 4, after the build, is too late: the answer decides the
  format.

I could not confirm from Slack's page whether it ignores extra keys; it does
not say.

**Proposed:**
> `chat`: exactly `{ "text": "<one line>" }`, nothing else (Slack's incoming
> webhooks, Mattermost and Google Chat read it).

**For the coordinator (D363 is our call; the design's 9.6 repeats the Teams
claim):** either add a third `format`, `teams`, whose body is `{"type":
"message", "attachments": [{"contentType":
"application/vnd.microsoft.card.adaptive", "contentUrl": null, "content":
{"type": "AdaptiveCard", "version": "1.4", "body": [{"type": "TextBlock",
"text": …, "wrap": true}]}}]}`, or say in `docs/alerts.md` that Teams is not
supported. Recommended: `teams`, since it is one small body. Correct D363 and
9.6 either way.

### I9. What a disabled endpoint does is undefined, and there is no way back

**Text:** "410 disables the endpoint (`webhook.disabled`, recorded)";
`disabled_at, disabled_reason`.

- Its other pending deliveries are not mentioned. A loop that reads only
  `webhook_deliveries` goes on sending to it for a day, which the spec
  forbids on 410 ("stop sending it messages").
- No route or field turns it on again, and an admin can't turn one off. A 410
  during a receiver's faulty deployment can only be undone by deleting the
  endpoint, with its secret and its log.
- A 410 answered by an **old** URL, arriving after an admin changed the URL,
  would disable the corrected endpoint.

**Proposed:**
> A disabled endpoint gets no new deliveries, and its pending ones become
> `cancelled` in the transaction that disables it. `PATCH` takes `enabled`:
> `false` disables it with the reason `admin`; `true` clears `disabled_at` and
> the reason, and brings back no cancelled delivery (redeliver does, one by
> one). A 410 disables only if the endpoint's URL is still the one it was sent
> to (compare a `url_version integer` that a change of URL raises). `test` and
> `redeliver` on a disabled endpoint answer 409.
> Tests: `a_410_cancels_what_is_pending`, `an_admin_enables_it_again`,
> `a_410_from_the_old_url_changes_nothing`.

## Minor

**M1. "`Retry-After` … is honoured up to the next scheduled attempt's
double"** can't be tested as written. After the first failure the next delay
is 5 s, so `Retry-After: 60` would be cut to 10 s, which is not honouring it
(D362 says it is). Nothing is said of the last attempt, a value shorter than
the schedule, or the HTTP-date form; the spec also names 502 and 504 for
throttling. *Proposed:* "After any failure the next attempt waits for the
longer of the schedule's delay and `Retry-After` (seconds or an HTTP date,
read from any non-2xx answer), the latter capped at 8 h. One that can't be
read is ignored. It never adds an attempt."

**M2. "the Standard Webhooks spec's published test vector" does not exist in
usable form.** The spec prints a `v1` signature (`K5oZfzN9…`) but no `whsec_`
secret for it. The reference Rust library's `test_sign` has a full one, which
I recomputed and which matches: secret (published example, `whsec_` prefix left out) `C2FVsBQIhrscChlQIMV+b5sSYspob7oD`,
id `msg_27UH4WbU6Z5A5EzD8u03UvzRbpk`, timestamp `1649367553`, body
`{"email":"test@example.com","username":"test_user"}`, signature
`v1,tZ1I4/hDygAJgO5TYxiSd6Sd0kDW6hPenDe+bTa3Kkw=`
(`libraries/rust/src/lib.rs:231-242`). *Proposed:* name this vector.

**M3. Signing details left open.** *Proposed:* "`webhook-timestamp` is the
time of the attempt, taken anew each time (receivers refuse one over 5 minutes
old, so the event's time would fail every retry after the second); the body's
`timestamp` is the event's and never changes. The HMAC key is the 32 bytes
the base64 decodes to, not the text. Use `sekisho_core::mac::hmac_sha256`; no
new crate. Sign the exact bytes sent. Every format is signed.
`content-type: application/json`." (`Outbound` sets only `user-agent` and
`host`: `lib.rs:226-234`.) `hmac` 0.12.1 and 0.13.0 are in
`Cargo.lock` only indirectly, so without this line an implementer may add one.

**M4. What is checked when an endpoint is saved is not said.** `Outbound`
refuses a URL with user info at send time (`lib.rs:206-208`), so one accepted
when saved never delivers. `parse_base_url` looks like the function to reuse
but refuses a query, which Teams' and other chat URLs carry their secret in.
*Proposed:* "On `POST`, and on a `PATCH` of the URL or `allow_private`: the
URL parses, is `https://`, has a host, no user info and no fragment; a query
is allowed; `resolve_checked` passes (a host that doesn't resolve is
refused). Each send checks again and connects only to the checked addresses,
so DNS can't move it. Error messages never quote the URL."

**M5. The API's field name.** Every other body calls this switch
`allow_private_network` (`catalog_sources.rs:68`, providers, Git mode), and
`judge`'s message tells the admin to use that name (`address.rs:208`).
*Proposed:* the JSON field is `allow_private_network`; the column may stay
`allow_private`.

**M6. What answers and logs show.** The text protects the audit row only.
*Proposed:* "`GET`, `POST` and `PATCH` answer `url_host`, never the URL; the
secret is only in the answers of `POST` and `rotate-secret`, with
`Cache-Control: no-store`. The types that hold a URL or a secret have a
`Debug` that hides them, and no log line holds either. A change of the URL's
path or query alone is recorded as `url_changed: true`, since the host in the
record's before and after is then the same."

**M7. Rotation's edges.** A second rotation within 24 h overwrites
`previous_secret_sealed`, so a receiver still on the first secret fails at
once, and nothing deletes an expired secret. *Proposed:* "The old secret signs
while `previous_secret_until` is after the database's clock at sending; the
loop clears it afterwards. Rotating again replaces the previous secret:
only the last two ever sign (`docs/alerts.md` says so). The new secret's
signature comes first."

**M8. How a delivery ends, and how long it is kept.** After the eighth failure
nothing is said, though the spec wants consistent failure surfaced; and
`webhook_outbox` and `webhook_deliveries`, which may hold a person's name, are
in none of Task 12's retention classes, so they grow forever. *Proposed:*
"After the eighth failure the delivery is `failed` and shown so; the
endpoint's answer has `last_delivered_at` and `failing_since`. Outbox rows
older than the usage days (D351) with no pending delivery are deleted hourly,
with their deliveries and attempts; not under a legal hold."

**M9. `environment_id uuid NULL` has no foreign key rule.** `NULL` means "the
whole install", so `on delete set null` would turn a deleted environment's
endpoint into one that receives everyone's alerts. `environment.deleted`
does delete the row (`environments.rs:1483`), and budgets cascade
(`0001_init.sql:73`). *Proposed:* "`references environments (id) on delete
cascade`, never `set null`", with a test, and the deleted endpoints listed in
the `environment.deleted` record as keys and budgets are.

**M10. Sekisho's own addresses.** With `allow_private`, a webhook may post to
Sekisho's hooks, services or gateway listeners, and the log's status tells
which ports answer. The code refuses this for MCP servers and agents ("Where
Sekisho itself answers, which no MCP server or agent may be",
`address.rs:286`; `probe.rs:185-198`), and `plan-6-audit-ach-obot.md` section
4 recommended "Sekisho's own addresses refused". Only an admin can do it, so
Minor. *Proposed:* "`is_own_address` refuses the endpoint when saved and at
each send, with `OwnAddresses::resolve` as `start_mcp_upkeep` does."

**M11. Files and docs missing for what the task changes.**
`docs/running.md:24-32` lists the places Sekisho reaches itself and the
addresses it never does; `docs/providers-and-models.md:64-67` and
`docs/catalogs.md:155` describe the same rule. All become incomplete. The
audit's closed action list has only `webhook.disabled`
(`sekisho-core/src/audit.rs:589`), so `webhook.created`, `.updated`,
`.deleted`, `.secret_rotated`, `.tested` and `.redelivered` need adding there
and in `api/audited.rs` (where `webhook.disabled` is `Pending(14)`, `:511`).
*Proposed:* add these files.

**M12. `chat` text is not escaped.** A budget's name may hold any character
but control ones (`check_label`, `sekisho-store/src/error.rs:59`), and Slack
reads `<!channel>` and `<https://…|text>` in `text` as a mention and a
disguised link; it asks for `&`, `<` and `>` to be escaped
(https://docs.slack.dev/messaging/formatting-message-text/). *Proposed:* "In
`chat`, `&`, `<` and `>` in names are written `&amp;`, `&lt;`, `&gt;`."

## Counts

Critical 0, Important 9, Minor 12.

## Checked and found right

- **The schedule.** 0 + 5 s + 5 min + 30 min + 2 h + 5 h + 8 h + 8 h =
  23.58 h: eight attempts, about 24 h, when each is a delay after the one
  before (the spec's table reads the same way).
- **The spec.** Header names, `v1,` with base64 HMAC-SHA256 over
  `{id}.{ts}.{body}`, space-separated signatures, `whsec_` and 32 bytes (24
  to 64 allowed), a secret per endpoint, 3xx as failure, 410 disabling, a
  15 s timeout (15 to 30 s advised), and a `webhook-id` that stays the same. A
  UUID holds no `.`, so the signed text is unambiguous. The spec advises
  retries over several days; 24 h is D362's choice.
- **DNS rebinding, redirects, proxies.** `Outbound` resolves, checks and pins
  on each request, follows no redirect, ignores proxy variables and refuses
  user info. A URL's port is free, as for other callers. IPv4-mapped addresses
  and odd IPv4 spellings are unwrapped before the check, and one bad address
  refuses the lot.
- **`allow_private` and IPv4 metadata.** 169.254.0.0/16, 100.100.100.200 and
  168.63.129.16 stay `Never`; the gaps are IPv6 only (I7). Loopback is
  reachable with the switch, as the design says.
- **Sealing.** `SecretBox` is AES-256-GCM with a random nonce and no
  associated data, everywhere in the store. "As provider keys are" is
  consistent; someone who can write the database could swap sealed values
  between rows, as today for every other secret.
- **HMAC.** `sekisho_core::mac::hmac_sha256` exists and is tested against
  RFC 4231; 32-byte keys need no special case.
- **Errors.** `Outbound`'s errors name addresses and causes, not URLs, by its
  own comments and by reading `describe`. I did not test this with hyper.
- Migration `0032` is the next free number, and the claims about `classify`
  (`:247`) and its gaps match the code.

Not checked: Slack's behaviour with extra keys, a live Teams or Google Chat
endpoint, and anything that would need a build.
