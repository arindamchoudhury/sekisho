# Task 14: the judge's verdict on its text

Three reviews judged against the working tree on `fa87375`, the plan, the
release 1 design, the code, and the primary sources read on 2026-12-28. ACH was
read at `16928ae`, Obot at `145ca3fe1`. Nothing was built or run but a
recomputation of two signatures, and no file but this one was changed.

**Result: 0 Critical, 13 Important, 18 Minor upheld. No question for the owner.**
The reviews had 51 findings (plan 15, correctness 21, tests and docs 15).

P = plan review, C = correctness review (I and M are its own numbers), T = tests
and docs review.

**No split.** Most points settle something the text left open; they add little
code. What grows is one more table, one more format and the pause switch. The
address ranges change five features that exist today, so they are a commit of
their own, first, inside this task.

## Upheld

### Important

| # | Point | From | Decision | Evidence |
|---|---|---|---|---|
| 1 | One row per endpoint and event can't be both the queue and the log | P3, C-I1 | `webhook_deliveries` is the queue, with a `state`; `webhook_attempts` is the log. After the eighth failure the delivery is `failed` and the endpoint stays on | Plan's `0032`: unique `(endpoint_id, outbox_id)` with one `status` and one `error`: a second attempt overwrites the first, and nothing says "given up" |
| 2 | Nothing says who turns an outbox row into deliveries, or how a test reaches one endpoint | P2, C-I2 | `enqueue` writes both in the event's transaction; `enqueue_test` writes one delivery. See below | The outbox has no environment and no person, which Task 15's filter and opt-in need |
| 3 | `FOR UPDATE SKIP LOCKED` as written holds a transaction during the HTTP call | C-I3 | A 60 s lease, as `claim_due_source` has it, but on the **endpoint's** row. See below | `sekisho-store/src/lib.rs`: a pool of 20 and a 60 s idle-in-transaction limit; `catalog/sources.rs`, `claim_due_source` |
| 4 | One receiver that hangs delays every other endpoint | C-I4 | A task of its own, 8 at once per replica, one at a time per endpoint | `start_tool_probes` in `app.rs` has its own task for the same reason |
| 5 | A delivered webhook counts as a failure when its answer is large, slow or endless | C-I5, T5 | `Outbound::open`, which returns at the headers, inside a 15 s `tokio::time::timeout`; the body is dropped. **`sekisho-outbound` doesn't change** | `Outbound::send` reads the whole body and loses the status when it passes `limit` |
| 6 | "`https://` only unless `allow_private`" contradicts D362 and can't work | P4, C-I6, T3 | `https://` always. The switch opens private addresses, nothing else. Plain HTTP only where `allow_plain_http` is on, which only an `e2e` build can set | `Outbound::start` refuses `http://` by its own field; D362 and design 9.6 say `https://`; `e2e/docker-compose.yml:88` |
| 7 | The new address ranges have no class, and three metadata or relay ranges are missing | P10, C-I7, T7 | A class for each, below. The connection still goes to the address the lookup gave | `address.rs` `classify`, used by providers, MCP servers, catalog sources, registries and cards |
| 8 | The `chat` body isn't one Teams documents, and its extra keys are undocumented elsewhere | P8, C-I8, T1 | `chat` is `{"text"}` alone; a third format, `teams`, is an Adaptive Card. See below | Slack's and Microsoft's pages, below |
| 9 | What a disabled endpoint does isn't said, and nothing enables it again | P7, C-I9, T5 | `PATCH {"disabled"}`; disabling cancels what waits; enabling brings nothing back | Only the 410 rule writes `disabled_at` |
| 10 | Nothing ever deletes an outbox row, and it can hold a person's name | P5, C-M8 | Hourly, with the usage records' days (D351), not under a legal hold. `alerts_sent` stays, as `spend` does | `audit/retention.rs` knows none of these tables |
| 11 | What an environment's deletion does to its endpoints isn't said | P6, C-M9 | `on delete cascade`, each recorded as `webhook.deleted`, reason `no_environment` | Null means the whole install, so `set null` would send everyone's alerts to one team's receiver; with no rule the environment can't be deleted at all |
| 12 | "Alerts are recorded in the audit log and shown next to the budget" is built by no task | P9 | Task 15 builds it and Task 17 checks it. `0032` needs nothing more | Design 9.6, under a **(decided)** heading; `EVENTS` has no name for it; `BudgetStatus` has no alerts |
| 13 | The text doesn't say that `webhook-timestamp` is the attempt's | C-M3, T5 | Each attempt has its own time and is signed anew; the body's time is the event's | Standard Webhooks: receivers check the time against their own clock, so with one signature every retry after five minutes is refused |

### Minor

| # | Point | From | Decision |
|---|---|---|---|
| 14 | Audit names, details and files | P1, C-M11, T6 | Four names added; the rest below. Minor, as in Task 13b: `audit_coverage` fails until it is done |
| 15 | Tests can't control time | T4 | The time is a parameter everywhere; the loop passes the database's |
| 16 | Promised behaviour with no test, and tests that can't fail | T5, T9 | The list in Step 3 |
| 17 | The spec has no usable `v1` test vector | C-M2, T2 | The reference libraries' vectors, recomputed below |
| 18 | How `Retry-After` is honoured can't be tested as written | C-M1, T9 | The longer of the schedule and the header, at most 8 h, on any failed answer |
| 19 | A second rotation within 24 hours | P15, C-M7, T9 | The newest two secrets sign, the new one first; the oldest goes at once |
| 20 | What is checked when a URL is saved | C-M4 | Listed; each send checks again |
| 21 | Sekisho's own addresses aren't refused | P13, C-M10 | `is_own_address`, when saved and at each send |
| 22 | `allow_private` is `allow_private_network` everywhere else | P11, C-M5, T15 | That name in the table, the API and the docs |
| 23 | What answers and logs show; no route's body is given | P7, C-M6 | Bodies listed; `url_host` in place of the URL; `Debug` hides both |
| 24 | Which event types are accepted | P12, T14 | Five types to subscribe to, a closed list in the store; an unknown one is a 422. `webhook.test` can't be subscribed to |
| 25 | A name can call a whole channel | C-M12, T13 | One function escapes `&`, `<`, `>` in `chat`; the card uses an element without Markdown |
| 26 | The receiver can't be in the mock's `main.rs` | T10 | A module of `sekisho-testkit`. Under `/_webhooks/`, `record` skips it already (`main.rs:292`) |
| 27 | Step 4 asks for a run that can come only after the commit | T11 | The order below, and one sentence in the Global Constraints, since Tasks 15 to 17 have the same fault |
| 28 | The e2e test should prove what only the stack can | T12 | Two tests, with both replicas running |
| 29 | Pages that become wrong aren't listed | T8 | Added |
| 30 | `docs/alerts.md` must lead to a safe setup and say what is sent today | T14 | Added |
| 31 | Names that don't compile or exist; `created_by` has no reference | T15, P14 in part | Fixed; `created_by uuid not null references users`, shown in the answers |

