# Task 14 text review: tests and docs

Reviewed: "### Task 14: Webhooks (D362, D363)" at `fa87375`, 2026-12-28.
Read only: nothing was built or run, except an HMAC computed by hand to check
a test vector. Paths are relative to the repository.

## Important

### 1. The `chat` body doesn't fit Teams, and the check comes after the code

**The task's words:** "`chat`: `{ "text": "<one line>" }` plus the same `type`
and `data` (D363; Slack and Teams workflow webhooks read `text`; whether each
ignores the other keys is checked in Step 4 against their docs and noted in
`docs/alerts.md`)."

**Evidence, read 2026-12-28:**

| Service | What its documentation says | `{"text","type","data"}` |
|---|---|---|
| Slack, [incoming webhooks](https://docs.slack.dev/messaging/sending-messages-using-incoming-webhooks/) (the page has no date) | A body of `text` alone is the basic example; others such as `blocks` may be added. A missing `text` is `no_text`, a malformed body `invalid_payload`. It says nothing about unknown keys | Not documented. Probably works: a [third party's test of 2026-10-05](https://slack.green/en/blog/slack-webhook-not-working) got `no_text`, not `invalid_payload`, for `{"foo":"bar"}`. Nobody I found tested `text` with an unknown key |
| Teams, [connector reference](https://learn.microsoft.com/en-us/connectors/teams/), "When a Teams webhook request is received" (updated 2026-12-18) | Two schemas only: Adaptive Cards and one MessageCard. In the first, `type` is required: "Value should always be "message"". No top-level `text` | **Contradicts the schema:** our `type` is `budget.threshold_crossed` |
| Teams, [how-to page](https://learn.microsoft.com/en-us/microsoftteams/platform/webhooks-and-connectors/how-to/add-incoming-webhook) (dated 2026-10-26, updated 2026-10-28) | One example posts `text` alone. The same page's "Supported payload formats" lists only Adaptive Card and MessageCard, and its code samples send a card | `text` alone is shown once; with another `type` it isn't |

So Microsoft's two pages disagree about `text` alone, and neither allows our
`type`. The failure is silent. The trigger accepts the request and the flow runs
afterwards, so the delivery log would say delivered for an alert nobody sees
(third parties report a 202 in that case; I found no Microsoft sentence on it,
and could not try a tenant). The research already said that Teams expects cards
and asked for a test of Slack (`plan-6-standards.md`, "Chat tools" and "Could
not verify"). Checking in Step 4, after Step 3 has fixed the format, the
`CHECK` constraint and the tests, is too late.

The extra keys also bring nothing: a chat tool can't show them.

**Replacement** for the body, the migration's `CHECK (format in
('standard','chat','teams'))` and D363 (our call, so it can change; also design
9.6, the plan's D363 row and `decisions.tsv`):

> Body, `chat`: `{ "text": "<one line>" }` and nothing else, the body Slack
> documents. Body, `teams`: the one Microsoft documents on both its pages,
> `{"type": "message", "attachments": [{"contentType":
> "application/vnd.microsoft.card.adaptive", "contentUrl": null, "content":
> {"$schema": "http://adaptivecards.io/schemas/adaptive-card.json", "type":
> "AdaptiveCard", "version": "1.2", "body": [{"type": "TextBlock", "text":
> "<the same line>", "wrap": true}]}}]}`. All formats carry the three
> `webhook-*` headers. Tests compare the whole body of each format, so an added
> key fails.

The smaller choice, if a third format isn't wanted: `chat` is `{"text"}` alone,
and `docs/alerts.md` doesn't promise Teams. Either way delete the "check Slack's
and Teams' current docs" sentence from Step 4, and have `docs/alerts.md` and
`docs/README.md` say that neither was tried with a real Slack or Teams, unless
the owner tries both by hand, and that "delivered" means only that the service
took the request.

### 2. The spec has no usable `v1` test vector

**The task's words:** "signatures match the Standard Webhooks spec's published
test vector".

**Evidence:** [the spec](https://github.com/standard-webhooks/standard-webhooks/blob/main/spec/standard-webhooks.md)
(`main`, 2026-12-28) prints an example signature
`v1,K5oZfzN95Z9UVu1EsfQmfVNQhnkZ2pj9o9NDN/H/pI4=` but **never the `whsec_`
secret it was made with**, so it can't be recomputed. Its only complete vector
is for `v2a` (Ed25519), which Task 14 doesn't build. The complete `v1` vector is
in the project's reference libraries,
[`libraries/go/webhook_test.go:234-238`](https://github.com/standard-webhooks/standard-webhooks/blob/main/libraries/go/webhook_test.go).
I recomputed it and it matches. An implementer who doesn't find one is likely to
make one with the code under test, which proves nothing.

**Replacement:**

> `the_reference_librarys_vector_is_signed_alike`: secret
> (published example, `whsec_` prefix left out) `MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw`, ID `msg_p5jXN8AQM9LWM0D4loKWxJek`,
> timestamp `1614265330`, body `{"test": 2432232314}` give
> `v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=` (from
> `libraries/go/webhook_test.go` of `standard-webhooks/standard-webhooks`; the
> spec prints no secret for its own `v1` example). The key is the 24 bytes
> after decoding, so it also proves that `whsec_` and the base64 are taken off.

`sekisho_core::mac::hmac_sha256` exists and is tested against RFC 4231, so no
new crate is needed.

### 3. Plain HTTP: the task contradicts D362, and the client can't do it

**The task's words:** "`https://` only unless `allow_private`; `sekisho-outbound`
with a 15 s deadline"; "the test event reaches the mock's receiver, signed".

**Evidence:**

- D362 (the plan's table) and design 9.6 say `https://` always, "private hosts
  only when an admin allows". `allow_private` is about the address there, not
  the scheme.
- `Outbound` refuses `http://` unless `allow_plain_http`, documented as "tests
  and the e2e build only" (`crates/sekisho-outbound/src/lib.rs`, `Outbound` and
  `start`). It is separate from `allow_private`, a parameter of each request.
  Following the task means `Outbound::new(endpoint.allow_private)`, which also
  lets `http://` go to a **public** host once the box is ticked: alerts, with
  names, in clear text over the internet.
- The e2e mock needs both. `mock-model:8000` is on the Compose network, a
  private address, over plain HTTP; its `8443` listener never finishes a TLS
  handshake (`crates/sekisho-testkit/src/main.rs`, module docs). The stack sets
  `SEKISHO_E2E_PLAIN_HTTP: "1"` in an `e2e` build, which reaches
  `state.catalog().allow_plain_http`. The task names none of this.
- The server's in-process tests run with `allow_plain_http: true`
  (`tests/common/mod.rs`, `settings()`), so a test there that `http://` is
  refused needs its own settings, or it can't fail.

**Replacement:**

> `https://` only, whatever `allow_private` says. `http://` is taken only where
> `state.catalog().allow_plain_http` is on (`SEKISHO_E2E_PLAIN_HTTP`, an `e2e`
> build, and the in-process tests), at creation, at `PATCH` and at each attempt.
> `allow_private` allows private and loopback addresses, nothing else.
> Test `plain_http_is_refused_even_to_a_private_host`, with `app_from` and
> `allow_plain_http: false`: 422 at creation and at `PATCH`, and a delivery
> whose stored URL is `http://` fails without a connection. The e2e test makes
> its endpoint as `http://mock-model:8000/webhooks/…` with private addresses
> allowed.

`docs/running.md` says what `SEKISHO_E2E_PLAIN_HTTP` reaches ("catalog sources,
registries and agents"); webhooks join the list. If plain HTTP to a private
receiver is wanted for real installs, that is a new setting and D362 must say
so. A receiver with a private CA works today through the system's certificate
store; `docs/alerts.md` should say that.

### 4. Nothing says how the tests control time

**The task's words:** "during rotation both signatures are sent and after 24 h
one"; the schedule "0, 5 s, 5 min, 30 min, 2 h, 5 h, 8 h, 8 h with ±10 %
jitter"; "or hangs"; `retry_after_is_honoured`.

**Evidence:** the existing code passes the time in. `Store::apply_retention(now)`
and `Store::end_expired_sessions(now, …)` do one pass, a thin loop in
`crates/sekisho-server/src/app.rs` (`start_retention`, `start_session_ends`)
calls them, and `crates/sekisho-store/tests/retention.rs` runs years of time in
seconds. Tokio's paused clock is used only where there is no database
(`crates/sekisho-a2a/tests/client.rs`). It suits neither the store's tests nor
real sockets, and it doesn't move `OffsetDateTime` or PostgreSQL's `now()`. The
task names a "delivery loop" only. A loop that reads the clock itself can be
tested only by waiting or by rewriting rows, and with random jitter an exact
assertion is flaky.

**Replacement**, under Interfaces:

> One pass is a function that takes the time: `alerts::deliver_due(&state, now)`
> claims what is due at `now`, sends it and stores the outcome; the store's
> functions take `now` too and never call `now()`. `start_deliveries(state,
> every)` in `app.rs` only loops over it. `next_attempt(attempt, jitter,
> retry_after, now) -> Option<OffsetDateTime>` is pure, with `jitter` in
> −0.1..=0.1 passed in. The deadline is a field of the deliverer, 15 s in
> `main`. Tests call `deliver_due` with a later `now` instead of waiting; none
> sleeps longer than a second, and none starts the loop but the one that tests
> it.

### 5. Promised behaviour without a test

**The task's words:** Step 1's list.

**Evidence:** compared line by line with Interfaces, D362 and Review Focus 4,
which gives this task the receiver that hangs and the rotation "mid-retry". For
each row below, the behaviour could be missing with every listed test green.

| Promised | Test to add |
|---|---|
| Review Focus 4: a receiver that hangs | `a_receiver_that_hangs_is_a_failure`: with a deadline of 200 ms, the attempt is logged with an error, no status and a next attempt, and another endpoint's delivery in the same pass still arrives |
| Review Focus 4: rotation mid-retry; a replay window of 5 minutes at the receiver. **The task never says `webhook-timestamp` is the attempt's**; signed once, every retry after 5 minutes is refused by the standard's libraries | Interfaces: "`webhook-timestamp` is the attempt's time and each attempt is signed anew". `each_attempt_is_signed_afresh`: fail, rotate, retry 30 minutes later: same `webhook-id`, same body, new timestamp, and both secrets verify it |
| "about 24 h" of retries, then no more | `a_delivery_ends_after_its_last_attempt`: a receiver answering 500 gets exactly 8 requests, each gap within 10 % of the schedule, then nothing at `now` + 7 days, and the log shows it ended |
| "2xx is delivered". `Outbound::send` fails on a body over its `limit` (`lib.rs`, `send`), so with a small limit Slack's `ok` counts as a failure and the alert is sent 8 times | `a_2xx_is_delivered_whatever_its_body`: 204, 200 with a body, and 200 with a body that never ends: one request each. Use `Outbound::open`, which returns at the headers |
| "the new secret shown once"; URLs and secrets sealed | `the_url_and_the_secret_are_never_answered_back`: only the creation's and the rotation's answers have a secret; no answer has the URL's path or query, only `url_host`; no column of `webhook_endpoints` holds either in clear, nor does any captured log line |
| `POST …/redeliver` | `a_redelivery_keeps_the_webhook_id`: after a delivery that ended, one more request with the same ID; an unknown delivery, or another endpoint's, is 404 |
| `POST …/test` | `a_test_goes_to_its_endpoint_alone`, with two endpoints, and what it does for a disabled one |
| 410 "disables the endpoint (`webhook.disabled`, recorded)" | `a_410_disables_the_endpoint`: one `webhook.disabled` by `system` with the reason, its other waiting deliveries aren't sent, and what `PATCH` does to enable it again |
| A stored, unreadable URL or secret "refuses; it never widens" (Global Constraints) | `an_endpoint_that_cant_be_opened_sends_nothing`: another encryption key: no request, never an unsigned one, an error in its log |
| `sekisho-outbound`: "callers may pass a deadline under 30 s" | in `crates/sekisho-outbound/tests/open.rs`: a shorter deadline ends the wait, a longer one than 30 s doesn't lengthen it |
| The outbox outlives the process | `a_restart_loses_nothing`: a row written with no loop running is delivered by the first pass of a new `AppState` |

That only admins reach the routes needs no test of its own, if they are in the
`admin` router: `people.rs:139` and `audit_keys.rs:146` walk every route of it.

### 6. The audit events aren't named, and the coverage tests aren't in the plan

**The task's words:** "Each write is an admin record (Task 9's rule)";
"`webhook.disabled`, recorded"; the Files list.

**Evidence:** `sekisho_core::audit::EVENTS` is closed and holds only
`webhook.disabled`. The task names no event for creating, changing, deleting,
rotating, testing or redelivering, so two implementers will publish different
names in an API that SIEMs read. `crates/sekisho-server/tests/audit_coverage.rs`
fails until each of the six changing routes is in `AUDITED`
(`src/api/audited.rs`) with its events or a reason, until `webhook.disabled`
stops being `Writer::Pending(14)` once something writes it, and unless each name
appears in some code. `EVENTS`' own comment requires a row in `docs/audit.md`.
None of `sekisho-core/src/audit.rs`, `src/api/audited.rs`, `src/api/mod.rs`,
`sekisho-store/src/audit/change.rs` or `docs/audit.md` is in Files or Docs, and
the commit takes "the task's **Files** and **Docs** paths only".

**Replacement:** add those five and `crates/sekisho-store/tests/admin_changes.rs`
to Files and Docs, and to Interfaces:

> Events, added to `EVENTS`: `webhook.created`, `webhook.updated`,
> `webhook.deleted`, `webhook.secret_rotated`, and `webhook.disabled` (by a 410
> `system`, with the reason). The target is the endpoint, by ID and name;
> states hold `url_host`, format, events, environment and the two switches.
> `details.secret_replaced` marks a rotation, and a URL given again (its path is
> the secret; D378: always recorded as replaced, never compared). In `AUDITED`:
> `/test` and `/redeliver` are `Nothing("sends a message; the endpoint's
> delivery log has it")`. In `ELSEWHERE`, `webhook.disabled` becomes
> `Writer::By("a delivery that a receiver answered with 410")`.

With tests beside the others: `a_webhooks_life_is_recorded` in the store's
`admin_changes.rs`, whose URL has a marker in its path **and** its query, and
which searches every audit row, the failed creation and the 410 included.

### 7. The new address ranges have no class, and the docs of five features change

**The task's words:** "closes those"; "the new address ranges, NAT64 and 6to4
with a private IPv4 inside".

**Evidence:** `classify` answers `Public`, `Private` (allowed with
`allow_private_network`) or `Never`. The task doesn't say which each range gets,
so an endpoint with `allow_private` might or might not reach multicast or
`255.255.255.255`, and the test can't be written. It also names only the refused
half of NAT64: a classifier that refuses all of `64:ff9b::/96` passes, and
breaks every IPv6-only network with DNS64, where all IPv4 hosts resolve there.

It isn't only for webhooks. `check_destination` and `resolve_checked` guard
providers' base URLs (`sekisho-store/src/providers.rs:410`), catalog syncs
(`server/src/catalog/sync.rs:115`), MCP servers (`sekisho-mcp/src/{check,flow,
probe}.rs`) and every `Outbound` call. After the upgrade a source or MCP server
at, say, `198.18.0.5` is refused where it worked. Today's pages list what is
refused, and none is in the task's Docs: `docs/running.md:26-30`,
`docs/providers-and-models.md:64-67`, `docs/catalogs.md:155`, `docs/mcp.md:562`.

**Replacement:**

> `Never`: 0.0.0.0/8, 240.0.0.0/4 with 255.255.255.255, 224.0.0.0/4 and
> ff00::/8. `Private`: 192.0.0.0/24 and 198.18.0.0/15. NAT64 `64:ff9b::/96` and
> 6to4 `2002::/16` get the class of the IPv4 address inside, metadata included,
> so one with a public address stays `Public`. The documentation ranges stay
> as they are (tests use them).

The test: rows added to `addresses_are_classified` for the first and last
address of each range and the neighbours outside it, and
`64:ff9b::` with `203.0.113.10` (public), `10.0.0.1` (private) and
`169.254.169.254` (never, with `allow_private` too), the same under `2002:`.
Docs: the four pages above.

### 8. Pages that become wrong aren't in the list

**The task's words:** "Docs: `docs/alerts.md` (new …; linked from
`docs/README.md`), `docs/api.md`".

**Evidence and replacement** (the Global Constraints: a task "corrects anything
it made wrong elsewhere"):

| Page | What is wrong or missing after Task 14 |
|---|---|
| `docs/running.md:24-32` | The list of "some places" Sekisho reaches itself is what an admin opens a firewall from. Without webhook hosts, alerts never leave a closed network. `allow_private_network` is said to be for a source alone. And: no HTTP proxy, so a proxied network needs a direct route |
| the same, `SEKISHO_ENCRYPTION_KEY` | Encrypts webhook URLs and secrets too |
| the same, `SEKISHO_E2E_PLAIN_HTTP` | Webhooks too (finding 3) |
| `docs/audit.md` | "Changes": the events of finding 6; the OCSF table (`:806-807`) a row; "What isn't recorded": a test, a redelivery and a failed delivery, which the delivery log has |
| `docs/api.md` | The rows, and "Conventions": a webhook's URL is among the secrets never answered back; its `whsec_` secret is shown once |
| the four pages of finding 7 | The address ranges |
| `docs/README.md` | Besides the table's row, what is and isn't proven end to end: a signed test event reaches a mock; not a real Slack or Teams, nor retries, rotation or 410 unless e2e tests them |
| `README.md:36-75` | The status paragraph of what works today |

## Minor

### 9. Tests on the list that could pass without the behaviour

**The task's words:** the names in Step 1. **Evidence:** each case below.

- `retry_after_is_honoured`: after a first failure the next attempt is 5 s away
  anyway, so a `Retry-After` of 5 or less proves nothing, and the cap ("up to
  the next scheduled attempt's double") isn't tested. Replace: "at the second
  attempt (next in 5 min): 420 s is waited; 1 is not sooner than the schedule; 86400 is cut to
  10 min; an HTTP date works; text that is neither is ignored; on a 500 the
  header isn't read".
- `two_replicas_deliver_once`: two passes one after another prove nothing.
  Replace: "the receiver holds the first request until a pass by a second
  `Store` on the same database has ended; that pass sends nothing, the receiver
  has one request". `retention.rs`'s `two_runs_at_once_drop_and_record_once` is
  the model.
- `no_body_in_the_delivery_log`: with a receiver that answers an empty body it
  can't fail. Replace: "the answer and the event each hold a marker; neither is
  in any column of `webhook_deliveries`, in the deliveries route's answer or in
  the log".
- `a_redirect_is_a_failure`: must assert that the redirect's target got no
  request, and point at a path of the same mock that answers 200.
- `private_and_metadata_hosts_…`: at creation **and** at delivery, since DNS can
  change between them. Judge a stored URL whose address was allowed and whose
  switch an admin has since turned off.
- Both signatures "during rotation": verify each with its own secret; counting
  two entries passes when one secret signs twice. Say what a second rotation
  within 24 h does (the table holds one previous secret).

### 10. The receiver can't be in `main.rs`

**The task's words:** "`crates/sekisho-testkit/src/main.rs` (a webhook receiver
in the mock: records requests …)".

**Evidence:** `main.rs` is the binary `sekisho-mock-model`; `crates/sekisho-server/tests`
can use only the library's modules, as they do with `git_http`, `github` and
`mcp_server`. The mock's `record` middleware keeps "never the body itself", only
the model and `e2emark…` markers, but a signature needs the exact bytes. And a
path it doesn't skip is also logged as a provider's request in `/_requests`,
which other suites count.

**Replacement:**

> Create `crates/sekisho-testkit/src/webhooks.rs`: `router()`, used in process by
> the server's tests and merged in `main.rs`. `POST /webhooks/{answer}/{test}`
> answers by `{answer}` and keeps the headers and the raw body (base64);
> `GET /_webhooks/{test}` lists them, so each test sees only its own. `lib.rs`
> and `main.rs` name it in their docs; `main.rs`'s `record` skips `/webhooks/`.

### 11. Step 4 asks for a run that can come only after Step 5's commit

**The task's words:** "Step 4: Run the tests and e2e `alerts` once … PASS";
"Step 5: Docs as listed. Ask, then commit".

**Evidence:** since 2026-12-27 the e2e suites run only on GitHub Actions, from
pushed code (D386; Global Constraints; `CLAUDE.local.md`), and the owner pushes.
This is the first task built under the rule, and the constraint says only
"Where Tasks 14 to 17 say WSL2, read this". Task 14 doesn't say WSL2, so the
order stays impossible.

**Replacement:**

> - [ ] **Step 4: Quick tests on Windows:** `cargo test -p` for `sekisho-core`,
>   `-outbound`, `-store`, `-mcp`, `-testkit` and `-server`, `cargo test -p
>   sekisho-e2e --no-run`, fmt, clippy. PASS.
> - [ ] **Step 5: Docs** as listed; three reviewers and a judge; ask, then
>   commit `feat(alerts): …`.
> - [ ] **Step 6: On GitHub,** once the owner has pushed: the push's run (lint,
>   images, test, unix) passes, then once `gh workflow run ci.yml -f
>   suites="alerts catalogs"` (`catalogs` because syncs share the changed
>   address checks and client). A failure is investigated and fixed in a commit
>   of its own. Then the as-built note.

No registration is needed: the Makefile and the workflow take a suite by its
file, `crates/sekisho-e2e/tests/alerts.rs`, and `all` lists the folder. Each test
needs `#[ignore]`, or the push's `make test` runs it with no stack.

### 12. The e2e test should prove what only the stack can

**The task's words:** "e2e `alerts` once (the test event reaches the mock's
receiver, signed)".

**Evidence:** the stack runs two replicas on one database (`sekisho` and
`sekisho-short`, `e2e/docker-compose.yml`), so both loops compete for each
delivery. Nothing uses that.

**Replacement:**

> `a_signed_test_event_arrives_once`: the signature is computed again in the test
> from the secret the API showed (`sekisho_core::mac`), over the raw body the
> mock kept; after 10 s, with both replicas running, there is still one request.
> `a_failed_delivery_is_tried_again`: a path answering 500 once, then 200: two
> requests about 5 s apart (a wait of up to 30 s), the same `webhook-id`, and
> the deliveries route shows both.

The mock's answer "500 once, then 200" is added to its list.

### 13. A name can call a whole channel

**The task's words:** "`chat`: `{ "text": "<one line>" }`".

**Evidence:** Slack requires `&`, `<` and `>` in `text` to be escaped, since
`<!here>` and `<url|label>` are commands there
([formatting](https://docs.slack.dev/messaging/formatting-message-text/)). The
line will hold names that others typed (endpoints here; budgets, catalog entries
and people in Task 15). Teams renders Markdown links in cards.

**Replacement:** "In `chat` text `&`, `<` and `>` are escaped and line breaks
become spaces, by one function that every line goes through; in `teams` text the
Markdown characters are. Test: an endpoint named `<!channel> <https://x|y>`."

### 14. `docs/alerts.md` must lead to a safe setup and say what is sent today

**The task's words:** the Docs line. **Evidence:** after Task 14 only
`webhook.test` is ever sent; the alerts come with Task 15. The pages "describe
what Sekisho does **today**" (`docs/README.md`). What `events` accepts until
then isn't said either. The list also leaves out what the spec asks of a
receiver ("Verifying signatures").

**Replacement**, added to the Docs line:

> It says that until Task 15 only `webhook.test` is sent, and that `events`
> takes only known types (422 otherwise). For receivers: verify the raw body
> before parsing it, compare in constant time (the libraries do), refuse a
> timestamp more than 5 minutes off, and keep each `webhook-id` for the 24 hours
> of retries, since a delivery can come twice; try each signature in the header.
> For admins: a chat webhook's URL is itself the secret, and chat tools check no
> signature; everyone in the channel reads the alert; allowing private addresses
> lets Sekisho reach inside your network; after a leak, rotate **and** know that
> the old secret signs for 24 hours more. The verification example is run once
> by hand with a real library against a captured request.

### 15. Names that don't compile, exist or match

- `410_disables`: a Rust function can't start with a digit. Use
  `a_410_disables_the_endpoint`.
- "Test: `crates/sekisho-store/tests/address.rs`" doesn't exist and isn't marked
  new. `classify` is private and its test, `addresses_are_classified`, is in
  `src/address.rs`. Drop the file and extend that test (finding 7).
- `allow_private` and `disabled_at` in the API: every other route calls the
  switch `allow_private_network`, and the refusal an admin would read says
  "needs allow_private_network" (`address.rs`, `judge`). Use that name in the
  API's body and the docs.

## Counts

Critical 0, Important 8, Minor 7.

No question for the owner: D362 and D363 are our calls. The judge should know
that finding 1 changes D363, and that the other way out of finding 3 would
change D362.

## Checked and right

- The retry schedule sums to 23 h 35 min 5 s; 2xx, 3xx, 410, 429 and
  `Retry-After` are treated as the spec suggests, and 15 s is within its 15 to
  30 s. A 32-byte secret is within its 24 to 64.
- The signature's form, the space-separated list and `whsec_` match the spec.
- What the task says of `classify` is still true; `:247` is still inside it.
- Migration 0032 is the next free number; 0031 is Task 13b's.
- A new e2e suite needs no change to the Makefile or `ci.yml`, and the stack
  already publishes the mock on `127.0.0.1:18000`. No new container is needed.
- The walks of `people.rs` and `audit_keys.rs` cover the new admin routes by
  themselves, if they are added to `api/mod.rs`'s `admin` router.
- `README.md:168` ("Budgets send alerts to signed webhooks") describes the whole
  release, not today, and stays.
- Norton's mangling on this machine concerns `/mcp` paths and one MCP header, so
  the webhook tests can run on Windows; the receiver's path must not hold
  `/mcp`.

**Not checked:** a real Slack or Teams webhook; Google Chat's and Mattermost's
bodies; how ACH and Obot test webhooks (the research of 2026-12-21 finds no
alert webhooks in either; the clones are at ACH `16928ae` and Obot `145ca3fe1`).
