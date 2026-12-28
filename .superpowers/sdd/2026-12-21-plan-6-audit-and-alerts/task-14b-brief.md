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
  entry, then endpoints, then outbox rows, then deliveries, the deletion of
  old messages too.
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
  Each send checks the last two again, with `OwnAddresses` resolved anew;
  there the rule for private addresses is `Outbound::open`'s, which judges
  the addresses it connects to.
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
  function that every line passes escapes `&`, `<` and `>`, and puts a
  zero-width space after `@` and between `]` and `(`, which Mattermost reads
  as mentions and links, so a name can't call a channel or disguise a link.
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
    least three days, since one can come twice, and more than two days later
    with `Retry-After`. **For admins:** a chat tool's
    URL is itself the secret and the tool checks no signature; everyone in
    the channel reads the alert; allowing private addresses lets Sekisho
    reach into your network; after a leaked secret, rotate and at
    once put the new one in the receiver **in place of** the old: only the
    receiver can stop trusting it; when an admin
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

---