## The contested points

### Queue, log and fan-out (1, 2)

- **Fan-out is in the event's transaction.** A later step that turns outbox rows
  into deliveries would need a state of its own and would have to guess which
  endpoints existed at the time. In the transaction, an endpoint made later gets
  only what happens later, and one that is disabled or deleted gets nothing.
- **A race all three missed:** an endpoint deleted or disabled while a charge is
  running. A plain read would let the insert fail on its foreign key, and **the
  charge with it**, or leave a pending row on a disabled endpoint. So `enqueue`
  selects the endpoints `for share`: it waits for the other transaction and
  PostgreSQL checks the row again. Nobody holds an endpoint's row for longer
  than a short statement, since the lease is a column and not a lock. The order
  is always budgets, entries or environment first, endpoints after, as in
  `delete_environment`, so there is no deadlock.
- **Environments are a parameter, not a column.** A quarantine concerns every
  environment that lists the entry. They are needed only to choose endpoints.
- **The person's name is a column of its own** in the outbox and never in
  `data`, so an endpoint that didn't opt in can't be sent it by a mistake in one
  format. The opt-in holds for **every** format: the text had it for `chat`
  alone, and `standard` would have needed another rule.
- **No `webhook_id` column:** it is the outbox row's ID.

### Lease, concurrency, fairness (3, 4)

C puts the lease on the delivery with a claim ID, and then has to skip an
endpoint with another live lease. Putting it on the endpoint gives "one at a time
per endpoint, across replicas" for nothing, and it is `claim_due_source`
unchanged in form. The value of `claimed_until` is the claim's ID.

- The attempt is counted when it is claimed, so a crash can't make a ninth. A
  delivery with eight attempts and no result is made `failed` by the next claim.
- A result is written only under the lease it was taken with, and changes the
  delivery only if it is still pending with the same number of attempts. So a
  redelivery asked for during an attempt isn't undone by that attempt's result,
  and no 409 is needed for it. **None of the three had this case.**
- Delivery is at least once. The docs say so, and a receiver tells repeats by
  `webhook-id`.
- The endpoint with the oldest due delivery goes first. An endpoint that hangs
  holds one of 8 places for 15 s, then its delivery moves into the future.

### Address classes (7)

| Class | Ranges |
|---|---|
| Never, even with `allow_private_network` | 0.0.0.0/8; 224.0.0.0/4 and ff00::/8 (multicast); 255.255.255.255; Teredo 2001::/32; metadata `fd20:ce::254` (Google, IPv6-only instances) and `fd00:ec2::23` (AWS EKS Pod Identity) |
| Private | 192.0.0.0/24; 198.18.0.0/15; 240.0.0.0/4 but its last address; fec0::/10; 64:ff9b:1::/48, unless its last 32 bits are an address that is Never |
| The class of the IPv4 address inside | 64:ff9b::/96 (NAT64), 2002::/16 (6to4), ::/96 after `::` and `::1` |
| As today | Everything else, the documentation ranges among it: tests use them |

- **192.0.0.0/24 and 240.0.0.0/4 are Private, against P and C (both) and T (the
  second).** Google Cloud lists both as valid ranges for a private subnet
  (https://docs.cloud.google.com/vpc/docs/subnets), and
  198.18.0.0/15 beside them, so a real internal host can have such an address.
  Never would leave its owner no way at all; Private asks an admin first. The
  same page prohibits 0.0.0.0/8, 224.0.0.0/4 and 255.255.255.255.
- **64:ff9b::/96 isn't refused whole:** on an IPv6-only network with DNS64 every
  IPv4 host resolves there.
- **64:ff9b:1::/48 is Private, not Never (against P).** It exists to reach
  private IPv4 (RFC 8215). Its layout can't be read from the address, so only the
  usual one, the last 32 bits, is checked for a metadata address. Obot tries
  every RFC 6052 layout; since an admin has allowed the private network by then,
  one is enough.
- **Judge only.** `resolve_checked` connects to `as_ipv4_if_mapped(ip)`.
  Unwrapping NAT64 there would connect to an IPv4 address that an IPv6-only
  network can't reach (C's trap). Only `classify` unwraps.
- **Effect on what exists:** a provider, MCP server, catalog source, registry or
  A2A agent at one of the Private ranges is refused after the upgrade until its
  switch is on; at a Never range for good. A provider is checked when saved, the
  others at each connection. The docs name it as a change.

### The chat formats (8)

| Tool | What its pages say (read 2026-12-28) |
|---|---|
| Slack, incoming webhooks | `{"text"}` is the basic body. Nothing on unknown keys. `&`, `<`, `>` must be escaped; `<!here>` is a command |
| Teams, connector reference (updated 2026-12-18) | Two bodies only: `type` always `message` with `attachments` holding an Adaptive Card, or one MessageCard. The flow must be open to "Anyone": Sekisho sends no Microsoft token |
| Teams, two how-to pages (updated 2026-10-28 and 2026-12-14) | Both say Adaptive Card and MessageCard; **both also show an example with `text` alone** |
| Mattermost | `text` is required unless there are attachments |
| Google Chat | Shows `{"text"}`. That it refuses other keys rests on a user's report that C cites, not on a Google page; I didn't confirm it |

