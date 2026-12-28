# Task 14 Part B report: signed webhooks

Status: DONE_WITH_CONCERNS. **"Fix round 1", at the end, is the current state:** the sections before it describe the
work as it went to review, and their counts and concerns are of that time. Steps 3 to 6 are done. Step 7 (review, commit) and Step 8 (GitHub) are not.
Nothing is committed or staged. HEAD is `e9ca92e`.

Two builders worked on this. The first wrote nearly all of it and was stopped before its last test run and its report.
The second (this report) checked that work against the brief by reading all of it, changed what is listed below, and
ran everything on the final code.

## What is built, by the brief's parts

| Part | Where |
|---|---|
| Migration `0032`: the four webhook tables, `budgets.thresholds`, `alerts_sent` | `crates/sekisho-store/migrations/0032_webhooks_and_alerts.sql` |
| `EventType`, `enqueue`, `enqueue_test`, `redeliver`, `claim_delivery`, `finish_attempt`, endpoints' create, change, delete and rotation | `crates/sekisho-store/src/webhooks.rs` |
| `WebhookRecord`; the delivery log's deletion; an environment's endpoints deleted and recorded | `crates/sekisho-store/src/audit/{change,retention}.rs`, `src/environments.rs` |
| The five events; `AUDITED` and `ELSEWHERE` | `crates/sekisho-core/src/audit.rs`, `crates/sekisho-server/src/api/audited.rs` |
| The routes, on the `admin` router | `crates/sekisho-server/src/api/{webhooks,mod}.rs` |
| The three bodies; the signature; `Deliverer`, `next_attempt`, the checks before a send | `crates/sekisho-server/src/alerts/{mod,sign,deliver}.rs` |
| `start_webhook_delivery`, every second, on the database's clock | `crates/sekisho-server/src/{app,main,lib}.rs` |
| The receiver, merged in the mock | `crates/sekisho-testkit/src/{webhooks,lib,main}.rs` |
| Tests | `crates/sekisho-store/tests/{webhooks,admin_changes,retention}.rs`, `crates/sekisho-server/tests/webhooks.rs`, unit tests in `alerts/`, `crates/sekisho-e2e/tests/alerts.rs` |
| Docs | `docs/alerts.md` (new), `docs/{README,api,audit,environments-and-keys,running}.md`, `README.md` |

Every test the brief names exists under that name. No dependency was added; `Cargo.lock` is unchanged.

### The security parts, as read in the code

- **Addresses.** Saving and every send call `reachable`: `is_own_address`, then `resolve_checked`, then
  `is_own_address` again with Sekisho's own names resolved anew. `Outbound::open` then resolves and checks once more
  and connects only to the addresses it checked. It follows no redirect. `http://` passes only with
  `allow_plain_http`; `allow_private_network` doesn't open it.
- **Secrets.** The URL and both secrets are sealed. The secret is answered by `POST` and `rotate-secret` alone, the
  URL never. `NewWebhook`, `WebhookPatch`, `Claim`, `Destination` and `SigningSecret` have a `Debug` without them;
  the API's body types have none.
- **Rights.** Admins only: a person and an auditor get 403 (tested).
- **Audit.** `webhook.disabled` is written by a 410 alone, by `system`. Records hold the URL's host only.

## What the second builder changed, and why

1. `format` may be left out of `POST /api/v1/webhooks` and is then `standard`. The migration has that default, but
   the route required the field. Test in `an_endpoint_is_made_read_changed_and_deleted`; `docs/alerts.md` says it.
2. `a_redelivery_outlives_the_pruning_it_met` (`tests/retention.rs`) copied `redeliver`'s SQL, so it would have passed
   had `redeliver` lost its lock on the message. It now runs the real `redeliver`, stopped half way by a row lock.
3. New test `at_most_eight_are_sent_at_once`: nothing covered the limit of 8.
4. `webhook.` joins `CHANGES` in `crates/sekisho-testkit/src/audit.rs`, the list of events that record a change. This
   file isn't in the brief's list.
5. One over-long line wrapped in `docs/alerts.md`.

Nothing else of the first builder's work was found wrong.

## Would the tests fail if the behaviour broke?

Twenty-one behaviours were broken one at a time in the source, the related tests run, and the source restored (hashes
compared after). A test failed for 20:

- **Store:** `for share` in `enqueue`; the message lock in `redeliver`; the second look before pruning; `attempts`
  and the lease compared in `finish_attempt`; the lost eighth attempt; disabled endpoints skipped; a 410 cancelling
  the queue; a 410 from a replaced URL.
- **Signing:** the old secret signing for 24 hours, not signing after, and coming second; the attempt's own time.
- **Sending and saving:** own addresses at a send, by name and by resolved address; `Retry-After`; the limit of 8;
  plain HTTP; user info; the check when `PATCH` changes only `allow_private_network`.

**One survived:** passing `true` for `allow_private` to `Outbound::open`. `reachable` refuses the same address just
before, so no test sees the difference. The second check matters only if DNS changes between the two, which no test
covers.

The first builder left no record of the tests failing before the code existed (Step 4), so that can't be confirmed.

## Final runs, on Windows, on the final code

With `SEKISHO_TEST_POSTGRES_URL` set to the shared test server (plain PostgreSQL 18).

| Command | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | clean |
| `cargo test -p sekisho-e2e --no-run` | compiles, `tests/alerts.rs` too |
| `cargo test -p sekisho-core -p sekisho-store -p sekisho-testkit -p sekisho-server --no-fail-fast` | **997 passed, 0 failed, 0 ignored** |

By crate: core 163, store 473, testkit 59, server 302. A script found every relative link and anchor in `docs/` and
`README.md` to resolve.

