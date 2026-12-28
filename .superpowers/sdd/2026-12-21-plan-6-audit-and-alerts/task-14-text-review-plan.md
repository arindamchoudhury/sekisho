# Task 14 text review: plan and decisions

Reviewed: Task 14 at `fa87375`, against the design, section 14, the Global
Constraints, Task 15 and the code as Tasks 9 to 13b left it. Read only; nothing
was run. ACH read at `16928ae` (v1.5.2-4), Obot at `145ca3fe1` (v0.30.0-4).

Several findings touch migration `0032`. sqlx checks an applied migration's
checksum, so what Task 15 needs in it has to be right in Task 14.

## Important

### P1. The admin records have no names, and the tests that hold them aren't listed

**Text:** "Each write is an admin record (Task 9's rule); the URL's host only,
never its path or query, is recorded." and the **Files** list.

**Evidence:**
- `EVENTS` (`crates/sekisho-core/src/audit.rs:588`) has one webhook event,
  `webhook.disabled`. `AuditEvent::new` refuses any other name in debug and
  test builds.
- `crates/sekisho-server/tests/audit_coverage.rs` fails until every changing
  route is in `api/audited.rs`'s `AUDITED`. Six new routes are. It also reads
  `ELSEWHERE`, where `webhook.disabled` is `Writer::Pending(14)`
  (`audited.rs:511`): this task must turn that into `Writer::By`.
- None of `sekisho-core/src/audit.rs`, `api/audited.rs`, `api/mod.rs` (the
  routes) or `sekisho-store/src/audit/change.rs` (the state type, D378) is in
  **Files**, and `docs/audit.md`, which lists every event, isn't in **Docs**.
- `test` and `redeliver` change no setting. Under "each write is an admin
  record" one implementer adds events, another uses `Audit::None(why)`.
- Failing case: an admin changes a Slack URL to another URL on the same host.
  Only `url_host` is in the state, so `before` equals `after`, and "a call that
  changes nothing writes no record" (D378) leaves no trace that alerts now go
  elsewhere. D378 solves this for secrets: one that is given is always
  recorded as replaced.