- **The pages disagree about `text` alone in Teams, and nobody tested a live
  webhook** of any of these tools, neither the reviewers nor I. No page allows
  our own `type`, so the body as written is wrong by every one of them.
- `chat` is therefore only `{"text"}`, which every other tool documents, and
  `teams` is the documented card. Leaving Teams out would be simpler, but
  design 9.6 promises it by name, and it is one more match arm.
- The card uses `RichTextBlock` with a `TextRun`: both are in the 1.2 schema,
  which calls a run's text free of Markdown, so P's and T's escaping of Markdown
  isn't needed. Teams' page says it supports every native element but
  `Action.Submit`.
- "Delivered" means that the service answered 2xx, not that a message was
  posted: a Teams flow can fail after it has answered. The docs say so.
- The check in Step 4 goes: it is done here.

### Disabled endpoints (9)

- Disabling, by an admin or a 410, cancels what waits, in one transaction. If
  the rows stayed pending, enabling an endpoint after a week would send a week
  of old alerts at once.
- A test or a redelivery for a disabled endpoint is a 409. After enabling, an
  admin redelivers what still matters.
- A 410 disables only if the URL is still the one that was called: it is sealed
  anew whenever one is given, so comparing `url_sealed` is enough. C's
  `url_version` isn't needed.

### Audit (14)

- Added: `webhook.created`, `webhook.updated`, `webhook.deleted`,
  `webhook.secret_rotated`. `webhook.disabled` stays for the 410 alone, by
  `system`. An admin's pause is a `webhook.updated` with `disabled` in the two
  states, as other switches are.
- No `webhook.tested` or `webhook.redelivered`: they change no setting, and the
  delivery log has them. `AUDITED` says so.
- A URL that is given is always recorded as given, `details.url_replaced`, since
  the same host in both states would hide a new path. It is never compared: the
  path is a secret.

### The test vector (17)

Recomputed with Python's `hmac`; both match:

- Go, `libraries/go/webhook_test.go:234-238`: key text `MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw`,
  id `msg_p5jXN8AQM9LWM0D4loKWxJek`, time `1614265330`, body
  `{"test": 2432232314}`, signature
  `v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=`.