## Not run

- The e2e tests, `alerts` included: compiled only.
- The tests of the other crates (`sekisho-hooks`, `-auth`, `-mcp`, `-gateway`, `-cli` and so on): clippy compiled them
  against the changed store, nothing more.
- Anything on Linux, and a delivery over real TLS: the tests' receivers speak plain HTTP.
- Any real chat tool. `docs/alerts.md` says so.

## Deviations from the brief

- `Deliverer` also holds the `SecretBox`, which it needs to open the URL and the secrets. `run_due_while` is `run_due`
  with a condition, so that nothing is claimed once shutdown began.
- `webhook.disabled` has `{"status": 410}` in its details, which the brief doesn't ask for.
- `a_receiver_that_hangs_delays_no_other` waits out a 3 s deadline. That is a receiver's deadline, not a schedule.
  (Gone since fix round 1, J9.)

## Concerns (before the review; 1, 2 and 4 are fixed in round 1)

1. **`docs/README.md` lists webhooks among what is proven end to end,** but the `alerts` suite has never run. It is
   true only once Step 8 passes. If the suite fails, that sentence has to go or wait.
2. **A rare deadlock is possible, found by reading and not reproduced.** Deleting an endpoint and pruning old messages
   both delete rows of `webhook_deliveries`, in no common order. If the two meet on several rows, PostgreSQL ends one.
   Pruning gives up after 1 s and runs again an hour later; an admin's deletion could answer a 500 and work when
   repeated.
3. **An older replica in a rolling upgrade** can't read an event type a newer one adds: its `claim_delivery` fails on
   that row and it sends nothing until it is upgraded. The newer replicas go on sending. No type is new today.
4. A `PATCH` of `allow_private_network` alone answers a 500 when the stored URL can't be opened (a changed
   `SEKISHO_ENCRYPTION_KEY`). Giving the URL too works, as `docs/alerts.md` says to.

## Fix round 1

J1 to J12 of `task-14b-review-judge.md` are done as its "Fix" texts say. Nothing was done for the dismissed findings or
for "Later". No fix turned out wrong against the code. The plan, design, index and brief weren't touched.

"Break" is the behaviour broken once in the source, with the tests that then failed. The breaks were run on
`sekisho-store` (`webhooks`, `retention`, `admin_changes`) or `sekisho-server` (`--lib`, `webhooks`). The source was
restored after each, and its hashes compared at the end.

| # | What changed | Break, and the test that failed |
|---|---|---|
| J1 | `docs/alerts.md`: after a leak, rotate and put the new secret in the receiver in place of the old one | none, text |
| J2 | `docs/README.md`: webhooks are out of "proven end to end"; the "not proven" list says plain HTTP receivers only, no `https://`, no real chat tool | none, text |
| J3 | `delete_webhook_messages` locks the endpoints `for share` first | Without that lock: `the_delivery_log_waits_for_an_endpoint_that_is_deleted` (new) |
| J4 | `webhook_url` answers a Validation for `allow_private_network` that says to give `url` too, so 422, not 500 | With the `Decode` error: `an_unreadable_secret_sends_nothing` |
| J5 | At a send `reachable` gets `true`, and `Outbound::open` alone judges private addresses | `open` given `true`: `private_hosts_need_the_switch_and_metadata_never_passes` |
| J6 | `chat_text` puts a zero-width space after `@` and between `]` and `(`; `docs/alerts.md` says so | Without the first, and without the second: `a_chat_body_is_one_text_that_calls_nobody`, each time |
| J7 | Test only | Without `skip locked`, and without any lock: `an_endpoint_being_claimed_is_passed_over` (new), each time |
| J8 | Test only | `WebhookFormat::Standard`; `person_name: None`; `include_person_names: false`: `a_chat_and_a_card_reach_their_receivers` (new), each time |
| J9 | `a_receiver_that_hangs_delays_no_other` uses a receiver that is held and released; the deadline has its own test, `a_receiver_that_hangs_is_cut_off`, at 200 ms | Not asked for. One send at a time: `a_receiver_that_hangs_delays_no_other` and two others. The new deadline test wasn't broken |
| J10 | `docs/alerts.md`: remember each `webhook-id` for at least three days, and why | none, text |
| J11 | `docs/alerts.md`: the first attempt's second, bursts, and eight receivers that don't answer | none, text |
| J12 | `docs/alerts.md`: `attempts`, `log`, and the message that got the 410 | none, text |

Beyond the judge's text: J6's test also has a person's name with both marks, and checks that the line reads the same
without the zero-width spaces.

For J3, the test shows the order of the locks. The deadlock itself wasn't reproduced here; two reviewers did that.

### Final runs, on Windows, on the final code

With `SEKISHO_TEST_POSTGRES_URL` set to the shared test server, as before.

| Command | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | clean |
| `cargo test -p sekisho-e2e --no-run` | compiles |
| `cargo test -p sekisho-core -p sekisho-store -p sekisho-testkit -p sekisho-server --no-fail-fast` | **1001 passed, 0 failed, 0 ignored** |

By crate: core 163, store 475, testkit 59, server 304. That is four more than before: the three new tests above and
`a_receiver_that_hangs_is_cut_off`. Every relative link and anchor in `docs/` and `README.md` resolves (682).

### What is left

- The e2e tests were compiled, not run. After Step 8 passes, `docs/README.md` gets J2's second wording.
- "Not run" above still holds: the other crates' tests, Linux, TLS, real chat tools.
- Concern 3 (an unknown event type stops a replica) stays, as a note for whoever adds a type.
- For the commit: `crates/sekisho-testkit/src/audit.rs` is part of the change, though the brief doesn't list it.