**Replace with:** "Each write is an admin record in the change's transaction
(D358, D378): `webhook.created`, `webhook.updated`, `webhook.deleted`,
`webhook.secret_rotated`, `webhook.enabled`, `webhook.disabled` (by an admin,
or by `system` with `details.status` 410), `webhook.tested` and
`webhook.redelivered` (with the delivery's ID). The target is the endpoint
(`webhook`, its ID and name). The state, `WebhookRecord`, has the name,
`url_host`, format, events, environment, `include_person_names`,
`allow_private_network` and `disabled`. A URL that is given is always recorded
as replaced (`details.url_replaced`), never compared. The path and query are in
no record, answer or log line."

Add to **Modify**: `crates/sekisho-core/src/audit.rs` (`EVENTS`),
`crates/sekisho-store/src/audit/change.rs`, `crates/sekisho-store/src/lib.rs`,
`crates/sekisho-server/src/api/{mod,audited}.rs` (the routes in the `admin`
router; `webhook.disabled` no longer pending),
`crates/sekisho-server/src/main.rs` (it starts every loop, `:1081-1099`;
`app.rs` only defines them). Add to **Docs**: `docs/audit.md`. Add to **Test**:
`a_replaced_url_on_the_same_host_is_recorded`, in
`crates/sekisho-store/tests/admin_changes.rs`.

### P2. The outbox can't carry what Task 15 and `webhook.test` need

**Text:** "`webhook_outbox (id uuid, event_type, payload jsonb, created_at)`".

**Evidence:** nothing says who turns an outbox row into `webhook_deliveries`
rows, or when, and Task 14 names no function for Task 15 to call from
`model_calls.rs`. With the columns as given:
- **The test event.** If the delivery loop fans rows out by `events`, a
  `webhook.test` for one endpoint reaches every endpoint whose `events` is
  empty (Task 15: "empty means all"). The row can't name its endpoint.
- **The environment.** Task 15 sends an environment's endpoint only alerts
  "about it". The row has no environment. A quarantine is about every
  environment that lists the entry, so one column isn't enough either.
- **The person.** `include_person_names` is per endpoint, but the payload is one
  per event. Unless the name is kept apart, an endpoint that didn't opt in gets
  it (D363).
- **Time.** Matched in the loop, an endpoint added a minute after a budget was
  exhausted gets the old alert; matched at the event, it doesn't.

**Replace with:** "`webhook_outbox (id uuid, event_type, severity, data jsonb,
person_name text NULL, environment_ids uuid[] NOT NULL DEFAULT '{}',
occurred_at)`; `data` never holds a person's name.
`webhooks::enqueue(conn: &mut PgConnection, alert: &Alert) -> Result<()>` is
the only writer: in the caller's transaction it inserts the row and one
delivery for each endpoint that isn't disabled, whose `events` is empty or
includes the type, and whose `environment_id` is null or in
`environment_ids`. Endpoints added later don't get it.
`webhooks::enqueue_test(conn, endpoint)` inserts one delivery, for that endpoint
alone. The body is rendered at delivery, for the endpoint's format, and
`person_name` is put in only where `include_person_names` is on. Task 15 calls
`enqueue`." Test: `a_test_reaches_only_its_endpoint`.

### P3. One row per endpoint and event can't be both the queue and the log

**Text:** "`webhook_deliveries (… attempt smallint, next_attempt_at, status …)`,
unique `(endpoint_id, outbox_id)` per delivery chain", "the log keeps status,
duration and a one-line error", and `POST …/{delivery}/redeliver`.

**Evidence:** with that unique key, each attempt overwrites the last one's
status, error and duration, so after eight attempts the "log" shows one. A
redelivery can't insert a second row for the same endpoint and event, so it must
reset the row and erase the failure it repeats. An implementer who reads
"attempt" as one row per attempt hits the unique key on the second. The research
asked for a "per-endpoint attempt log" (`plan-6-standards.md`, section 3), and
D362 decides "a delivery log" with "test and redeliver". The state after the
last attempt isn't named either.

**Replace with:** "`webhook_deliveries (id uuid, endpoint_id … ON DELETE
CASCADE, outbox_id, state text CHECK (state in ('pending','delivered',
'failed','cancelled')), attempts smallint, next_attempt_at, claimed_until,
created_at, finished_at)`, unique `(endpoint_id, outbox_id)`; `webhook_attempts
(delivery_id … ON DELETE CASCADE, attempt smallint, at, status smallint NULL,
error text NULL, duration_ms int, PRIMARY KEY (delivery_id, attempt))`. The
`webhook-id` is `outbox_id`; it has no column of its own. After the eighth
attempt the delivery is `failed` and the endpoint stays enabled. A redelivery
puts a finished delivery back to `pending` for one new series of attempts; the
numbers go on, the old attempts stay, and the `webhook-id` is the same. A
delivery still pending answers 409. Disabling an endpoint cancels its pending
deliveries." (`claimed_until` is how `catalog_sources` already lets one replica
work on a row without holding a transaction during a request, migration 0009.)

### P4. "`https://` only unless `allow_private`" contradicts D362

**Text:** "`https://` only unless `allow_private`".

**Evidence:** D362 and design 9.6: "sent only through `sekisho-outbound` over
`https://`, to private hosts only when an admin allows it". The switch allows a
private host, not plain HTTP. `Outbound::start` refuses `http://` unless
`allow_plain_http`, whose comment says "tests and the e2e build only"
(`sekisho-outbound/src/lib.rs`), so following the text means loosening that for
production. `allow_private` also doesn't make a host private: with it on, an
`http://` URL of a public host would send the alert, and the chat URL that is
itself the secret, in the clear. The tests don't need it:
`e2e/docker-compose.yml:88` sets `SEKISHO_E2E_PLAIN_HTTP`, and the server tests
set `allow_plain_http: true` (`tests/common/mod.rs:169`).

**Replace with:** "`https://` only, whatever the endpoint allows (`http://` only
with `SEKISHO_E2E_PLAIN_HTTP`, as for every other destination);
`allow_private_network` lets it reach a private or loopback address. A URL with
user info or a fragment is refused when it is saved (422)." Test:
`http_is_refused_even_for_a_private_host`.

### P5. Nothing ever deletes an outbox row, a delivery or an `alerts_sent` row

**Text:** migration `0032`; no retention is named.