- Rust, `libraries/rust/src/lib.rs`, `test_sign` (C's): also right.

The spec itself prints a `v1` signature without its secret (C, T: right). The
key is a published example, no secret of ours. It is written here without its
`whsec_` prefix so that no secret scanner takes the file for a leak; the test
should join the two in code.

## Rejected

| What | Why |
|---|---|
| P14: `webhooks_made` in offboarding | An endpoint is a setting of the install, as a provider is, not a credential of its maker as an audit key is. The list shows who made it, and `docs/alerts.md` says to look when an admin leaves |
| P10, C-I7: 192.0.0.0/24 as Never; P10, C-I7, T7: 240.0.0.0/4 as Never; P10: 64:ff9b:1::/48 as Never | Above |
| C-I3: a claim ID on the delivery; C-I9: `url_version`; C-M8: `failing_since` and `last_delivered_at`; C-M7: clearing expired secrets | The lease's own time, the sealed URL and the delivery log do it; an expired secret signs nothing and stays sealed |
| P2: environments stored in the outbox; C-I2: one environment there | A parameter is enough, and one can't describe a quarantine |
| C-I5's and T5's deadline parameter for `sekisho-outbound`, with its tests | `open` and a timeout around it need no change there |
| P5: deleting `alerts_sent` | It is the proof that an alert was sent, at most a few rows per budget and window; `spend`, which it follows, isn't deleted either |
| T9: `Retry-After` cut at twice the schedule; not read on a 500 | At the first retry that allows 10 s where the receiver asked for a minute; the spec asks senders to consider the header, and names 502 and 504 too |
| C-M11: `webhook.tested`, `webhook.redelivered` | Above |
| C-M6: `Cache-Control: no-store` on the two answers with a secret | No route of the admin API sets it, those that show a new environment key or audit key included. One rule for all of them is worth its own change, not one route's |
| P8, T1: the line as a `TextBlock`; T13: escaping Markdown | A `TextRun` has no Markdown |
| T3's grade for private receivers with their own certificate authority | It works through the system's certificate store, as for catalog sources; one sentence in the docs |
| T11: running the e2e suite `catalogs` too | The address rules are proven in `address.rs`; the stack's hosts are all in ranges whose class doesn't change |

**Against decisions:** none. (decided), and kept as it is: budget alerts by signed
webhook (D47), "recorded in the audit log and shown next to the budget" (9.6),
retention by class (D351), the order of runs (D386). (our call), and changed
here: D362 (what `Retry-After` does, what a disabled endpoint does, retention,
the address ranges) and D363 (the formats; the opt-in for every format). No new
decision number is needed.

**Questions for the owner:** none. Plain HTTP to receivers on a private network
would be one if anybody wanted it. I recommend no: the names, the spend and the
chat tool's own URL would travel in clear.

**Not verified:** any live Slack, Teams, Mattermost or Google Chat webhook;
Google Chat's treatment of unknown keys; the new code, since nothing was built.

## Edits

Apply in this order. Each old text is in its file exactly once.

### Plan: `.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`

**1. Rule-7 table, the webhook row**

Old:
~~~~
`sekisho-outbound` only (D362); a `chat` format (D363) |
~~~~
New:
~~~~
`sekisho-outbound` only (D362); a `chat` and a `teams` format (D363) |
~~~~

**2. D362's row**

Old:
~~~~
3xx is a failure, 410 disables, `Retry-After` honoured; a delivery log without bodies; test and redeliver; sent only through `sekisho-outbound` over `https://`, private hosts only when an admin allows |
~~~~
New:
~~~~
3xx is a failure, 410 disables, `Retry-After` honoured up to 8 hours; a delivery log without bodies, kept as long as usage records (D351); test and redeliver; disabling an endpoint cancels what waits; sent only through `sekisho-outbound`, always over `https://`, private hosts only when an admin allows. The address check learns more ranges, for every destination it guards (details amended 2026-12-28, Task 14's review) |
~~~~

**3. D363's row**

Old:
~~~~
| D363 | Each endpoint has a `format`: `standard` or `chat` (a body with a top-level `text`). Corrects 9.6's claim that a chat tool's incoming webhook can take the alerts as they were. One alert per budget, window and threshold, with a severity; a per-person budget alert names the person in a chat body only when the endpoint opts in |
~~~~
New:
~~~~
| D363 | Each endpoint has a `format`: `standard`, `chat` (`{"text"}` alone: Slack, Mattermost, Google Chat) or `teams` (an Adaptive Card, which is what Teams' workflow webhooks document; added 2026-12-28). Corrects 9.6's claim that a chat tool's incoming webhook can take the alerts as they were. One alert per budget, window and threshold, with a severity; a per-person budget alert names the person, in any format, only when the endpoint opts in |
~~~~

**4. Global Constraints, the order of runs**

Old:
~~~~
  task changes. Where Tasks 14 to 17 say WSL2, read this. Until then:
~~~~
New:
~~~~
  task changes. Where Tasks 14 to 17 say WSL2, read this. Where one of them
  runs an e2e suite before its commit, the order is: quick tests, docs,
  review, commit at the owner's yes, the owner's push, the push's run, then
  the suites, once. Until then:
~~~~

**5. Review Focus 4**

Old:
~~~~
   mid-retry. Redirects fail, 410 disables, private addresses are refused
   unless allowed, both signatures are sent during the overlap, and the
   `webhook-id` stays the same across retries (Task 14).
~~~~
New:
~~~~
   mid-retry. Redirects fail, 410 disables, private addresses are refused
   unless allowed, both signatures are sent during the overlap, each attempt
   is signed with its own time, and the `webhook-id` stays the same across
   retries. A receiver that hangs delays no other; an endpoint deleted or
   disabled during a charge doesn't fail the charge (Task 14).
~~~~

**6. File structure, delivery**

Old:
~~~~
| `crates/sekisho-server/src/alerts/{mod,deliver}.rs` (new) | Alert events and webhook delivery |
~~~~
New:
~~~~
| `crates/sekisho-server/src/alerts/{mod,deliver,sign}.rs` (new) | The three bodies, webhook delivery and signatures |
~~~~

**7. File structure, the test kit**

Old:
~~~~
| `crates/sekisho-testkit/src/{lib,leftovers,main}.rs` | PostgreSQL 18, the TimescaleDB store, a webhook receiver in the mock |
~~~~
New:
~~~~
| `crates/sekisho-testkit/src/{lib,leftovers,main}.rs`, `src/webhooks.rs` (new) | PostgreSQL 18, the TimescaleDB store, a webhook receiver for the server's tests and the mock |
~~~~

**8. Task 14.** Replace everything from the line `### Task 14: Webhooks (D362,
D363)` up to, not including, the `---` before `### Task 15` with:

~~~~
### Task 14: Webhooks (D362, D363)

**Text reviewed 2026-12-28** by three reviewers and a judge:
`.superpowers/sdd/2026-12-21-plan-6-audit-and-alerts/task-14-text-review-judge.md`
has the reasons. Two commits: the address ranges, which change five
features that exist, then the webhooks.

#### Part A: the address ranges

`crates/sekisho-store/src/address.rs` `classify` guards every destination
Sekisho checks: providers, MCP servers, catalog sources, registries, agent
cards and now webhooks. It treats these as public today:

- **Never,** even with `allow_private_network`: 0.0.0.0/8, 224.0.0.0/4,
  ff00::/8, 255.255.255.255, Teredo 2001::/32, and as metadata
  `fd20:ce::254` (Google) and `fd00:ec2::23` (AWS EKS Pod Identity).
- **Private:** 192.0.0.0/24, 198.18.0.0/15, 240.0.0.0/4 but its last
  address (Google Cloud allows all three as private subnets), fec0::/10,
  and 64:ff9b:1::/48 unless its last 32 bits are an address that is Never.
- **The class of the IPv4 address inside:** 64:ff9b::/96, 2002::/16, and
  ::/96 after `::` and `::1`.
- Unchanged: everything else, the documentation ranges among it.

Only `classify` unwraps an address. `as_ipv4_if_mapped` stays as it is: the
connection goes to the address the lookup gave, which on an IPv6-only
network is the NAT64 one.

**Files:** `crates/sekisho-store/src/address.rs`. **Docs:**
`docs/running.md` (the paragraph on what Sekisho reaches),
`docs/providers-and-models.md`, `docs/catalogs.md`, `docs/mcp.md`: the
ranges, once in `docs/running.md` and linked from the others; that after an
upgrade a host in a range that is now private needs
`allow_private_network`.

- [ ] **Step 1: Write the failing test:** rows in `addresses_are_classified`
  (the module's own; its row for `fec0::1` becomes Private) for
  the first and last address of each range and the neighbours outside it;
  a public, a private, a loopback and a metadata IPv4 inside `64:ff9b::`,
  `2002:` and `::`; `resolve_checked` answers `64:ff9b::cb00:710a`
  unchanged. Run: FAIL.
- [ ] **Step 2: Implement; docs.** `cargo test -p` for `sekisho-store`,
  `-outbound`, `-mcp` and `-server` pass. Review, ask, then commit
  `fix(address): judge more private, relay and metadata ranges (D362)`.

#### Part B: the webhooks

**Files:**
- Create: `crates/sekisho-store/migrations/0032_webhooks_and_alerts.sql`,
  `crates/sekisho-store/src/webhooks.rs`,
  `crates/sekisho-server/src/alerts/{mod,deliver,sign}.rs`,
  `crates/sekisho-server/src/api/webhooks.rs`,
  `crates/sekisho-testkit/src/webhooks.rs`
- Modify: `crates/sekisho-core/src/audit.rs` (`EVENTS`),
  `crates/sekisho-store/src/lib.rs`, `src/audit/change.rs`
  (`WebhookRecord`), `src/audit/retention.rs`, `src/environments.rs`
  (`delete_environment`), `crates/sekisho-server/src/{lib,app,main}.rs`,
  `src/api/{mod,audited}.rs`, `crates/sekisho-testkit/src/{lib,main}.rs`.
  **Not** `sekisho-outbound`, and no new crate
- Test: `crates/sekisho-store/tests/{webhooks,admin_changes,retention}.rs`,
  `crates/sekisho-server/tests/webhooks.rs`, unit tests in
  `alerts/{sign,deliver,mod}.rs`, `crates/sekisho-e2e/tests/alerts.rs` (new)
- Docs: `docs/alerts.md` (new), and the pages in Step 6

**The store**
- Migration `0032`:
  - `webhook_endpoints`: `id`, `name`, `url_sealed bytea`, `url_host text`,
    `secret_sealed bytea`, `previous_secret_sealed bytea null`,
    `previous_secret_until timestamptz null`, `format text` (check:
    `standard`, `chat`, `teams`; default `standard`), `events text[] not
    null default '{}'`, `environment_id uuid null references environments
    on delete cascade` (null is the whole install, so never `set null`),
    `include_person_names` and `allow_private_network` (both false by
    default), `disabled_at null`, `disabled_reason null` (check: `admin`,
    `gone`; set with `disabled_at` or not at all), `claimed_until
    timestamptz null`, `created_at`, `created_by uuid not null references
    users`.
  - `webhook_outbox`: `id`, `event_type`, `data jsonb`, `person_name text
    null`, `occurred_at`. No name of a person is ever in `data`.
  - `webhook_deliveries`, the queue: `id`, `endpoint_id` and `outbox_id`
    (both cascade; unique together), `state` (check: `pending`,
    `delivered`, `failed`, `cancelled`), `attempts smallint not null default
    0`, `next_attempt_at null`, `created_at`, `finished_at null`; a check
    that `next_attempt_at` is set exactly when pending. Indexes:
    `(endpoint_id, next_attempt_at) where state = 'pending'`,
    `(endpoint_id, id desc)`, `(outbox_id)`.
  - `webhook_attempts`, the log: `id`, `delivery_id` (cascade, indexed),
    `started_at`, `status smallint null`, `error text null`, `duration_ms`.
    Never a body.
  - For Task 15: `budgets.thresholds smallint[] not null default
    '{50,80,100}'` with a check that each is 1 to 100 and none is null; and
    `alerts_sent (budget_id references budgets on delete cascade,
    window_start, threshold, sent_at)`, primary key the first three. It is
    kept as long as `spend` is.
  - Code makes the IDs of the last three webhook tables with
    `Uuid::now_v7()`. URLs and secrets are sealed with the `SecretBox`, as
    provider keys are; `url_host` has the port when the URL gives one.
- `EventType`, a closed enum: `budget.threshold_crossed`,
  `budget.exhausted`, `catalog.entry_quarantined`,
  `catalog.entry_quarantine_lifted`, `audit.write_failed`, `webhook.test`.
  `events` takes the first five; another value is a 422 on `events`.
- `enqueue(conn, &Alert { event_type, data, person_name, environments: &[Uuid],
  occurred_at })` is the only writer of alerts, and runs in the event's
  transaction. It selects, `order by id for share`, the endpoints that
  aren't disabled, whose `events` are empty or have the type, and whose
  `environment_id` is null or among `environments`; with none it writes
  nothing. `for share` makes it wait for an endpoint being deleted or
  disabled and look again, so neither fails a charge nor leaves a delivery
  behind. Locks are taken in this order everywhere: environment, budget or
  entry, then endpoints, then deliveries.
- `enqueue_test(endpoint)`: an outbox row and one delivery, for that
  endpoint alone, whatever its `events`.
- `claim_delivery(now)`, one short transaction, on the pattern of
  `claim_due_source`: the enabled endpoint without a live lease whose due
  delivery is the oldest, `for update … skip locked`; `claimed_until = now +
  60 s`; its oldest due delivery, with `attempts + 1`. If that one already
  had 8 attempts (a crash lost the last result) it becomes `failed` instead.
  No transaction or connection is held while sending.
- `finish_attempt(claim, result, now)`, one transaction: gives the lease up
  `where claimed_until` is still the claim's, and if it isn't writes nothing
  but a debug line; adds the attempt's row; changes the delivery only if it
  is still pending with the same `attempts`, so an attempt that ends after a
  redelivery was asked for, or after a pause, undoes neither.
- **How a delivery ends:** `delivered` by a 2xx; `failed` after the eighth
  attempt or by a 410; `cancelled` when its endpoint is disabled. After
  `failed` the endpoint stays on.
- **A 410** disables the endpoint (`gone`), if `url_sealed` is still what was
  called; if the URL was replaced meanwhile it is a failure like another.
  Disabling, by a 410 or an admin, cancels every pending delivery in the
  same transaction. Enabling brings none back.
- `delete_environment` deletes the environment's endpoints first and records
  a `webhook.deleted` for each, reason `no_environment`, as for its keys.
- `apply_retention` deletes outbox rows older than the usage days (D351)
  with no pending delivery; deliveries and attempts go with them. Through
  `deleting()`, so never under a legal hold. Not recorded: they are no audit
  records.

**The routes** (the `admin` router)
- `POST /api/v1/webhooks`: `name` (`check_label`), `url`, `format`,
  `events`, `environment` (a name or null), `include_person_names`,
  `allow_private_network`. 201 with the endpoint and its `secret`.
- `GET /api/v1/webhooks`, `GET`, `PATCH`, `DELETE /api/v1/webhooks/{id}`.
  `PATCH` takes the same fields but `environment`, and `disabled` (`true` is
  reason `admin`). Pending deliveries go to a new URL.
- `POST …/{id}/rotate-secret`: the new `secret`. The old one signs too until
  `previous_secret_until`, 24 h later; one from before it goes at once.
- `POST …/{id}/test` and `POST …/{id}/deliveries/{delivery}/redeliver`: 202
  with the delivery's ID; 409 for a disabled endpoint; 404 for another
  endpoint's delivery. A redelivery is a fresh series: due now, `attempts`
  0, the same `webhook-id`, the old attempts stay in the log. One that is
  pending may be sent sooner this way.
- `GET …/{id}/deliveries`, newest first, `limit` (50; at most 200) and
  `before` (a delivery's ID): `id`, `webhook_id`, `event_type`,
  `occurred_at`, `state`, `attempts`, `next_attempt_at`, `finished_at`, and
  `log` with each attempt's `started_at`, `status`, `error`, `duration_ms`.
- An endpoint's answer has these fields with `url_host` in place of `url`,
  and `disabled_at`, `disabled_reason`, `previous_secret_until`,
  `created_at`, `created_by` (the email). The URL is never answered back,
  the secret only by `POST` and `rotate-secret`. The types that hold either
  have a `Debug` that hides it; no error or log line quotes the URL.
- **Checked when saved,** on `POST` and on a `PATCH` of `url` or
  `allow_private_network`: the URL parses, is `https://`, has a host, no
  user info and no fragment (a query is allowed: Teams' URLs have their
  secret there); `resolve_checked` passes; `is_own_address` doesn't match.
  Each send checks the last two again, with `OwnAddresses` resolved anew.
- **`https://` always.** `allow_private_network` opens private and loopback
  addresses, not plain HTTP. `http://` passes only where
  `state.catalog().allow_plain_http` is on: tests and the `e2e` build. A
  receiver with a private certificate authority works through the system's
  certificate store.
- **Audit:** `webhook.created`, `webhook.updated`, `webhook.deleted` and
  `webhook.secret_rotated` join `EVENTS`; `webhook.disabled` is written by a
  410 alone, by `system`, and moves to `Writer::By`. `WebhookRecord`:
  `name`, `url_host`, `format`, `events`, `environment`,
  `include_person_names`, `allow_private_network`, `disabled`. Details:
  `url_replaced` whenever a URL is given, never compared; `secret_replaced`
  for a rotation. In `AUDITED`, `/test` and `/redeliver` are
  `Nothing("sends a message; the endpoint's delivery log has it")`.

**The bodies and the signature**
- `standard`: `{"type", "timestamp", "data"}`; `timestamp` is
  `occurred_at`, RFC 3339. `chat`: `{"text": "<line>"}` and nothing else.
  `teams`:
  `{"type":"message","attachments":[{"contentType":"application/vnd.microsoft.card.adaptive","contentUrl":null,"content":{"$schema":"http://adaptivecards.io/schemas/adaptive-card.json","type":"AdaptiveCard","version":"1.2","body":[{"type":"RichTextBlock","inlines":[{"type":"TextRun","text":"<line>"}]}]}}]}`.
  A `TextRun` has no Markdown.
- The line is one line: control characters become spaces. In `chat`, one
  function that every line passes escapes `&`, `<` and `>`, so a name can't
  call a channel or disguise a link.
- The body is made at each attempt. A person's name is added, in every
  format, only with `include_person_names`: `data.person` in `standard`.
- `sign(secrets, id, ts, body)`: `v1,` + base64 of HMAC-SHA256 over
  `{id}.{ts}.{body}`, one for each secret, the new one first, separated by
  spaces. Secrets are `whsec_` + base64 of 32 random bytes, and the key is
  those bytes, not the text. `sekisho_core::mac::hmac_sha256`.
- Every format carries `webhook-id` (the outbox row's ID),
  `webhook-timestamp` (**this attempt's** time, signed anew each time),
  `webhook-signature` and `content-type: application/json`. What is signed
  is exactly the bytes sent.

**Delivery**
- `Deliverer { store, outbound, own, deadline }` (15 s in `main`), with
  `run_due(now)`, which claims while fewer than 8 are being sent and starts
  each in a task, and `idle()`, which waits for them (the tests').
  `start_webhook_delivery` is a task of its own that calls `run_due` every
  second with the database's time, and claims nothing once shutdown began.
- An attempt is `Outbound::open` inside `tokio::time::timeout(deadline)`.
  The status decides, at the headers; the body is dropped unread. No
  redirect is followed: 3xx is a failure. An endpoint whose URL or secret
  can't be opened sends nothing, and fails with that error in its log.
- `next_attempt(attempt, jitter, retry_after, now) -> Option<OffsetDateTime>`
  is pure: 0, 5 s, 5 min, 30 min, 2 h, 5 h, 8 h, 8 h (23 h 35 min), each
  ±10 %. `Retry-After` on any answer that failed, in seconds or as an HTTP
  date (`time`'s RFC 2822 reader takes one), is waited for if it is longer
  than the schedule, up to 8 h. One that can't be read is ignored. It never
  adds an attempt.
- Delivery is **at least once:** a crash after sending sends again after the
  lease, with the same `webhook-id`.

**The receiver** (`sekisho-testkit/src/webhooks.rs`): `router()`, used in
process by the server's tests and merged in the mock's `main.rs`. `POST
/_webhooks/{answer}/{test}` keeps the headers and the raw body (base64) and
answers by `{answer}`: `200`, `204`, `302` (to `200` of the same test),
`410`, `500`, `429` with a `Retry-After` from the query, `500-then-200`,
`hangs`, `endless` (200, and a body that never ends). `GET
/_webhooks/{test}` lists them. `/_…` isn't recorded as a provider's request,
so `record` stays as it is. The e2e URL is
`http://mock-model:8000/_webhooks/…` with `allow_private_network`.

- [ ] **Step 3: Write the failing tests.** Time is always passed in; no test
  waits more than a second for a schedule.
  - `sign`: `the_reference_librarys_vector_is_signed_alike` (Go's, in the
    judge's file; join `whsec_` and the key in code);
    `two_secrets_make_two_signatures`, each verified with its own.
  - `next_attempt`: each gap at both ends of the jitter; `Retry-After`
    shorter, longer, over 8 h, as a date, unreadable; none after the eighth.
  - Bodies: `chat` has one key; the `teams` body as above; an endpoint named
    `<!channel> <https://x|y>`.
  - Store: `an_alert_reaches_the_endpoints_it_concerns` (type, environment,
    install, two environments at once, disabled, made later: none);
    `an_endpoint_deleted_during_a_charge_doesnt_fail_it` and
    `…_disabled_…_gets_nothing` (two transactions);
    `a_lease_left_behind_is_taken_after_60_seconds`;
    `a_lost_eighth_attempt_ends_the_delivery`;
    `a_late_result_undoes_no_redelivery`;
    `an_environments_endpoints_go_with_it`; `the_delivery_log_is_pruned`
    (pending and legal hold: kept).
  - `a_webhooks_life_is_recorded` (`admin_changes.rs`): markers in the URL's
    path and query are in no audit row, a refused creation and a 410
    included.
  - Server: `a_2xx_is_delivered_whatever_its_body` (204, 200, `endless`);
    `a_redirect_is_a_failure` (the target got nothing);
    `a_410_disables_the_endpoint` (what waited is cancelled, one record by
    `system`) and `a_410_from_a_replaced_url_doesnt`;
    `each_attempt_is_signed_afresh` (fail, rotate, retry later: same ID and
    body, new time, both secrets verify; after 24 h one);
    `a_second_rotation_drops_the_oldest_secret`;
    `a_delivery_ends_after_eight_attempts`;
    `a_receiver_that_hangs_delays_no_other`;
    `no_connection_is_held_while_sending`; `two_replicas_deliver_once` (the
    second passes while the receiver holds the first request);
    `a_restart_loses_nothing`; `a_test_goes_to_its_endpoint_alone`;
    `a_redelivery_keeps_the_webhook_id`; `a_disabled_endpoint_is_quiet` (409s,
    enabled again, nothing old sent);
    `private_hosts_need_the_switch_and_metadata_never_passes` (when saved,
    and at a send after the switch was turned off); `plain_http_is_refused`
    (`app_from` with `allow_plain_http: false`, the switch on);
    `sekishos_own_addresses_are_refused`;
    `the_url_and_the_secret_are_never_answered_back` (nor in clear in any
    column, nor logged); `no_body_in_the_delivery_log` (markers in the event
    and in the answer); `an_unreadable_secret_sends_nothing`;
    `an_unknown_event_type_is_refused`.
  - e2e `alerts` (`#[ignore]`, as every e2e test), with both replicas
    running: `a_signed_test_event_arrives_once` (the signature computed again
    over the raw body; still one request after 10 s);
    `a_failed_delivery_is_tried_again` (`500-then-200`: two requests, one
    `webhook-id`, both in the delivery log).
- [ ] **Step 4: Run** them. Expected: FAIL.
- [ ] **Step 5: Implement.** Then on Windows: `cargo test -p` for
  `sekisho-core`, `-store`, `-testkit` and `-server`, `cargo test -p
  sekisho-e2e --no-run`, fmt, clippy. PASS.
- [ ] **Step 6: Docs.**
  - `docs/alerts.md`: endpoints and the three formats; that only
    `webhook.test` is sent until Task 15, and which types can be chosen;
    rotation, retries, 410, pausing, the delivery log and how long it is
    kept, private receivers. **For receivers:** verify the raw body before
    parsing it, with a Standard Webhooks library; try each signature;
    refuse a time more than 5 minutes off; keep each `webhook-id` for at
    least 24 hours, since one can come twice. **For admins:** a chat tool's
    URL is itself the secret and the tool checks no signature; everyone in
    the channel reads the alert; allowing private addresses lets Sekisho
    reach into your network; after a leaked secret, the old one signs for
    24 hours more, so make a new endpoint and delete the old; when an admin
    leaves, look at the endpoints they made. **Teams:** its flow must accept
    "Anyone"; "delivered" means that the service took it, not that a message
    was posted. None of the chat tools was tried live: say so.
  - `docs/running.md`: webhook hosts among the places Sekisho reaches itself
    (no proxy: a closed network needs a direct route);
    `SEKISHO_ENCRYPTION_KEY` seals webhooks' URLs and secrets;
    `SEKISHO_E2E_PLAIN_HTTP` covers webhooks. `docs/audit.md`: the five
    events, OCSF's row (Entity Management), the reason `no_environment`,
    "How long records are kept" and the legal hold (the delivery log),
    "What isn't recorded" (tests, redeliveries, failed deliveries).
    `docs/api.md`: the routes, and the URL and secret under Conventions.
    `docs/environments-and-keys.md`: deleting an environment deletes its
    webhooks. `docs/README.md`: the page, and what isn't proven end to end.
    `README.md`: the status paragraph, one clause.
- [ ] **Step 7: Review** by three reviewers and a judge; ask, then commit
  `feat(alerts): signed webhooks with an outbox, retries and rotation (D362,
  D363)`.
- [ ] **Step 8: On GitHub,** once the owner has pushed: the push's run
  passes, then once `gh workflow run ci.yml -f suites="alerts"`. A failure is
  investigated and fixed in a commit of its own. Then the as-built note.

~~~~

**9. Task 15, its files**

Old:
~~~~
  `crates/sekisho-server/src/alerts/mod.rs` (the event types, severity,
  the `chat` line for each)
- Test: `crates/sekisho-store/tests/alerts.rs`, e2e `alerts`
~~~~
New:
~~~~
  `crates/sekisho-server/src/alerts/mod.rs` (the line for each type),
  `crates/sekisho-core/src/audit.rs` and
  `crates/sekisho-server/src/api/audited.rs` (two new events)
- Test: `crates/sekisho-store/tests/alerts.rs`, e2e `alerts`
~~~~

**10. Task 15, its docs**

Old:
~~~~
  that opt in), `docs/catalogs.md` (quarantine alerts)
~~~~
New:
~~~~
  that opt in), `docs/catalogs.md` (quarantine alerts), `docs/audit.md`
  (the two events), `docs/api.md` (`thresholds`, and `alerts` in a budget's
  status)
~~~~

**11. Task 15, its interfaces**

Old:
~~~~
  text, environment, the payer's kind; the person's name only for an
  endpoint with `include_person_names`).
- An endpoint receives an alert when its `events` include the type (empty
  means all) and, if it names an environment, the alert is about it.
- `alerts_sent` makes an alert once per (budget, window, threshold), even
  when two replicas see the crossing.
~~~~
New:
~~~~
  text, environment, the payer's kind) and the severity. A person's name
  goes in `Alert::person_name`, never in `data`: Task 14 adds it for an
  endpoint with `include_person_names`.
- Every alert goes through Task 14's `webhooks::enqueue`, in the event's
  transaction, which chooses the endpoints. `environments` is the budget's
  or its key's environment, none for a person's budget across all of them;
  every environment that lists a quarantined entry; none for
  `audit.write_failed`, which only endpoints of the whole install get.
- `alerts_sent` makes an alert once per (budget, window, threshold), even
  when two replicas see the crossing. The row is written whether or not an
  endpoint exists.
- **Recorded and shown (9.6, decided):** each row of `alerts_sent` comes
  with an audit record in the same transaction, by `system`, about the
  budget: `budget.threshold_crossed` or `budget.exhausted`, with the window,
  threshold, spend and limit in `details`. `GET /api/v1/budgets/{id}/status`
  answers `alerts`: the thresholds crossed in the current window, each with
  its time.
~~~~

**12. Task 15, its tests**

Old:
~~~~
  person_only_when_opted_in`; `lost_records_alert_at_most_every_10_
  minutes`.
~~~~
New:
~~~~
  person_only_when_opted_in` (in each format); `lost_records_alert_at_most_
  every_10_minutes`; `a_crossing_is_recorded_and_shown_without_an_endpoint`.
~~~~

**13. Task 15, its last steps**

Old:
~~~~
- [ ] **Step 4: Run** the tests and e2e `alerts` and `spend` once. PASS.
- [ ] **Step 5: Docs** as listed. Ask, then commit `feat(alerts): budget,
  quarantine and lost-record alerts, sent once`.
~~~~
New:
~~~~
- [ ] **Step 4: Run** the tests on Windows. PASS.
- [ ] **Step 5: Docs** as listed; `docs/alerts.md` no longer says that only
  the test event is sent. Review, ask, then commit `feat(alerts): budget,
  quarantine and lost-record alerts, sent once`.
- [ ] **Step 6: On GitHub,** after the push's run: `alerts` and `spend`,
  once. Then the as-built note.
~~~~

**14. Task 17, Step 1**

Old:
~~~~
  - a budget crossing 80 % and 100 % sends one signed alert each to a
    `standard` endpoint and a `chat` endpoint; a quarantine alerts;
~~~~
New:
~~~~
  - a budget crossing 80 % and 100 % sends one signed alert each to a
    `standard`, a `chat` and a `teams` endpoint, leaves one record each and
    shows both in its status; a quarantine alerts;
~~~~

Task 16 needs no change: edit 4 covers its order of runs.

### Release 1 design: `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`

**15. Section 9.6, how they are sent**

Old:
~~~~
    failure, 410 disables the endpoint, `Retry-After` is honoured; a
    delivery log without bodies; test and redeliver; sent only through
    `sekisho-outbound` over `https://`, to private hosts only when an
    admin allows it;
  - **formats and repeats (our call, D363):** each endpoint has a
    `format`, `standard` or `chat` (a body with a top-level `text` that
    Slack's and Teams' workflow webhooks read); one alert per budget,
    window and threshold, with a severity; a per-person budget's alert
    names the person in a chat body only when the endpoint opts in;
~~~~
New:
~~~~
    failure, 410 disables the endpoint, `Retry-After` is honoured up to 8
    hours; a delivery log without bodies, kept as long as usage records;
    test and redeliver; a disabled endpoint gets nothing, and nothing old
    when it is enabled again; sent only through `sekisho-outbound`, always
    over `https://`, to private hosts only when an admin allows it;
  - **formats and repeats (our call, D363; `teams` added 2026-12-28):**
    each endpoint has a `format`: `standard`; `chat`, a body with `text`
    alone, for Slack, Mattermost and Google Chat; or `teams`, an Adaptive
    Card, the body Microsoft documents for Teams' workflow webhooks. One
    alert per budget, window and threshold, with a severity; a per-person
    budget's alert names the person, in any format, only when the endpoint
    opts in;
~~~~

**16. Section 9.6, chat tools**

Old:
~~~~
  incoming webhook takes the alerts through the `chat` format (D363); it
~~~~
New:
~~~~
  webhook takes the alerts through the `chat` or `teams` format (D363); it
~~~~

**17. The security section**

Old:
~~~~
  refuse private, link-local and loopback addresses unless an admin allows
  that host **(our call)**.
~~~~
New:
~~~~
  refuse private and loopback addresses unless an admin allows that host,
  and link-local, metadata, multicast and reserved ones always; an IPv4
  address inside a NAT64 or 6to4 one is judged as itself **(our call;
  ranges added 2026-12-28)**. The same check guards every destination.
~~~~

**18. Section 14, plan 6's calls**

Old:
~~~~
  outbox and about 24 hours of retries (D362); a `chat` format, one alert
  per budget, window and threshold, and persons named only by opt-in
  (D363); one `model_calls` row per request, charged once (D364), an
~~~~
New:
~~~~
  outbox and about 24 hours of retries (D362); a `chat` and a `teams`
  format, one alert per budget, window and threshold, and persons named
  only by opt-in (D363); one `model_calls` row per request, charged once
  (D364), an
~~~~

### Decisions: `.claude/skills/auditing-sekisho-docs/decisions.tsv`

Only the second, descriptive column changes. The tabs stay.

**19. D362**

Old:
~~~~
about 24 hours of retries, 410 disables, sent only through sekisho-outbound; replaces the per-install secret
~~~~
New:
~~~~
about 24 hours of retries, 410 disables, sent only through sekisho-outbound and always over https; replaces the per-install secret
~~~~

**20. D363**

Old:
~~~~
Each webhook endpoint has a format, standard or chat (a top-level text); one alert per budget, window and threshold, with a severity; a person named in a chat body only by opt-in;
~~~~
New:
~~~~
Each webhook endpoint has a format, standard, chat (text alone) or teams (an Adaptive Card, added 2026-12-28); one alert per budget, window and threshold, with a severity; a person named only by opt-in;
~~~~

After the edits, run the `auditing-sekisho-docs` skill. The plan's as-built note
and the ledger are the coordinator's.