**Evidence:** Task 12 is built. `sekisho-store/src/audit/retention.rs` knows
`audit_events`, `tool_calls`, `model_calls`, `spend_daily` and
`model_call_ids`, and nothing else. Neither Task 14 nor Task 15 adds the new
tables, and D351 puts them in no class. A payload can name a person, so it would
outlive the records it came from (a person's `model_calls` go after 90 days).
The research says the log is "kept with the audit's retention". `alerts_sent`
has no foreign key, so a deleted budget leaves its rows.

**Replace with:** add "Kept as long as usage records (D351, 90 days by default):
`apply_retention` deletes, by batch, outbox rows older than `usage_days` with no
pending delivery, their deliveries and attempts with them, and `alerts_sent` rows
that old. A legal hold stops it, as it stops the rest. They aren't audit
tables: no trigger, no `audit.retention_applied`. `alerts_sent.budget_id
REFERENCES budgets ON DELETE CASCADE`." **Modify**:
`crates/sekisho-store/src/audit/retention.rs`; **Docs**: `docs/audit.md` (how
long records are kept); **Test**: `crates/sekisho-store/tests/retention.rs`. Our
call, so the design (9.11, D351 or D362) says it too.

### P6. What happens to an environment's endpoint when the environment is deleted

**Text:** "`environment_id uuid NULL`".

**Evidence:** null means the whole install, and no foreign key is given. The
three readings differ: `ON DELETE SET NULL` widens a team's endpoint to every
environment's alerts, budgets and names included (against "fail closed … it
never widens"); `CASCADE`, as every other table with this column does, removes
it without a record, though `delete_environment`
(`sekisho-store/src/environments.rs:1454`) records each key it ends and names
the budgets that went; no action at all makes the delete fail with a database
error, a 500.

**Replace with:** "`environment_id uuid NULL REFERENCES environments ON DELETE
CASCADE`; null is the whole install, set only when the endpoint is made and
never by a deletion. `delete_environment` reads its endpoints under its lock and
records each as `webhook.deleted` with the reason `no_environment`." **Modify**:
`crates/sekisho-store/src/environments.rs`. Test:
`deleting_an_environment_deletes_its_endpoints_and_records_them`. In the API the
environment is given by name, as in every other body.

### P7. A disabled endpoint has no way back, and no route's body is given

**Text:** "`GET/POST /api/v1/webhooks`, `GET/PATCH/DELETE /api/v1/webhooks/{id}`"
and "`disabled_at, disabled_reason`".

**Evidence:** only the 410 rule writes `disabled_at`. No field clears it, so an
admin whose receiver answered 410 once by mistake has to delete the endpoint and
lose its secret and log. Nor can an admin pause one. No request or answer field
is listed, while the API refuses unknown fields and each earlier task named
them. Left open: whether `GET` shows the URL (a Slack URL is a secret), whether
the format or the environment can change, whether a test of a disabled endpoint
is refused.

**Replace with:** "Body of `POST`: `name` (1–100 characters), `url`, `format`
(`standard` by default), `events` (`[]` is all), `environment` (a name, or null
for the install), `include_person_names`, `allow_private_network` (both false by
default). `PATCH` takes the same fields but `environment`, and `disabled`:
`true` pauses the endpoint (`disabled_reason` `admin`), `false` enables it
again, after a 410 too. Answers have `id`, these fields with `url_host` in place
of `url`, `disabled_at`, `disabled_reason` (`admin` or `gone`),
`previous_secret_until` and `created_at`; `secret` only in the answers to `POST`
(201) and `rotate-secret`. The URL is never given back. Testing a disabled
endpoint, or redelivering to one, answers 409." Test:
`a_disabled_endpoint_can_be_enabled_again`.

### P8. The `chat` body isn't one Teams documents, and its `type` collides

**Text:** "`chat`: `{ "text": "<one line>" }` plus the same `type` and `data`
(D363; Slack and Teams workflow webhooks read `text`; whether each ignores the
other keys is checked in Step 4 …)".

**Evidence:**
- Our own research says otherwise: "Teams Workflows webhooks expect Adaptive
  Cards" (`plan-6-standards.md`, section 3, "Chat tools").
- Microsoft (page updated 2026-12-14): "Workflows webhooks support Adaptive Card
  and MessageCard payloads"
  (https://learn.microsoft.com/en-us/microsoftteams/platform/webhooks-and-connectors/how-to/connectors-using).
  The trigger's reference describes `type` as always `"message"`, with
  `attachments` (https://learn.microsoft.com/en-us/connectors/teams/). Sekisho
  would send `"type": "budget.exhausted"` and no attachment.
- Against it: the first page still shows a cURL example with only `text`. It
  expects the answer `1`, as the retired connectors gave, so it is likely left
  over. I couldn't test a real webhook, so a text-only body may yet work in some
  flows.
- The check comes in Step 4, after the format, its tests and the migration's
  `CHECK` are built. A flow that is started but posts nothing would still be
  logged as delivered.

**Replace with:** make the check part of Step 1, and: "`chat`: `{ "text": "<one
line>" }` and nothing else, for Slack, Mattermost and Google Chat; `teams`:
`{ "type": "message", "attachments": [one Adaptive Card with the line as a
TextBlock] }`. `format in ('standard','chat','teams')`." Then correct D363's row,
design 9.6 ("that Slack's and Teams' workflow webhooks read"), section 14 and
`decisions.tsv`. D363 is our call, so this needs no decision by the owner. If a
third format isn't wanted, the text and `docs/alerts.md` must say that Teams
isn't supported, not that it reads `text`.

### P9. No task records the alerts or shows them next to the budget

**Text:** Task 14's and Task 15's **Interfaces**.

**Evidence:** design 9.6, under "Budget alerts by webhook (decided)": "alerts are
recorded in the audit log and shown next to the budget". A quarantine has its
records already (`catalog.entry_quarantined`), and lost records have
`audit.records_lost`. A budget's crossing has neither: `EVENTS` has no name for
it, Task 15 lists none, and `GET /api/v1/budgets/{id}/status` (`BudgetStatus`:
spent and `resets_at`) isn't changed. Task 17's Step 1 doesn't ask for it either,
so nothing would notice. It matters most without an endpoint, where the record is
the only trace.

**Replace with** (in Task 15, which owns the crossing; `0032` needs no change for
it): "Each crossing is an audit record in the charge's transaction, by `system`,
about the budget: `budget.threshold_crossed` or `budget.exhausted`, with the
window, threshold, spend and limit in `details`; it is written whether or not an
endpoint exists. `GET /api/v1/budgets/{id}/status` answers `alerts`, the
thresholds in `alerts_sent` for the current window with their times." Add
`sekisho-core/src/audit.rs`, `api/audited.rs`, `docs/audit.md` and `docs/api.md`
to its files, and a line to Task 17's Step 1.

## Minor

### P10. What class the new address ranges get, their docs and their tests

**Text:** "`address.rs` (the ranges above; NAT64 and 6to4 judged by their
embedded IPv4)" and "Test: … `crates/sekisho-store/tests/address.rs`".

**Evidence:** `classify` has two refusals: `Private` (allowed with the switch)
and `Never`. The text says which for none of the seven ranges, so whether
198.18.0.0/15 works with the switch depends on the implementer. The same function
checks providers, MCP servers, agents, catalog sources and Git hosts, where these
addresses are `Public` today, so existing setups change too.
`tests/address.rs` doesn't exist, and `classify` and `judge` are private; the
tests are inline in `src/address.rs`. Obot (`pkg/safehttp/ip.go`) also unpacks
`64:ff9b:1::/48`, Teredo and `::/96`, and the research asked for the first.

**Replace with:** "`Never`: 0.0.0.0/8, 192.0.0.0/24, 240.0.0.0/4 with
255.255.255.255, multicast in both families, and `64:ff9b:1::/48` (its layout
isn't known from the address). `Private`: 198.18.0.0/15. This holds for every
destination Sekisho checks. Tests go in `src/address.rs`'s own module." Add
`docs/running.md` (its paragraph on outbound addresses, which also has to name
webhook receivers), `docs/providers-and-models.md` and `docs/catalogs.md` to
**Docs**.

### P11. `allow_private` is called `allow_private_network` everywhere else

**Evidence:** the catalog sources' and providers' columns, API fields and records
use `allow_private_network`, and `judge`'s refusal, which the admin would read in
the delivery log, says "which needs allow_private_network"
(`address.rs:208`): a field the webhook API would refuse as unknown.
**Replace** `allow_private` with `allow_private_network` in the migration, the
routes and the text.

### P12. Which event names Task 14 accepts and documents

**Evidence:** `events text[]` is set in Task 14, but the types are Task 15's. One
implementer accepts any text (a typo then never alerts), another only
`webhook.test`, so no useful endpoint can be made until Task 15. The docs describe
what works today, and after this task only the test event is sent.
**Add:** "The six types of Task 15 are a closed list in
`sekisho_core::alerts::TYPES`, made here; an unknown one is a 422 on `events`.
`webhook.test` always reaches the endpoint tested and can't be subscribed to.
Until Task 15, `docs/alerts.md` says that only the test event is sent." Add that
file to **Create**.

### P13. An endpoint at Sekisho's own address isn't refused

**Evidence:** `is_own_address` keeps MCP servers and agents off Sekisho's own
listeners ("which no MCP server or agent may be", `address.rs`), and the research
recommended "Sekisho's own addresses refused" for webhooks. The text dropped it
without saying why. With private addresses allowed, a webhook could post to the
hooks or services listener. Only an admin can set it, hence Minor.
**Add:** "Sekisho's own addresses are refused (`is_own_address`), when the URL is
saved and before each attempt."

### P14. An admin who leaves, and the endpoints they made

**Evidence:** `created_by` has no foreign key or stated use. D383 met the same
case for audit keys: `offboard` leaves them and lists them (`audit_keys_made`,
`offboarding.rs`). An endpoint can keep sending spend and names to a receiver the
person who left controls, and nobody is told.
**Add:** "`created_by uuid NOT NULL REFERENCES users`; an endpoint goes on when its
maker leaves, and offboarding's answer and record list those they made
(`webhooks_made`), as for audit keys." **Modify**: `offboarding.rs`,
`api/users.rs`; **Docs**: `docs/people-and-sign-in.md`.

### P15. A second rotation within the 24 hours

**Evidence:** there is room for one previous secret. A second rotation either
drops the first secret early or is refused; the text says neither.
**Add:** "A rotation during the overlap drops the older secret at once: the newest
two sign. `previous_secret_until` is 24 h after the last rotation." The docs say so.

## Questions for the owner

None. D362 and D363 are our calls, and the text needs to follow what the owner
decided (budget alerts by signed webhook, with a record), not change it.

## Checked and found right

- **Migration:** 0031 is the last one, so 0032 is right and 0033 stays for Task
  16; the Global Constraints say the same.
- **Who may read:** "admin only" agrees with D382 and D383 (an auditor reads no
  admin route, an audit key opens only the audit's three). Routes put in the
  `admin` router are covered by `an_auditor_changes_and_reads_nothing_else` and
  `an_audit_key_opens_nothing_else`, which read the router's source.
- **CLI:** none needed. No admin resource of this kind (budgets, providers, audit
  keys, settings) has a command.
- **D362:** the signature, the secret's form, the 24-hour overlap, a redirect as a
  failure, 410, `Retry-After`, no bodies in the log and a stable `webhook-id` all
  match the design. The delays add up to 23 h 35 min, "about 24 hours".
- **Sealing:** `SecretBox` is what provider keys use.
- **The thresholds column:** existing budgets get the default, which is the
  constant `THRESHOLDS` that `model_calls.rs` uses today; nothing changes until
  Task 15. `Crossing` is there as Task 15 expects it. With P2 and P12 settled,
  Task 14 compiles and makes sense alone.
- **CI:** `gh workflow run ci.yml -f suites="alerts"` takes a new suite's file
  name, and `all` finds it by itself.
- **The claims about `classify`** in "Found while writing" are still true.
- **ACH and Obot:** neither sends alerts by webhook. ACH points to a Prometheus
  alert; Obot's webhooks are MCP filters, and its `AppNotification` is a banner in
  the UI. Apart from Obot's address list (P10), they show no gap.

**Not checked:** a real Slack or Teams webhook; Slack's own page on extra keys;
the Standard Webhooks spec again (I relied on the research note).

## Counts

Critical 0, Important 9 (P1–P9), Minor 6 (P10–P15).
