# Plan 6: Audit and Alerts — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **Who does what (the owner's rule, 2026-12-25):** every task below, and
> any research a task finds it needs, is done by an **Opus 5.6 subagent
> at high effort** (`model: "opus"`, `effort: "high"`). (Until then tasks
> ran on Sonnet: 5.5 for Tasks 1-3, 5.6 for Tasks 4 and 5; Task 6 ran on
> Opus 5.6.) The orchestrator gives each task agent the
> task's text, Global Constraints, Review Focus and the research notes it
> names; checks the result in the code (never from the agent's report)
> before ticking a box; and asks the user before every commit. Task agents
> never commit.
>
> **Every review uses a judge (the owner's rule, 2026-12-26):** three Opus
> 5.6 reviewers at high effort, none seeing the others' findings: plan and
> decisions; correctness (locks, races, transactions, error paths, secrets);
> tests and docs. A fourth agent with a fresh context, the judge, tries to
> disprove each finding in the code, merges duplicates, grades what is left
> by its effect, and lists what it rejected and why. A finding needs a file
> and line or a failing case. The builder fixes what the judge upheld, and
> the judge checks the fixes. Reviewers and judge only read; the
> orchestrator runs the tests (Global Constraints say where). Tasks 1-9
> had one reviewer.

**Goal:** Sekisho records what happened (model, MCP and agent calls,
every refusal, sign-in and account events, admin changes) in its own
append-only PostgreSQL tables, lets people read and export their own and
admins, auditors and audit keys all of them, sends signed alerts for
budgets and quarantine, gives sessions an
absolute lifetime, and stores agentgateway's traces in TimescaleDB as
optional detail. First, the whole project moves to PostgreSQL 18.

**Architecture:**
- **The hooks are the system of record (D355).** Each record is written
  where Sekisho already holds the fact: `extAuthz` for decisions, the
  rate-limit charger for model calls (one row per request, which also
  charges the budgets, D364), the MCP stream guard for the server's real
  status (D262), `admit` for agent calls (D106), and the store or API for
  account and admin events, in the change's own transaction (D358).
- **Three retention classes (D351)** map to tables: `audit_events`
  (Security, 365 days), `model_calls` and `tool_calls` (Usage, 90 days),
  `spend_daily` (Spend, 400 days). The high-volume tables are partitioned
  by month, retention drops whole partitions, and a trigger refuses
  `UPDATE` and `DELETE` on audit rows.
- **Alerts go through an outbox (D362).** The charge or quarantine that
  causes an alert writes its outbox row in the same transaction; one
  replica delivers it with Standard Webhooks signatures through
  `sekisho-outbound`.
- **Traces are enrichment (D349, D355, D356).** An optional OTLP receiver
  keeps agentgateway's request spans in a TimescaleDB hypertable, joined to
  the records by request ID. Everything else works on plain PostgreSQL 18.

**Tech Stack:** Rust 1.100 (edition 2024), axum, tonic 0.14.6, prost
0.14.4, protox 0.10.0, sqlx and **PostgreSQL 18**, TimescaleDB 2.32 (the
Apache-2.0 edition's features only, optional), agentgateway v1.8.1 (our
fork `1.8.1-4`), Dex v2.46.1, the existing crates. New indirect crates
only for gzip (`flate2` and its dependencies, through tonic's `gzip`
feature).

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`
sections 9.11, 9.6 (alerts), 9.1 (sessions), 9.12 (the audit and alert
pages' API), 9.14 (agents in the audit) and 10, decisions D106, D177,
D179, D226–D229, D262, D273–D277, D309, D342, D345 and D349–D369 (this
plan's). Research for this plan, written 2026-12-21:
`.private/research/plan-6-audit-ach-obot.md`,
`plan-6-agentgateway-and-codebase.md`, `plan-6-standards.md`,
`plan-6-timescaledb.md`; and `agents-standards-comparison.md` (M3, M4),
`coding-tool-attribution.md`.

**Split (D367, our call):** the plans index's row 6 was split in two.
This plan is audit, refusals, sessions, alerts and webhooks, export and
traces. **Plan 6b (money and spend)** owns the display currency, hard
caps and their spike, tiered prices, the cache-rebuild report, the
reports by coding tool and the versions-in-use page, catalog price gaps
and `deprecated` models, budgets on models (D307), the FOCUS export and
the spend CSV and JSON exports, and the carried model items (D298, D328,
Mantle). It reads this plan's `model_calls` table and is written just
before it starts. Every item of the old row has an owner in the spec
coverage table at the end.

---

## How ACH, Obot and the standards do it, and what Sekisho does (rule 7)

Read on 2026-12-21 after fetching both: ACH `7762b4b` (v1.4.3) and Obot
`2b9c255a0`. Read, never run. Standards as read that day: OWASP ASVS 5.0
(V7, V16), NIST SP 800-53 Rev. 5 (release 5.2.0), SP 800-63B-4, PCI DSS
v4.0.1 (secondary sources), CIS v8.1, OpenTelemetry semconv v1.46.0 and
`semantic-conventions-genai` v0.1.0 (Development), OTLP 1.12.0, OCSF 1.10,
Standard Webhooks 1.0.0, FOCUS 1.5, ISO 4217 (2026-09-17 list), Council
Regulation 1103/97. Details and clause ids are in the research notes.

| Area | ACH | Obot | Standards | Sekisho, and why |
|---|---|---|---|---|
| Where records live | slog JSON on stdout, shipped to Loki; as reliable as log collection | PostgreSQL; admin events in the change's transaction; LLM and MCP audit batched and **dropped when the buffer is full** | AU-5, PCI 10.7.2: no silent loss; ASVS 16.4.2: protected from change | PostgreSQL, admin and account events in the change's transaction, gateway-path records through a bounded writer whose losses are counted, recorded and alerted; a trigger makes audit rows append-only (D358) |
| What a record holds | Typed action and outcome, free-form `Extra`; no before/after | Bodies and headers redacted by name list; a legacy field once held a bearer token | ASVS 16.2.1, AU-3: who, what, when, where, outcome; never secrets | Typed columns only, nothing copied from headers or bodies, names copied into the row, before/after from the public view types (D357) |
| Refusals | The forwarder's refusals write nothing | Recorded by HTTP status | ASVS 16.3.1–16.3.2, PCI 10.2.1.4: every failed attempt | Every refusal with a closed reason; identical ones within 60 s collapse into one row with a count (D359), so a burst stays visible without filling the table |
| MCP status | Doesn't read `isError` | By HTTP status only, so a server's 401 inside a 200 counts as success | OTel MCP: `error.type` is the JSON-RPC code, else the HTTP status, else `tool_error` | The server's HTTP status, the JSON-RPC code and `isError` kept apart, the outcome derived by OTel's rule (D365, D262) |
| Traces | A metrics relay only | Exports its own traces | OTLP 1.12.0 receiver rules | An optional OTLP receiver storing request spans in TimescaleDB, enrichment only (D349, D355, D356, D369) |
| Browsing and export | No API (EE: offset cursor over Langfuse) | Offset plus `COUNT`; scheduled JSONL exports with an ID keyset | ASVS 16.2.4: machine-parseable; RFC 4180; OWASP CSV injection | Keyset cursors on `(occurred_at, id)` with a commit watermark; NDJSON and CSV streamed, formula cells guarded; OTel names with `schema_version`; an OCSF 1.10 mapping documented, no CEF or ECS (D357, D361) |
| Reading the log | — | — | PCI 10.2.1.3, 10.2.1.6; CNIL 2021-122 | Admin reads of others' records, exports with SHA-256, replica starts, log-level, retention and legal-hold changes are recorded (D360) |
| Retention | Loki per stream | 90 days by default, deleted in batches | CIS 8.10 ≥ 90 d; PCI 10.5.1 12 months; GDPR 5(1)(e) | Three classes, monthly partitions dropped whole, a legal hold; offboarding never deletes records (D351) |
| Webhooks | None | None (its "webhooks" are MCP filters); its safe client honours `HTTPS_PROXY` unchecked | Standard Webhooks 1.0.0: per-endpoint secrets, retries over days, 410 disables; OWASP SSRF | Standard Webhooks `v1`, a secret per endpoint with rotation, an outbox, about 24 h of retries, `sekisho-outbound` only (D362); a `chat` and a `teams` format (D363) |
| Sessions | Console sessions bounded; CLI and tool sessions slide forever | Local sessions 7 days fixed | SP 800-63B-4 §2.1.3 (AAL1 ≤ 30 d), ASVS 7.3.2, 10.4.8 | Absolute 7 days by default, fixed at sign-in, for every session including MCP clients' and `--as` (D353, D366) |
| Log level | Fixed INFO | `LevelVar` and `--debug` | — | `SEKISHO_LOG` at start and an admin setting at run time, audited (D354) |

Where Sekisho differs from both: no record is ever dropped silently, the
MCP status is the server's, refusals are recorded and collapsed rather
than rate-limited, and webhooks are signed per endpoint.

## Decisions this plan records

Written into the design (9.1, 9.6, 9.11, 9.12, 9.13, 10 and section 14)
and `decisions.tsv` when this plan was written.

| # | Decision |
|---|---|
| D349 | **(decided, 2026-12-21)** Sekisho runs an OTLP receiver and stores agentgateway's traces in TimescaleDB in the same PostgreSQL. Chosen knowing TimescaleDB supports PostgreSQL 16–18 only today |
| D350 | **(decided, 2026-12-21)** The PostgreSQL pin moves from 19 to 18 for the whole project, so TimescaleDB 2.32 works |
| D351 | **(decided, 2026-12-21)** Retention in three classes: security records 365 days, usage records 90 days, daily spend totals 400 days, plus a legal hold; offboarding never deletes audit records. Replaces the single 90-day our call |
| D352 | **(decided, 2026-12-21)** The FOCUS 1.5 export is conformant: BilledCost and EffectiveCost are 0, amounts are in ListCost, ContractedCost and `x_` columns, and the docs say which column to sum (plan 6b builds it) |
| D353 | **(decided, 2026-12-21)** Sessions get an absolute lifetime, 7 days by default (settable 1 hour to 30 days), fixed at sign-in and never moved by a refresh; the idle limit is the shorter of 30 days and the absolute end; it bounds MCP clients' refresh tokens and `--as` tokens; Dex's `absoluteLifetime` must be at least as long, and a Dex refusal means "sign in again". **(decided, 2026-12-26)** One limit: an unused session ends no sooner than one in use |
| D354 | **(decided, 2026-12-21)** M3 is in plan 6: refusals are recorded, and the server's log level becomes a setting |
| D355 | The hooks write the audit's records to PostgreSQL and are its system of record; OTLP traces are enrichment only, joined by request ID, best-effort (sampled, batched, never retried), and the receiver is off unless configured. Changes 9.11's first bullet |
| D356 | Sekisho never runs `CREATE EXTENSION timescaledb`; the operator installs and preloads it, `SEKISHO_TRACES=timescaledb` turns traces on, and `serve` refuses to start, saying why, when the extension is missing. Only Apache-2.0 TimescaleDB features (hypertables, `drop_chunks`, `time_bucket`); Sekisho runs its own retention; the docs state the edition, the Timescale License's service restriction and `timescaledb.telemetry_level=off`. Traces are kept 30 days by default (1–90, within the Usage class) |
| D357 | Audit rows have typed columns and never hold a token, secret, prompt, answer or tool argument; names are copied into the row and no audit table has a cascading foreign key; the client's address is kept on security and account records, not on model calls; exports use OpenTelemetry names (semconv v1.46.0, GenAI v0.1.0, one mapping module), Sekisho's own under `sekisho.*`, and carry `schema_version`; an OCSF 1.10 mapping is documented; no CEF or ECS |
| D358 | Audit is append-only: no API edits or deletes it, a trigger refuses `UPDATE` and `DELETE` on audit tables, and retention only drops whole monthly partitions; admin and account events commit in the change's transaction; gateway-path records go through a bounded writer whose losses are counted, recorded and alerted; no request fails for audit in release 1 |
| D359 | Every authentication and authorization refusal is recorded with a closed reason code (the codes the API and hooks return); identical refusals (actor, reason, credential, address, route, environment; the actor added 2026-12-22, the environment 2026-12-29, and an IPv6 address counted as its /64; for `account.*`, the target too, D376) within 60 s on one replica collapse into one row with a count, first and last time. `audit.viewed` is the one success that does too, keyed by its filter (2026-12-26) |
| D360 | The log of the log: admin reads of others' records (`audit.viewed`), exports (`audit.exported`, with the file's SHA-256), replica starts (`audit.started`), and changes to the log level, retention and legal hold are recorded. No hash chain in release 1 (later). It also said "no auditor role": D382 replaces that |
| D361 | `GET /api/v1/audit/events` and `/api/v1/audit/calls` page by an opaque cursor bound to its filter, default 100 and at most 1,000 a page, in two orders: browsing, newest first by `(occurred_at, id)`; and pulling (`order=recorded`, for a SIEM), oldest first by `(recorded_at, id)`, serving only rows recorded more than 5 s ago and before any transaction still writing to the audit began, so a late commit isn't skipped (amended 2026-12-26, which also drops a search limit of 2 hours: a row can be written a day late). `from` and `to` bound `recorded_at` in a pull and an export; the same routes stream NDJSON or CSV exports of at most 31 days, cells starting `=`, `+`, `-`, `@`, tab, CR or LF prefixed with `'` unless they are a whole number. People read only their own records, those that target them included (D375) |
| D362 | Alert webhooks follow Standard Webhooks: `webhook-id`, `webhook-timestamp`, `webhook-signature` `v1` HMAC-SHA256 with a 32-byte `whsec_` secret per endpoint and a 24-hour overlap on rotation (replaces the per-install secret); a PostgreSQL outbox written in the event's transaction; backoff with jitter for about 24 hours (replaces "up to an hour"); 3xx is a failure, 410 disables, `Retry-After` honoured up to 8 hours; a delivery log without bodies, kept as long as usage records (D351); test and redeliver; disabling an endpoint cancels what waits; sent only through `sekisho-outbound`, always over `https://`, private hosts only when an admin allows. The address check learns more ranges, for every destination it guards (details amended 2026-12-28, Task 14's review) |
| D363 | Each endpoint has a `format`: `standard`, `chat` (`{"text"}` alone: Slack, Mattermost, Google Chat) or `teams` (an Adaptive Card, which is what Teams' workflow webhooks document; added 2026-12-28). Corrects 9.6's claim that a chat tool's incoming webhook can take the alerts as they were. One alert per budget, window and threshold, with a severity; a per-person budget alert names the person, in any format, only when the endpoint opts in |
| D364 | Each model call is one `model_calls` row written by the charger, unique on its request ID: the row and the budget charges commit together and a repeated charge changes nothing (fixes the double count of `budgets.rs` `charge`). It keeps input, output, cache-read and cache-write counts and spend apart (null when the provider gives none), the coding tool, version, session, the raw User-Agent (256 characters), the credential's ID and the environment's labels as they were; `spend_daily` keeps the daily totals |
| D365 | An MCP tool call's record keeps the HTTP status the server gave, its JSON-RPC error code and `isError` apart from what the client saw, and its outcome follows OTel's MCP rule; an agent call is recorded once, by `admit` (D106), its status added when it ends |
| D366 | How the absolute lifetime is built: `sessions.absolute_expires_at`, existing sessions get `created_at` + 7 days at the upgrade (some end at once, the docs say so); the hooks check it on every request; a session reaching it is recorded as `session.ended` with `absolute_limit`. After Task 11's judged text review (our call, 2026-12-26): it is the session's only end, since with a maximum of 30 days it is also D353's idle limit; a task of its own ends sessions every minute, so running streams and calls are cut within about a minute; `expires_in` is capped with `exp`; the limit is set in whole hours; Dex's `absoluteLifetime` and `validIfNotUsedFor` stay unset, since a value there would also stop people's keys and delete their connected accounts |
| D367 | Plan 6 is split: plan 6 (audit, refusals, sessions, alerts and webhooks, export, traces) and plan 6b (money and spend) |
| D368 | Display currency details (plan 6b builds them): one exact stored rate "1 USD = r", no derived inverse; a budget's USD limit is the floor of its display amount over the rate; shown amounts are rounded once, half up, to the ISO 4217 minor unit, after summing in micro-USD; converted figures are labelled with the rate and its date; exports stay USD; a rate or currency change is recorded with a preview of the budgets it would push over |
| D369 | The OTLP receiver: OTLP/gRPC on the hooks' gRPC listener and OTLP/HTTP `POST /v1/traces` on the services listener (protobuf, gzip; JSON answered 415), a bearer secret made like the services secrets and rendered as the tracing policy's `backendAuth`, 8 MiB after decompression, only request spans with allow-listed attributes kept, duplicates ignored, and the gateway rendered with `randomSampling` and `parentNotSampled` true |
| D371 | Added in Task 6 (our call, 2026-12-24): unpriced, uncounted and failed calls are rows without a cost, never 0; unknown cost parts are null; the replica that relays an answer charges it, told whom by `requestAttributes`; a `finished` measure marks complete reports; another replica keeps an incomplete one (at most 4,096) and charges it only when the relaying replica is gone (table `replicas`); charges use at most a quarter of the database pool |
| D372 | The owner's (2026-12-25, before Task 7): an agent call's request ID is made by `admit` (32 random hex digits, never the client's) and written with the call's record, by route or by tool; `extAuthz` returns it as `extauthz.request`, `requestAttributes` hands it with the charge secret to the stream guard, which sets `extproc.sekisho_request` and writes `agent.call_ended` under it. The guard makes no ID of its own on A2A routes |
| D373 | The owner's (2026-12-25, before Task 7): an MCP tool call's request ID is made by the public route's stream guard, which writes one record when the call ends, `unknown` without a complete answer whatever its status. `x-sekisho-request` takes the ID to Sekisho's own MCP server alone; each agent call made under the tool call keeps its own ID and stores that one as `parent_request_id`, beside the trace ID if any. Agent calls for `tasks/get` and `tasks/cancel` have no parent; a card fetch has no ID and no record |
| D374 | Added in Task 7 (our call, 2026-12-25): agentgateway's own errors are told from a server's by their exact words or form; a broken stream or a call it couldn't send is `unknown`, no token or no session is a failure without a server status, a tool not granted is also an `access.refused`; `agent_tool_grants.id` names the grant |
| D375 | The owner's (2026-12-25, before Task 8): when someone else ends a person's session or connected account, the record's actor is who did it (an admin, or `system`) and its target is the person; a person reads the records where they are the actor, the `on_behalf_of` or the target |
| D376 | Before Task 8 (our call, 2026-12-25): a change's record commits with it, and what changes nothing (a refused sign-in or connection, a delegated token) goes through the writer; refused sign-ins, approvals and connections collapse like refusals, `account.*` ones per target too; `session.opened` is recorded; a session's reason is its `end_reason`; idle sessions are ended and recorded before the purge deletes them; a person who is only a record's target doesn't see the actor's address, User-Agent, credential, coding tool or request ID |
| D377 | The owner's (2026-12-25, before Task 9): people see what an admin changes in their environment keys and their group memberships. The record of such a change targets the person, with the key or the group in `details`, so D375 lets them read it, without the admin's address (D376) |
| D378 | Before Task 9 (our call, 2026-12-25): the store records changes in types made for it, field by field, without secrets, `before` and `after` at most 16,384 bytes each; a call that changes nothing writes no record; a group's changes are one record per person or agent, never the member list; one probe's new read-only tools are one record; connector changes go through the writer, since they live at Dex, and say only that the config was replaced, with outcome `unknown` when Dex may have made the change but never answered; identity provider groups have about 14 KiB in a state, not `listed`'s 2,048 bytes; deleting a local account again is recorded again, for retries (these three after Task 9's review); a change of someone's identity provider groups or email is recorded; events nothing writes leave the list; `agent_key.used`, `delegated_token.used` and `a2a.call` become `debug` lines. Before Task 10 (our call, 2026-12-26): a secret that is given is always recorded as replaced, never compared; `before` is read under the change's lock; a sync is recorded only when it found something new, a failed one never, and each apply on its own; an environment's access groups have a record of their own, with room for about 14 KiB; Git mode is turned on in one transaction and has its own events instead of its source's; deleting an environment records each key not yet revoked; the old quarantine history is copied once, before the server listens, without the revision. After its judged review (our call, 2026-12-26): `environment.updated` names the fields that changed and the models, entries and tools added and removed; a save that loses a race is tried again, three tries in all, before a Conflict; an MCP client's issuer with user info, a query or a fragment is refused |
| D381 | Reading audit (our call, 2026-12-26): each filter exists only for the records that have its field, 400 otherwise; for anyone who may not read everything (admins may, and since D382 and D383 auditors and audit keys), naming any other ID as actor, `on_behalf_of` or target person is one and the same 403, and a filter on a field left out for them (D376) doesn't match those rows; a read by one who may leaves one `audit.viewed` per filter and minute, which targets nobody, so people aren't told that someone read their records: an investigation shouldn't warn its subject; an export holds names and addresses as the record does, leaves one `audit.exported` at its end, and never ends cleanly when cut; the CLI only exports, browsing is the web UI's |
| D382 | The owner's (2026-12-27, before Task 14; Task 13b builds it): an auditor role. A person who reads the whole audit, exports included, and no admin route, not even to read. Our calls: a mark an admin sets or a group in `SEKISHO_AUDITOR_GROUPS`, read live; never an agent; it ends at the next request and cuts an export; `user.auditor_granted` and `user.auditor_revoked` are about the person; an auditor reads a request's trace too (Task 16) |
| D383 | The owner's (2026-12-27, before Task 14; Task 13b builds it): audit keys, for a program such as a SIEM, which expire and can only read the audit. Our calls: `sekaudit_<id>_<secret>` in a table of its own that the hooks never load; made, listed and revoked by admins; `expires_at` at most 365 days away, 90 days when left out; checked in the database at each request and each page of an export; two may have one name; not tied to their maker, whose offboarding lists them (`audit_keys_made`); the actor kind and the credential kind `audit_key`; a request's trace isn't theirs to read; tried on another API route, a key is refused and its ID recorded |

## Global Constraints

Values from the design, and rules for this plan. Every task includes them.

- **Fail closed, always.** A credential, setting or record Sekisho can't
  read refuses; it never widens. Audit is the exception that proves the
  rule: a record that can't be written never lets a refused request
  through, and never fails an allowed one in release 1 (D358).
- **A Sekisho token never reaches a provider, an MCP server or an agent,**
  and **no token, secret, prompt, answer, tool argument or cookie is ever
  written to an audit row, a trace row, a webhook body or a log line**
  (D357). Webhook secrets and URLs are sealed like provider keys.
- **Pins: PostgreSQL 18** (from Task 1; D350), TimescaleDB 2.32 Apache
  features only and optional (D356), agentgateway `1.8.1-4` by digest
  (`1.8.1-3` until 2026-12-29), Dex v2.46.1, Rust 1.100.0.
- **Everything except traces works on plain PostgreSQL 18 with no
  extension.** The default test store has none; only the trace tests use
  the TimescaleDB image.
- **Money is integer micro-USD.** Spend stays USD in every record, export
  and alert of this plan (the display currency is plan 6b's).
- **Migrations 0001–0025 never change.** This plan adds 0026 (audit
  tables), 0027 (model calls and daily spend), 0028 (a tool
  call's parent, Task 7, D373), 0029 (session absolute end), 0030
  (records by target and by key, Task 13), 0031 (auditors and audit keys,
  Task 13b), 0032 (webhooks and alerts), and trace spans (Task 16) at the
  next free number: 0037 on 2027-01-02, since fixes took 0033–0036.
- **Names:** crates `sekisho-*`, variables `SEKISHO_*`, headers
  `x-sekisho-*`, key tokens `sek_<id>_<secret>`, audit keys'
  `sekaudit_<id>_<secret>` (D383). LF line endings.
  Record field names follow `sekisho_core::semconv` (Task 3).
- **Dependencies:** a new crate version must be at least 14 days old,
  indirect ones too. After any change to `Cargo.lock`, run `bash
  .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since
  HEAD` and apply the pins it prints. Docker images follow the same 14-day
  caution: TimescaleDB 2.32.3 (2026-12-10) is usable from 2026-12-24;
  before that, the newest 2.32.x at least 14 days old.
- **From 2026-12-27 the full run is GitHub Actions', not WSL2's** (the
  owner, D386): quick tests on Windows, then commit and push at the owner's
  yes, then `gh workflow run ci.yml -f suites="..."` for the e2e suites the
  task changes. Where Tasks 14 to 17 say WSL2, read this. Where one of them
  runs an e2e suite before its commit, the order is: quick tests, docs,
  review, commit at the owner's yes, the owner's push, the push's run, then
  the suites, once. Until then:
- **Test first. Test in WSL2** (the owner's rule): `rsync` the checkout to
  `~/sekisho`, run there (`docs/testing-on-wsl.md`; `DOCKER_CONFIG` set to
  a directory holding `{}`). Before each commit, `cargo test -p <crate>`
  for the crates touched, `cargo fmt --check` and `cargo clippy
  --workspace --all-targets -- -D warnings`. `cargo test --workspace` at
  the end of Tasks 1, 4, 10, 13, 13b and 16.
- **Runs of e2e suites.** A task runs the suites it changes once, on a
  fresh stack. A failure is investigated, not rerun until green; after a
  fix, the suite that failed runs again. Only Task 17 runs every suite,
  once. A timing test in doubt is repeated alone.
- **agentgateway config** is checked with the `working-with-agentgateway`
  skill's `validate.sh` (seed its schema cache from the clone, as
  `CLAUDE.local.md` says).
- **Docs in every task.** A task that changes what anyone can do or see
  lists its `docs/` pages and updates them in the same commit, written from
  the code as built, and corrects anything it made wrong elsewhere. A new
  page is linked from `docs/README.md`, a new route from `docs/api.md`'s
  routes table.
- **Bookkeeping:** tick each box; add a line to
  `.superpowers/sdd/2026-12-21-plan-6-audit-and-alerts/progress.md`;
  after each task update the plans index and `CLAUDE.local.md`; update
  `docs/` in the same task.
- **Commit only after the user's yes,** on `main`, with the task's
  **Files** and **Docs** paths only (`git commit -- <paths>`), never
  `.private/`, `.superpowers/` or `CLAUDE.local.md` in a code commit, and
  only after `git status --short` shows nothing else of yours staged. The
  user pushes. Commit messages end with the session's attribution lines.
- **A new decision** goes into the design's body and section 14 and into
  `decisions.tsv`, then `auditing-sekisho-docs` runs. Mark "(decided)"
  only what the user decided.
- **Independent review at the end.** Three reviewers and a judge (above),
  with fresh contexts, on the most capable model (Opus), review the plan's whole commit range
  before it is pushed: the code, and also `docs/` and the README against
  the code as built (every claim the range touched is true; everything that
  changed for anyone is documented and nothing is described the old way;
  the "not yet proven end to end" list is honest; links resolve). Docs that
  would lead to an insecure setup, a broken install or a wrong spend
  figure are Important. Fix every Critical and Important finding.

## Review Focus

Failure modes the spec implies but doesn't name, most likely first. The
task named owns each test.

1. **A charge arrives twice** (a lost answer, a retried task, an estimate
   then a late report). One `model_calls` row, budgets charged once, the
   daily total counted once (Task 6).
2. **A refusal storm** (a leaked key in a loop, a scanner without a
   credential). Rows collapse to one per 60 s per (reason, credential,
   address, route, environment) with the true count; the hook's median stays under
   5 ms; nothing is lost when the writer's queue fills, or the loss is
   counted and alerted (Tasks 3, 5).
3. **A month boundary or a stopped server.** A record at 23:59:59.999 on
   the last day and one at 00:00 land in the right partitions; `serve`
   started after a month with no partition makes it before writing; a
   retention change shortening the window never drops a partition still
   inside it or under legal hold (Tasks 3, 12).
4. **A webhook receiver that redirects, hangs, answers 410 or resolves to
   a private or metadata address,** or an admin rotates its secret
   mid-retry. Redirects fail, 410 disables, private addresses are refused
   unless allowed, both signatures are sent during the overlap, each attempt
   is signed with its own time, and the `webhook-id` stays the same across
   retries. A receiver that hangs delays no other; an endpoint deleted or
   disabled during a charge doesn't fail the charge (Task 14).
5. **A session at its absolute end in the middle of work:** a refresh, an
   MCP client's refresh, a `--as` exchange and a gateway request with a
   token issued before the end all stop at the end, a stream or call
   running at the end is cut within about a minute, and Dex's own
   `absoluteLifetime` refusal reads as "sign in again" (`invalid_grant`),
   never a 5xx (Task 11).
6. **A person reading audit** asks for someone else's records by filter,
   cursor or request ID, or reuses a cursor with another filter (Task 13).
7. **An audit key where it doesn't belong,** or one that ends while it reads:
   any other API route and the gateway refuse it; revoked or expired, it
   gets no other page, and an export it began never looks whole (Task 13b).

## File structure

| Path | Responsibility |
|---|---|
| `crates/sekisho-core/src/audit.rs` (new) | `AuditEvent`, `Actor`, `Credential`, `Target`, `Outcome`, `REASONS` |
| `crates/sekisho-core/src/semconv.rs` (new) | The one mapping from record fields to OpenTelemetry and `sekisho.*` names, `SCHEMA_VERSION` |
| `crates/sekisho-core/src/coding_tool.rs` (new) | `ToolInfo`, `parse_tool` (D228, D229) |
| `crates/sekisho-store/migrations/0026…0032`, and `0037` | Audit tables, model calls and daily spend, a tool call's parent, session end, records by target, auditors and audit keys, webhooks, trace spans |
| `crates/sekisho-store/src/audit/{mod,change,partitions,writer,query,retention}.rs` (new) | Records, partitions, the bounded writer, admin changes, keyset queries, retention |
| `crates/sekisho-store/src/{model_calls,webhooks,traces}.rs` (new), `budgets.rs`, `sessions.rs`, `mcp/connections.rs`, `consents.rs`, `keys.rs` | Store side |
| `crates/sekisho-hooks/src/{authz,ratelimit,mcp_guard,a2a,extproc}.rs` | The gateway-path writers |
| `crates/sekisho-gateway/src/render/{mod,mcp,a2a,tracing}.rs` | Headers to `extAuthz`, the tracing policy |
| `crates/sekisho-auth/src/{tokens,consent,exchange,revalidate}.rs` | Sign-in, refresh, consent and exchange records; the absolute end |
| `crates/sekisho-server/src/{main,app}.rs`, `src/log.rs` (new) | Log level, partition and retention loops, receiver wiring |
| `crates/sekisho-server/src/api/{audit,audit_settings,webhooks}.rs` (new), every admin write route | Routes, admin-change records |
| `crates/sekisho-{core,store}/src/audit_keys.rs`, `crates/sekisho-server/src/api/audit_keys.rs` (new) | Audit keys: the token, the table, the admin routes (Task 13b) |
| `crates/sekisho-server/src/alerts/{mod,deliver,sign}.rs` (new) | The three bodies, webhook delivery and signatures |
| `crates/sekisho-server/src/otlp/{mod,grpc,http}.rs` (new), `crates/sekisho-proto/` | The receiver and the vendored OTLP protos |
| `crates/sekisho-testkit/src/{lib,leftovers,main}.rs`, `src/webhooks.rs` (new) | PostgreSQL 18, the TimescaleDB store, a webhook receiver for the server's tests and the mock |
| `crates/sekisho-e2e/tests/{audit,alerts,traces,people}.rs` | End-to-end tests |
| `docs/audit.md` (new), `docs/alerts.md` (new), `docs/{api,running,gateway,people-and-sign-in,budgets-and-spend,mcp,a2a-agents,agents,catalogs,testing-on-*,README}.md` | Public pages |

---

### Task 1: PostgreSQL 18 everywhere (D350)

Every place that names PostgreSQL 19 moves to 18, and the test kit gains
a store on the TimescaleDB image for Task 16.

**Found while writing this plan (2026-12-21):** no migration or query
needs PostgreSQL 19. Migrations 0001–0025 use `now()`, `length()`,
`gen_random_uuid()`, `uuidv7()` (new in **18**, so it stays),
`jsonb_typeof()`, `lower()`, `cardinality()` and `get_byte()`; a search of
`crates/` for 19-only syntax (`GROUP BY ALL`, `IGNORE NULLS`, `ON CONFLICT
DO SELECT`, `REPACK`, `array_sort`) and for 18's `RETURNING OLD/NEW` and
`WITHOUT OVERLAPS` found nothing. Dex v2.46.1 ran on 18 before (design
section 12, plan 2 Task 2). The 19 bump (2026-12-03, `.private/state-log.md`)
lists the files; this task reverses it.

**Files:**
- Modify: `.claude/CLAUDE.md` (pins table: PostgreSQL 18, and a TimescaleDB
  row "2.32, Apache-2.0 features, optional, traces only (D349, D356)"; the
  Money row's "(plan 6)" becomes "(plan 6b)"), `e2e/docker-compose.yml`
  (both `postgres:19` → `postgres:18`), `Makefile` (the `docker pull`),
  `crates/sekisho-testkit/src/{lib,leftovers}.rs` (image, docs, the
  leftovers test's two `docker create`), `crates/sekisho-auth/tests/common/mod.rs`
  (Dex's database), `crates/sekisho-store/tests/catalog.rs` (doc line)
- Test: `crates/sekisho-testkit/tests/timescaledb.rs` (new)
- Docs: `docs/running.md` (PostgreSQL 18; what a PostgreSQL 19 data
  directory needs, below), `docs/testing-on-linux.md`,
  `docs/testing-on-linux-by-hand.md`, `docs/testing-on-wsl.md` (every
  `postgres:19` and "PostgreSQL 19")
- Not committed with the code: `CLAUDE.local.md` ("Database tests start
  their own `postgres:19`" → 18)

**Interfaces:**
- Produces, in `sekisho_testkit`: `store()` starts `postgres:18` (no
  extension, as every database test but the trace tests needs);
  `store_with_timescaledb() -> (TestStore, SecretBox)` starts
  `timescale/timescaledb:<v>-pg18-oss` with `-c
  shared_preload_libraries=timescaledb -c timescaledb.telemetry_level=off
  -c fsync=off`, runs `CREATE EXTENSION timescaledb` as the container's
  superuser (the operator's step, D356), then migrates. `<v>` is the
  newest 2.32.x at least 14 days old on the day (2.32.3 from 2026-12-24),
  pinned by digest in a `TIMESCALEDB_IMAGE` constant.

- [x] **Step 1: Write the failing tests** `timescaledb_store_has_the_extension`
  (`select extversion from pg_extension where extname = 'timescaledb'`
  starts with `2.32.`; `show timescaledb.telemetry_level` is `off`) and
  `plain_store_has_no_extension` (no row).
- [x] **Step 2: Run** `cargo test -p sekisho-testkit --test timescaledb`
  in WSL2. Expected: FAIL to compile (no `store_with_timescaledb`).
- [x] **Step 3: Re-pin** every file above; add `store_with_timescaledb`
  beside `store` (same retry, label and leftovers handling). Then `grep -rn
  -E "postgres:19|PostgreSQL 19|\"postgres\", \"19\"" --exclude-dir=target
  --exclude-dir=.private .` finds nothing.
- [x] **Step 4: Docs.** `running.md`: PostgreSQL 18. A data directory
  made by PostgreSQL 19 can't be opened by 18 (no downgrade): dev and e2e
  stacks are thrown away with `down -v`, and nothing was released on 19,
  so only someone who kept a 19 volume is affected; they remove it, or
  dump it with 19's `pg_dump` and restore into 18. The three testing
  pages: `postgres:18` and its `docker pull`.
- [x] **Step 5: Run** `cargo test --workspace` in WSL2 (`docker pull
  postgres:18` first), then e2e `people` and `scale` once on a fresh
  stack. Expected: PASS, the same counts as before.
- [x] **Step 6:** Ask, then commit `build: pin PostgreSQL 18 (D350)` with
  this task's paths.

**As built (2026-12-21, committed `c05ccfc`):** `store()` and
`store_with_timescaledb()` share a private `start_store()`. The image is
`timescale/timescaledb:2.32.2-pg18-oss@sha256:4e2d8b92...4806b5` (2.32.3 was
11 days old, so 2.32.2, pushed 2026-12-01, is the newest allowed). Two
differences from the plan: `sekisho-testkit` now depends on `sqlx` (one
edge in `Cargo.lock`, no version change), and the image's own init scripts
already create the extension in `template1` and the default database, so
the helper's `create extension if not exists` changes nothing and
`timescaledb_store_has_the_extension` would pass without it (Task 16 needs
`drop extension` first, see there). The test file also checks
`timescaledb.license` is `apache`. Opus review: 0 Critical, 0 Important.
Open minors: the digest rides in testcontainers' tag field; `NO_TS_TUNE=true`
would make containers behave the same on every host.

---

### Task 2: Spike: request IDs, the hook's headers and the trace channel

Three facts later tasks rely on can't be read from source with
certainty. Prove them against the pinned gateway, in WSL2, before Task 4.
No production code changes; the mock gains an OTLP sink. (The hard-cap
spike of D284 moves to plan 6b with the hard caps.)

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs` (an OTLP/gRPC and
  OTLP/HTTP sink in the mock: `:4317`, `POST :8000/v1/traces`, recording
  request headers and each span's attributes; `GET /_otlp/received`)
- Create: `crates/sekisho-e2e/tests/spike_plan6.rs` (kept as regression
  checks for agentgateway bumps), `.private/research/spike-plan-6.md`
  (the answers; committed apart from the code)
- Modify: `.claude/skills/working-with-agentgateway/SKILL.md` (the facts
  proven, in its table)
- Docs: none (nothing anyone sees changes)

**Questions, each with its exit criterion:**

1. **Request ID.** Is `extproc.sekisho_request` set on the model route,
   the MCP public route, the MCP inner route (D309) and the A2A routes,
   readable in span `attributes` and rate-limit descriptors, and the same
   on both MCP hops? Which hop's stream guard sees the server's real
   status (D262)? *Exit:* a table of route × (present, same as the other
   hop, sees the real status). If the inner route lacks it, Task 7 records
   from the guard that has it and Task 16 joins MCP traces by the public
   route only.
2. **Headers to `extAuthz`.** With `includeRequestHeaders` adding
   `user-agent`, `x-sekisho-tool`, `x-claude-code-session-id`,
   `session-id`, `x-forwarded-for` and `traceparent`, and
   `addRequestHeaders` `x-sekisho-peer` from `source.address`: does the
   hook receive each; is a client's own `x-sekisho-peer` overwritten; does
   a descriptor entry built from an absent header drop the charge (D228),
   and which CEL form gives a default instead? *Exit:* the exact strings
   Task 4 and Task 6 render, passing `validate.sh`.
3. **Trace channel.** With `frontendPolicies.tracing` pointing at the
   sink (`protocol: grpc`, then `http`), `policies.backendAuth.key` set,
   `randomSampling: true`, `parentNotSampled: true` and `attributes:
   {sekisho.request_id: extproc.sekisho_request}`: does the sink get the
   `authorization` header, one request span per request (also when the
   client sends `traceparent: 00-…-00`) carrying the attribute, with
   child spans flushed beside it? Does `traceparent` reach the hooks, and
   is its trace ID the span's? *Exit:* if `backendAuth` doesn't reach the
   channel, stop and tell the owner before Task 16 (the fallback, the
   deprecated `config.tracing.headers`, loses `parentNotSampled`).

- [x] **Step 1:** Write the sink and three `spike_*` tests asserting what
  Tasks 4, 6, 7 and 16 assume; run them once on a fresh stack in WSL2.
- [x] **Step 2:** Write `spike-plan-6.md` with each answer, the rendered
  config that worked and its `validate.sh` result. Correct this plan's
  later tasks where an answer differs, and say so in the ledger.
- [x] **Step 3:** Ask, then commit `test(e2e): spike request IDs, hook
  headers and the trace channel for plan 6` (sink, tests, skill table);
  the note in its own `docs(plan)` commit.

**As built (2026-12-21, committed `8b0bad5` and notes `1c36540`):** the sink and a rate-limit stand-in are in
`sekisho-testkit` (`src/otlp.rs`, `build.rs`, `proto/`, `stand_in_hooks.rs`),
not only in `main.rs`; the spike's services (`spike-mock`,
`agentgateway-spike`) sit under compose profile `spike`, so the default stack
is unchanged, but `make e2e` runs the three `spike_*` tests with everything
else (about 40 s, two extra containers). e2e's `serde_json` enables
`preserve_order` (a `set` map applies in key order). The answers, the config
that worked and the strings Tasks 4 and 6 render are in
`.private/research/spike-plan-6.md`; the corrections they caused are the
"Left by Task 2" paragraphs under Tasks 4, 6, 7 and 16. Opus review: 0
Critical, 1 Important (two timing races in the tests, fixed by polling and
by matching on trace ID), minors fixed (claims now asserted or reworded).

---

### Task 3: The audit store and its writer (D357, D358, D359)

**Files:**
- Create: `crates/sekisho-core/src/{audit,semconv,coding_tool}.rs`
  (`coding_tool` holds only the types here; Task 4 adds the logic),
  `crates/sekisho-store/migrations/0026_audit.sql`,
  `crates/sekisho-store/src/audit/{mod,partitions,writer}.rs`
- Modify: `crates/sekisho-core/src/lib.rs`, `crates/sekisho-store/src/lib.rs`,
  `crates/sekisho-server/src/app.rs` (start the writer; partitions at start
  and daily; `audit.started`), `crates/sekisho-hooks/src/lib.rs`
  (`HooksState` holds the writer)
- Test: `crates/sekisho-core/tests/audit.rs`, `crates/sekisho-store/tests/audit.rs`
- Docs: none; nothing can be read until Task 13.

**Interfaces:**
- Produces, in `sekisho_core::audit`: `enum Outcome { Success, Failure,
  Unknown }`; `enum ActorKind { Person, Agent, Anonymous, System }`;
  `struct Actor { kind, id: Option<Uuid>, name: Option<String>,
  on_behalf_of: Option<(Uuid, String)> }` (the person in `act.sub`, or an
  agent key's creator); `enum CredentialKind { Key, Session, Delegated,
  Caller, McpToken }`; `struct Credential { kind, id: String }` (a key's
  public `<id>`, a session ID or a `jti`; never a secret); `struct EnvRef
  { id: Uuid, name: String }`; `struct Target { kind: &'static str, id:
  Option<String>, name: Option<String> }`; `struct AuditEvent { name:
  &'static str, outcome, reason: Option<&'static str>, occurred_at, actor,
  credential: Option<Credential>, environment: Option<EnvRef>,
  client_address: Option<IpAddr>, user_agent: Option<String>, tool:
  Option<ToolInfo>, request_id: Option<String>, trace_id: Option<String>,
  route: Option<&'static str>, target: Option<Target>, before:
  Option<Value>, after: Option<Value>, details: Value }` with
  `AuditEvent::new(name, outcome, actor, now)` and `with_*` setters;
  `struct AuditContext { actor: Actor, client_address: Option<IpAddr>,
  user_agent: Option<String>, request_id: Option<String> }` (built only
  from a verified caller); `const EVENTS: &[&str]`, `const REASONS:
  &[&str]` (closed lists; a name or reason not in them is a test failure).
- Produces, in `sekisho_core::coding_tool`: `enum ToolName`, `struct
  ToolInfo { name, version: Option<String>, session: Option<String> }`
  (Task 4).
- Produces, in `sekisho_core::semconv`: `const SCHEMA_VERSION: u16 = 1`,
  `const SEMCONV: &str = "1.46.0"`, `const SEMCONV_GENAI: &str = "0.1.0"`,
  `fn field_name(column: &str) -> &'static str`: `client_address` →
  `client.address`, `user_agent` → `user_agent.original`, `tool_name`
  (coding tool) → `user_agent.name`, `tool_version` → `user_agent.version`
  (D229), `model` → `gen_ai.request.model`, `provider` →
  `gen_ai.provider.name`, `input_tokens` → `gen_ai.usage.input_tokens`,
  `output_tokens` → `gen_ai.usage.output_tokens`, `cache_read_tokens` →
  `gen_ai.usage.cache_read.input_tokens`, `cache_write_tokens` →
  `gen_ai.usage.cache_write.input_tokens`, `mcp_method` →
  `mcp.method.name`, `mcp_tool` → `gen_ai.tool.name`, `agent_id` →
  `gen_ai.agent.id`, `error_type` → `error.type`, `tool_session` →
  `gen_ai.conversation.id`, `trace_id` → `trace_id`; costs →
  `sekisho.cost.<part>_usd`; everything else `sekisho.<column>`. The only
  place names live; exports carry `schema_version`.
- Produces, in `sekisho_store::audit`: `async fn record(conn: &mut
  PgConnection, event: &AuditEvent) -> Result<Uuid>` (inside a caller's
  transaction); `Store::ensure_partitions(&self, now) -> Result<()>` (the
  current month and two ahead for every partitioned audit table, `create
  table if not exists … partition of …`, safe on several replicas);
  `AuditWriter::start(store: Store, capacity: usize) -> (AuditWriter,
  JoinHandle<()>)`; `submit(&self, AuditEvent)` (never blocks);
  `submit_call(&self, ToolCall)` (Task 7); `lost(&self) -> u64`;
  `flush(&self)` (async; tests and shutdown).
- Migration `0026_audit.sql`: `audit_events` (Security class) and
  `tool_calls` (Usage class, its columns as Task 7's `ToolCall`, created
  here), `PARTITION BY RANGE (occurred_at)`, primary key `(occurred_at,
  id)`, `id uuid DEFAULT uuidv7()`, `recorded_at timestamptz NOT NULL
  DEFAULT clock_timestamp()`, `schema_version smallint NOT NULL`, the
  columns of `AuditEvent` flattened (`actor_kind`, `actor_id`,
  `actor_name`, `on_behalf_of_id`, `on_behalf_of_name`,
  `credential_kind`, `credential_id`, `environment_id`,
  `environment_name`, `client_address inet`, `user_agent text CHECK
  (length(user_agent) <= 256)`, `tool_name`, `tool_version`,
  `tool_session`, `request_id`, `trace_id`, `route`, `target_kind`,
  `target_id`, `target_name`, `before jsonb`, `after jsonb`, `details jsonb
  CHECK (pg_column_size(details) <= 8192)`, `count integer NOT NULL
  DEFAULT 1`, `first_seen`, `last_seen`); **no foreign keys**; indexes
  `(actor_id, occurred_at, id)`, `(on_behalf_of_id, occurred_at, id)`,
  `(environment_id, occurred_at, id)`, `(credential_id, occurred_at,
  id)`, `(request_id)`, `(recorded_at, id)`; function
  `sekisho_audit_append_only()` raising `audit records are append-only`,
  attached `BEFORE UPDATE OR DELETE FOR EACH ROW` to both tables (so to
  every partition). No default partition.

- [x] **Step 1: Write the failing tests.** Core:
  `every_event_and_reason_is_listed_once`,
  `field_names_are_otel_where_otel_has_one` (the mapping above). Store:
  `a_recorded_event_reads_back_whole`;
  `audit_rows_refuse_update_and_delete` (both error with the trigger's
  message, also on a partition directly);
  `month_edges_land_in_the_right_partition` (23:59:59.999999 on the 31st
  and 00:00 on the 1st, UTC); `ensure_partitions_is_idempotent_and_safe_
  at_once` (two concurrent calls); `the_writer_collapses_identical_
  refusals` (100 `access.refused` with the same reason, credential,
  address and route within 60 s → one row, `count` 100, `first_seen` and
  `last_seen` right; another address → a second row; a success is never
  collapsed); `the_writer_never_blocks_and_counts_losses` (database
  stopped: `submit` returns at once; after 30 s of failures a full queue
  drops and `lost()` counts; when the database is back an
  `audit.records_lost` event with the count is written);
  `a_record_in_a_rolled_back_transaction_is_gone`.
- [x] **Step 2: Run** `cargo test -p sekisho-core -p sekisho-store --test
  audit` in WSL2. Expected: FAIL to compile.
- [x] **Step 3: Implement.** The writer: a bounded `tokio::sync::mpsc`
  queue (10,000), batches of up to 500 in one multi-row insert, retries
  with backoff up to 30 s, then drops the batch and counts it. Collapsing
  is per replica, keyed `(name, reason, credential id, client address,
  route)`, flushed 60 s after `first_seen` or on `flush`. `serve` calls
  `ensure_partitions` before it listens (refusing to start, with the
  database's error, when the current month's partition can't be made) and
  every 24 h; starts the writer; records `audit.started` (version,
  replica ID); flushes within the existing SIGTERM drain.
- [x] **Step 4: Run** the tests. Expected: PASS. `cargo fmt --check`,
  clippy.
- [x] **Step 5:** Ask, then commit `feat(audit): append-only audit tables
  and a writer that never drops silently (D357, D358, D359)`.

**As built (2026-12-22, committed `5d14969`, notes `b3c690e`):** the writer, `record`, `ensure_partitions` and
`ensure_partition_for(OffsetDateTime)` (for Task 10's backfill) are in
`crates/sekisho-store/src/audit/{mod,partitions,writer}.rs`; start-up is in
`serve()` in `main.rs` (not `app.rs`), and the audit flush at stop runs
inside the existing drain budget, so a stop is still grace + 8 s
(`docs/running.md` says so). Differences from the plan, all reviewed:
`Store::migrate()` also ends with `ensure_partitions`, so test and e2e
databases accept records at once; ids are made by the client (`now_v7`)
and inserted `on conflict (occurred_at, id) do nothing`, so a retry after a
timeout can't duplicate a row (a pending `audit.records_lost` report is
retried unchanged until confirmed); a `BEFORE TRUNCATE` statement trigger
sits beside the row trigger on every table and partition; partitions are
made with `create table ... (like ...)` then `attach partition` under an
advisory lock; free strings are cut at the setters (User-Agent 256 chars,
credential and request ids 128), and the collapse map is bounded (10,000
groups, a warning once a minute when saturated). `submit_call` waits for
Task 7. `EVENTS` holds about 95 names, `REASONS` the closed reason list
(some names are the implementer's reading of Tasks 9 and 10:
`registry_credential.*`, `package_registry.*`; alert types are left out).
`cost_<part>` columns export as `sekisho.cost.<part>_usd`. Opus review: 0
Critical, 3 Important (long User-Agent aborting a caller's transaction,
duplicate rows on retry, stop time vs docs), 9 minors; re-review of the
fixes: 0 Critical, 0 Important, 3 minors, fixed (second fix round). WSL2:
core audit 5/5, store audit 18/18, workspace 1666 passed, e2e `people`
13/13 with an `audit.started` row per replica. The disk filled up mid-run
(2026-12-22) and was freed by deleting Windows `target/debug` and a Docker
prune; nothing of the work was lost.

---

### Task 4: What `extAuthz` sees: the coding tool, the User-Agent and the client's address (D227–D229, D277)

**Left by Task 2 (`.private/research/spike-plan-6.md`):** the hook gets
all six headers on the model, MCP public and A2A call routes, and
`x-sekisho-peer` from `source.address` (the connection IP, no port)
overwrites a client's copy **for the hook only**: a forged copy still
reaches ext_proc, the provider, the MCP server and the A2A agent, and
descriptors read it. So add `x-sekisho-peer` to the transformation
`remove` lists of the model, MCP public and A2A call routes, and make the
e2e test send a forged `x-sekisho-peer` and assert the hook is shown the
real address and the provider, the MCP server and the agent receive none.
The strings that passed `validate.sh`: `addRequestHeaders`
`{"x-sekisho-env": "request.path.split(\"/\")[2]", "x-sekisho-model":
"llm.requestModel", "x-sekisho-peer": "source.address"}`; `metadata`
`{key: response.headers["x-sekisho-key"], person:
response.headers["x-sekisho-person"], tool:
response.headers["x-sekisho-tool"]}`; `includeRequestHeaders`
`["authorization","origin","user-agent","x-sekisho-tool",
"x-claude-code-session-id","session-id","x-forwarded-for","traceparent"]`.
In `transformations.request.set` keys apply in order: `x-sekisho-env`
must come before `:path` (keep the map ordered where it is built).

**Files:**
- Create: `crates/sekisho-hooks/src/context.rs`
- Modify: `crates/sekisho-core/src/coding_tool.rs` (the logic),
  `crates/sekisho-gateway/src/render/{mod,mcp,a2a}.rs`
  (`includeRequestHeaders`, today `["authorization", "origin"]` at
  `mod.rs:192`; `addRequestHeaders`; `metadata` `tool`, `tool_version`,
  `session`; all in the strings Task 2 proved),
  `crates/sekisho-hooks/src/{authz,a2a,mcp_guard}.rs` (answer
  `x-sekisho-tool`, `x-sekisho-tool-version`, `x-sekisho-session` to the
  gateway as metadata, never upstream), `crates/sekisho-hooks/src/lib.rs`
  (`HooksState` holds the trusted proxies from `SEKISHO_TRUSTED_PROXIES`)
- Test: `crates/sekisho-core/tests/coding_tool.rs`,
  `crates/sekisho-hooks/tests/context.rs`,
  `crates/sekisho-gateway/tests/render.rs` (snapshot), e2e `models` (one
  test)
- Docs: `docs/gateway.md` (which client headers reach Sekisho's hook and
  are removed before the provider; the tool header never decides access,
  budgets or prices), `docs/running.md` (`SEKISHO_TRUSTED_PROXIES` now
  also applies to gateway routes)

**Interfaces:**
- Produces, in `sekisho_core::coding_tool`: `enum ToolName { ClaudeCode,
  Codex, GeminiCli, QwenCode, Opencode, KiloCli, Pi, CopilotCli, Other,
  Unknown }` (`as_str()`: plan 4's adapter names, `other`, `unknown`);
  `fn parse_tool(tool_header: Option<&str>, user_agent: Option<&str>,
  claude_session: Option<&str>, codex_session: Option<&str>) -> ToolInfo`
  (D228: the version by that tool's User-Agent pattern in
  `.private/research/coding-tool-attribution.md` section 3, at most 32
  characters of `[0-9A-Za-z.+-]`, else none; the session only from Claude
  Code's and Codex's headers, at most 128 printable ASCII); `fn
  clean_user_agent(&str) -> String` (D229: 256 printable ASCII).
- Produces, in `sekisho_hooks::context`: `struct RequestContext { tool:
  ToolInfo, user_agent: Option<String>, client_address: Option<IpAddr>,
  trace_id: Option<String>, route: &'static str }`; `fn
  request_context(headers: &HeaderMap, trusted: &[IpNet], route:
  &'static str) -> RequestContext` (peer from `x-sekisho-peer`, then
  `sekisho_core::client_address::client_address` with
  `x-forwarded-for`; the trace ID from a well-formed `traceparent`).

- [x] **Step 1: Write the failing tests.** `parse_tool`: each tool's
  User-Agent from the note gives its version; Qwen Code's `claude-cli/…`
  with `x-sekisho-tool: qwen-code` is Qwen Code; no header is `unknown`, a
  foreign value `other`; a 40-character version is none; a session with a
  newline is none. `clean_user_agent` cuts to 256 and drops control bytes.
  `request_context`: a trusted proxy's `x-forwarded-for` is used, an
  untrusted one isn't. Render snapshot: the three route kinds carry Task
  2's headers and metadata.
- [x] **Step 2: Run** `cargo test -p sekisho-core -p sekisho-hooks -p
  sekisho-gateway`. Expected: FAIL.
- [x] **Step 3: Implement**; run `validate.sh` on a rendered config.
- [x] **Step 4: e2e** `the_tool_header_reaches_the_hook_and_not_the_provider`
  (the mock sees no `x-sekisho-*` header; a client's forged
  `x-sekisho-peer` is overwritten; the hook saw `claude-code` and the
  version). Run e2e `models` once. PASS.
- [x] **Step 5: Docs** as listed. `cargo test --workspace`. Ask, then
  commit `feat(hooks): the coding tool, User-Agent and client address
  reach the hooks (D227, D228, D229)`.

**As built (2026-12-22, committed `3a9d2d4`):** as planned, with these
changes. The client address needs `addRequestHeaders`
`x-forwarded-for: request.headers.join()["x-forwarded-for"]`:
`includeRequestHeaders` passes a header's first line only. `codex` versions
are read from `codex_cli_rs/`, `codex_exec/` and `codex-tui/`. Every
forwarding route removes all of Sekisho's header names (one list in
`render/mod.rs`). The hook logs one `debug` line per request (tool, version,
address, route), shown only by the e2e build. There is no `models` suite:
`hosts`, `mcp` and `a2a` ran. Opus review 2 Important, fixed in one round.

---

### Task 5: Every refusal recorded (M3; D354, D359)

**Left by Task 4:** agentgateway's access log writes each request's path
and query (`http.path`), so a key sent as `?key=sek_...` is logged in full
although Sekisho refuses it. That exists today and breaks D357's rule that
no token is written to a log line. As a step of this task, render
`frontendPolicies.accessLog` to drop or replace `http.path` (a field named
in `add` replaces the built-in one, `telemetry/log.rs`; check whether
`request.path` at log time is the original or the rewritten path), with an
e2e check that the gateway's log holds no key.

**Files:**
- Modify: `crates/sekisho-hooks/src/{authz,a2a,mcp_guard,credential}.rs`
  (the `debug!` at `authz.rs:194` and every other refusal path,
  `key_limits.refused` at `authz.rs:510, 521`, the budget check failure at
  `authz.rs:798`), `crates/sekisho-store/src/key_limits.rs` (its
  `key_limits.refused` lines), `crates/sekisho-auth/src/{tokens,exchange,device}.rs`
  (refused refresh, code reuse, refused exchange including
  `delegation_refused`), `crates/sekisho-server/src/api/mod.rs` (the
  caller extractor: a presented credential refused with 401, and every
  403), `crates/sekisho-mcp/src/refusals.rs` (`warn_beyond`: a step-up
  beyond a scope cap, D179)
- Test: `crates/sekisho-hooks/tests/refusals.rs` (new),
  `crates/sekisho-auth/tests/oauth.rs`,
  `crates/sekisho-server/tests/api_refusals.rs` (new), e2e
  `crates/sekisho-e2e/tests/audit.rs` (new)
- Docs: `docs/audit.md` (new: what is recorded and why, the event and
  reason lists, collapsing; linked from `docs/README.md`), `docs/gateway.md`
  (refusals are recorded)

**Interfaces:**
- Consumes: `AuditWriter::submit`, `RequestContext`.
- Produces: `fn refusal(event: &'static str, reason: &'static str, ctx:
  &RequestContext, credential: Option<Credential>, actor: Actor,
  environment: Option<EnvRef>, now) -> AuditEvent` in
  `sekisho_hooks::authz`. Events: `auth.refused` (a credential that
  didn't authenticate: unknown, revoked, expired or suspended key;
  invalid, expired or ended token; a respelled key, D332),
  `access.refused` (an authenticated caller refused: `wrong_environment`,
  `no_access`, `model_not_allowed`, `key_limits`, `budget_exhausted`,
  `server_quarantined`, `tool_not_granted`, `delegation_refused`, …),
  `token.refresh_refused` (`session_expired`, `session_ended`,
  `refresh_reused`, `idp_refused`), `token.exchange_refused`,
  `mcp.scope_beyond_cap`. Reasons are the `error.code` strings the
  answers already carry; each new one joins `REASONS`.
- A request with no credential at all is `auth.refused` `no_credential`,
  actor `anonymous`, collapsed by address, route and environment. The claims of a token
  that failed verification are never recorded as an identity: only its
  `kid` in `details`, and the reason.

- [x] **Step 1: Write the failing tests:** one per path above (hooks: a
  revoked key, an expired delegated token, `delegation_refused`,
  `wrong_environment`, a model outside a key's limits, a respelled key;
  auth: a reused refresh token, a refused exchange; API: a non-admin's
  403), each asserting the row's event, reason, credential ID and actor,
  and that **the presented secret appears nowhere in the row's text**.
  `a_refusal_storm_is_one_row_with_a_count` (1,000 refused requests in 2 s
  → one row, `count` 1,000). `refusals_keep_the_hook_fast`: the
  `hooks_add_under_5ms_median` loop with every request refused, run alone
  in WSL2.
- [x] **Step 2: Run** them. Expected: FAIL (no rows).
- [x] **Step 3: Implement.** Each refusal also logs at `info`, target
  `audit`: event, reason, request ID; never a token.
- [x] **Step 4: Run** the tests and e2e `audit` once. PASS.
- [x] **Step 5: Docs** as listed. Ask, then commit `feat(audit): record
  every refusal with its reason (M3, D359)`.

**As built (2026-12-22, committed `da1b7d8`):** as planned, with these
differences. Reasons `not_found`, `forbidden`, `invalid_client` and
`unauthorized_client` joined `REASONS`. The access log's `http.path` is
`default(metadata.sekisho_path, request.path)`; the model and A2A call
routes keep the client's path in `sekisho_path`. The review found that a
collapsed row could name the wrong person: the collapse key now holds the
actor (D359 amended). `tool_not_granted` moved to Task 7.
`server_quarantined` is never recorded: the hooks' cache drops
quarantined entries, so they look unlisted (`docs/audit.md` says so).
Step 1's "one per path" is short: several reasons have no test of their
own. Checked: WSL2 fmt and clippy clean; store, hooks, auth, server,
gateway and mcp 1102 passed; e2e `audit` 2/2 and the speed test (refused
935 us, bare 947 us); `a2a` 18/18 before the fix round.

**Gaps closed afterwards (2026-12-23, committed `9cb9e28`):** `server_quarantined` is now
recorded (the cache carries the held names, read by no allow decision),
an IPv6 address counts as its /64 in the collapse key (D359 amended
again), and every recorded reason has a row test. Still not recorded as
quarantine: an agent called as a tool on Sekisho's own MCP endpoint, an
environment where two listed names clash, and an idle stream. Opus
review: no Critical or Important. WSL2: workspace 1733 passed; e2e
`audit`, `mcp` 30, `a2a` 18.

**Second round (2026-12-23):** now recorded: a call to a quarantined
agent's tool on Sekisho's own MCP endpoint, and an idle stream a
quarantine cuts. The guard writes a quarantine row for an MCP server only
once the answer is not a 2xx, so a served call is no longer recorded as
refused (one rare case is left, in `docs/audit.md`). One read of the
cache decides a cut and its record. The clash case was not a quarantine
gap. The snapshot query takes 38-43 ms inside `auth_snapshot` at 3,000
environments that all hold one quarantined server and toolkit; unchanged.
Opus review: 1 Important (docs), fixed; re-review clean. WSL2: workspace
1739 passed, e2e `audit` 3, `mcp` 30, `a2a` 18; after the fix round
store, hooks and mcp 727 passed.

---

### Task 6: Model calls: one row per request, which charges the budgets (D364)

**Left by Task 2:** "Task 2's default" means every new descriptor entry is
written `default(<expr>, "")` (`user_agent`, `session`, `tool_version`) and
`tool` as `default(extauthz.tool, "unknown")`, fed by the hook's `metadata`
mapping. `request.headers["x-sekisho-tool"]` can't be used: the existing
transformation removes it before descriptors are built. Without a default
the descriptor, and its charge, is silently dropped (D228).

**Left by Task 4:** the `user_agent` entry must not read
`request.headers["user-agent"]`: a client that sends two `User-Agent`
lines makes it a list, which `default` keeps, the descriptor is dropped
and the request isn't charged. Read the hook's cleaned value through
`extauthz.*` (as `tool_version` and `session` do), or at least
`default(request.headers.join()["user-agent"], "")`, and test that a
request with two `User-Agent` lines is charged.

**Left by Task 3:** add `model_calls` to `PARTITIONED` in
`crates/sekisho-store/src/audit/mod.rs` (the list `ensure_partitions` and
`ensure_partition_for` walk), and use `record_*`-style client-side ids
(`now_v7`, `on conflict (occurred_at, id) do nothing`) as Task 3's writer
does, so a retry can't double a charge row. Cost columns are named
`cost_<part>`, exported as `sekisho.cost.<part>_usd`.

**Files:**
- Create: `crates/sekisho-store/migrations/0027_model_calls.sql`,
  `crates/sekisho-store/src/model_calls.rs`
- Modify: `crates/sekisho-hooks/src/ratelimit.rs` (`charge_unreported`,
  `report`, `estimate`, `charge_budgets` write through
  `record_model_call`; the "spend not recorded" and "no price" warnings
  become the row's `priced_by` and `estimated`),
  `crates/sekisho-store/src/budgets.rs` (`charge` becomes a helper inside
  the transaction and reports crossings), `crates/sekisho-hooks/src/cache.rs`
  (an environment's labels, if not cached yet),
  `crates/sekisho-gateway/src/render/mod.rs` (descriptor entries `tool`,
  `tool_version`, `session`, `user_agent`, each with Task 2's default)
- Test: `crates/sekisho-store/tests/model_calls.rs`,
  `crates/sekisho-hooks/tests/ratelimit.rs`, e2e `spend`
- Docs: `docs/budgets-and-spend.md` (a request is charged once even when
  its report is repeated; what is kept per call; "no figure", never 0, for
  providers without cache counts), `docs/audit.md` (model calls)

**Interfaces:**
- Produces, in `sekisho_store::model_calls`: `struct ModelCall {
  request_id: String, occurred_at, actor: Actor, key_id: Option<String>,
  environment: EnvRef, labels: Value, provider: String, model: String,
  tokens: Tokens, spend: PartSpend, total: MicroUsd, priced_by: PricedBy,
  estimated: bool, status: Option<u16>, tool: ToolInfo, user_agent:
  Option<String>, trace_id: Option<String> }`; `struct Tokens { input:
  u64, output: u64, cache_read: Option<u64>, cache_write: Option<u64> }`
  (input without cache tokens, as `pricing.rs` already counts it); `struct
  PartSpend` with the same four parts in `MicroUsd`; `enum PricedBy {
  Admin, Catalog, Unpriced }`; `Store::record_model_call(&self, call:
  &ModelCall, budgets: &[Uuid], now) -> Result<Charged>`; `struct Charged
  { new: bool, crossings: Vec<Crossing> }`; `struct Crossing { budget:
  Uuid, window_start, threshold_percent: u8, before: MicroUsd, after:
  MicroUsd, limit: MicroUsd }` (Task 15 turns them into alerts in the
  same transaction).
- Migration `0027_model_calls.sql`: `model_call_ids (request_id text
  PRIMARY KEY, occurred_at timestamptz NOT NULL)`, the uniqueness a
  partitioned table can't hold alone; `model_calls` (Usage class,
  partitioned by month, primary key `(occurred_at, id)`, the struct's
  columns flattened, `user_agent` ≤ 256, no client address (D357), no
  foreign keys, the append-only trigger, indexes `(actor_id, occurred_at,
  id)`, `(on_behalf_of_id, …)`, `(environment_id, …)`, `(key_id, …)`,
  `(model, …)`, `(tool_name, …)`, `(request_id)`, `(recorded_at, id)`);
  `spend_daily` (Spend class: `day date`, payer, environment, key, model,
  tool name, `labels_sha256`, `labels`, `calls`, the four counts and
  spends, `total`; primary key on the first seven; not partitioned,
  upserted, so not append-only).
- `occurred_at` is the request's start as `record_start` saw it, else the
  charge's time.

- [x] **Step 1: Write the failing tests:**
  `a_repeated_charge_changes_nothing` (the same request ID twice → one
  row, each budget charged once, `spend_daily.calls` 1, `new` false the
  second time); `an_estimate_then_a_late_report_is_one_charge` (plan 1c's
  rule, now held by the database across replicas);
  `cache_counts_are_null_when_the_provider_gives_none`;
  `labels_are_kept_as_they_were` (relabel the environment after the call);
  `crossings_are_reported_once` (79 % → 81 % reports 80; 81 % → 82 %
  reports none); `an_agent_key_call_names_the_agent_and_its_creator`;
  `a_delegated_call_names_the_person`.
- [x] **Step 2: Run** them. Expected: FAIL to compile.
- [x] **Step 3: Implement.** One transaction: insert into `model_call_ids`
  `ON CONFLICT DO NOTHING`; no row → return `new: false`; else insert the
  call, upsert `spend_daily`, charge each budget (the existing upsert) and
  collect crossings of 50, 80 and 100 % (Task 15 makes thresholds
  settable). `ratelimit.rs`'s retries stay; they are now safe.
- [x] **Step 4: Run** the tests, `cargo test -p sekisho-hooks`, e2e
  `spend` once. PASS.
- [x] **Step 5: Docs** as listed. Ask, then commit `feat(spend): one
  model-call record per request, charged once (D364)`.

**As built (2026-12-24):** entries `trace_id` and `on_behalf_of`, the
`cost_*` and `status` measures and three hook headers were needed besides
the listed ones. Cost parts are optional. Charges of one shared budget now
queue: about 1,650 a second (4,950 before), off the request path. Edges and
the several-replica rule: D371. A second round, at the user's request,
closed the charging gaps with several replicas (but for a replica killed
mid-answer: plan 8) and the undercharge of hosts that send usage in every
chunk, and the free answers of Claude-format tools on hosts without usage. The store code was written alongside its
tests, not before them; mutations stand in for the RED run.

---

### Task 7: MCP tool calls and agent calls (D106, D262, D365, D372, D373)

**Left by Task 5:** a tool call that a key's limits or a grant refuse is
refused by agentgateway's rules and leaves no refusal record. This task's
guard records each `tools/call`: there, record `access.refused`
`tool_not_granted` too (D359), and take the line out of `docs/audit.md`'s
unrecorded list.

**Left by Task 4:** agentgateway logs an `error` for every A2A call whose
hook answer has no `x-sekisho-caller` (the `caller` metadata has no
default). Candidate: `default(response.headers["x-sekisho-caller"], null)`;
check that the agent is then sent no header at all.

**Left by Task 2:** the request ID `extproc.sekisho_request` exists only
where an ext_proc guard sets it, and today only the model route's does.
The MCP inner hop has no guard and no ID; the A2A card route has none
(a direct response). The MCP record is written by the **public** hop's
guard, the only place that sees the server's real status (401 shows in its
response phase). That guard and the A2A call guard must be taught to set
`sekisho_request`. The inner hop and the card route write nothing.

**The A2A request ID (D372, decided 2026-12-25):**
- `admit` makes the ID (32 random hex digits, without a replica's prefix,
  which only charging reads), writes the call's record with it and returns
  it in `Admitted`. The agent tools' path (`sekisho-mcp` `tools.rs`,
  `Via::post`) calls `admit` itself and writes its own end row.
- By route, `extAuthz` answers with it in a header that the route's
  `metadata` maps to `extauthz.request`; it isn't sent to the agent. The
  route's `extProc.requestAttributes` hands it, with the charge secret, to
  the guard, which checks the secret as the model route does, repeats the
  ID as `extproc.sekisho_request` (so Task 16's trace attribute works
  unchanged) and writes `agent.call_ended` when its stream ends, however
  it ends: no status if the agent never answered.
- Without an ID (a gateway on an older config) or the secret, the guard
  writes no end row and logs a warning.
- Proved on 2026-12-25 on the pinned gateway, with stand-in hooks and a
  mock agent: `requestAttributes` sees `extauthz.request` on an A2A route.
  In 60 of 60 calls (both A2A versions, plain and streamed, up to 20 at
  once, each with a forged `x-sekisho-request`) the guard got the hook's
  own ID and the secret, and the trace carried the ID it repeated; the
  agent received neither. A hook that sends no ID gives `""` through
  `default(extauthz.request, "")`. A refused call opens no guard stream.
  With the agent down (503) the guard gets the request headers only, then
  its stream ends. The attributes come with the first message alone, so
  the guard must keep them. Not tried: Sekisho's real hooks, and writing
  the row.

**The MCP request ID and record (D373, decided 2026-12-25):**
- The guard makes the ID on the request headers of the public MCP route
  and returns it as `extproc.sekisho_request` (`request_metadata`). It
  writes one row for a `tools/call`, once, when its stream ends, however
  it ends. No complete answer means `unknown`, whatever `client_status`
  says, and is decided before `mcp_outcome` is asked: on 2025-11-25 a
  client that left had already been sent a 200, on 2026-07-28 there was
  no status yet. A complete answer is the call's JSON-RPC result or
  error, or a server's refusal by HTTP status (400 or more), which needs
  no JSON-RPC body: a plain 401 stays a failure, `error_type` `401`
  (D262).
- The public route's transformation sets `x-sekisho-request` from
  `extproc.sekisho_request`. `own_target` sets it again from the request
  and every other target removes it. It goes into `SEKISHO_HEADERS`, so
  the other routes remove a client's copy, and into the MCP public
  route's exceptions there: agentgateway removes after it sets.
- Sekisho's own server (`services.rs`) reads it for `tools/call` only,
  takes exactly one value of 32 hex digits (else no parent), and carries
  it in `Call` to `Via::post`, so every agent request of the call,
  `agent_result`'s too, stores it as `parent_request_id`. `tasks/get` and
  `tasks/cancel` pass none.
- Migration `0028` adds `tool_calls.parent_request_id text NULL`: 0026 has
  only `request_id` and `trace_id`.
- The card route neither asks for `caller` nor for a request ID: its hook
  sends neither (see "Left by Task 4").
- Tried on 2026-12-25 with throwaway patches, the real guard, renderer
  and own server, and mock agents: the ID reached the agent request in 37
  of 37 calls, 20 of them at once; two requests of one call (a broken
  stream, then a resubscribe) had one ID, also for 12 calls at once;
  `agent_result`'s four polls had its own ID; no forged value got
  through; no other server or agent received the header; each guarded
  request ended once in the guard. Not tried: writing the row, and a
  replica killed mid-call.

**Files:**
- Modify: `crates/sekisho-store/src/audit/mod.rs` (`ToolCall` and its
  insert into 0026's `tool_calls`), the new migration
  `0028_tool_call_parent.sql` (D373), `crates/sekisho-gateway/src/render/{mod,mcp}.rs`
  and `crates/sekisho-mcp/src/services.rs` (`x-sekisho-request`, D373),
  `crates/sekisho-hooks/src/mcp_guard.rs`
  (`response_headers`, `response_body`: the guard Task 2 found sees the
  server's status writes the record), `crates/sekisho-hooks/src/a2a.rs`
  (`admit`, `a2a.rs:130`, writes the agent call once; the `a2a.call` log
  line at 199 stays), `crates/sekisho-hooks/src/{authz,extproc,a2a_guard}.rs`
  and `crates/sekisho-gateway/src/render/a2a.rs` (the request ID, D372),
  `crates/sekisho-mcp/src/{tools,probe}.rs` (the end
  of Sekisho's own client calls; `tool_probe.failed` becomes an event)
- Test: `crates/sekisho-hooks/tests/{mcp_guard,a2a}.rs`, e2e `mcp`, `a2a`
- Docs: `docs/audit.md` (MCP and agent calls; the status is the
  server's; `unknown`; the parent; a replica killed mid-call leaves no MCP
  record), `docs/mcp.md`, `docs/a2a-agents.md` (calls are recorded, an
  agent call once whether by route or tool)

**Interfaces:**
- Produces, in `sekisho_store::audit`: `struct ToolCall { kind:
  CallKind, request_id: Option<String>, parent_request_id:
  Option<String>, trace_id: Option<String>, occurred_at, actor: Actor,
  credential: Option<Credential>, environment: EnvRef, entry: Target,
  method: String, tool_name: Option<String>, client_status: Option<u16>,
  upstream_status: Option<u16>, jsonrpc_code: Option<i64>, tool_error:
  bool, outcome: Outcome, error_type: Option<String>, duration_ms:
  Option<u32>, a2a_task_id: Option<String>, grant_id: Option<Uuid>,
  definition_sha256: Option<[u8; 32]>, tool: ToolInfo, user_agent:
  Option<String> }`; `enum CallKind { Mcp, Agent }`; `fn
  mcp_outcome(upstream_status: Option<u16>, jsonrpc_code: Option<i64>,
  tool_error: bool) -> (Outcome, Option<String>)` (OTel's MCP rule:
  `error.type` the JSON-RPC code, else the HTTP status when ≥ 400, else
  `tool_error`), asked only for a call that got a complete answer (D373).
- MCP: each `tools/call` is recorded (with plan 5b's grant and definition
  digest when an agent called); `initialize`, lists and pings are not.
  A2A: one record per `message/send`, `message/stream` and `tasks/*`
  call.
- An agent call is written **only** by `admit` (D106). Rows are
  append-only, so when the call ends after it was written, its status is
  a second row, `agent.call_ended`, with the same request ID.

- [x] **Step 1: Write the failing tests:**
  `a_servers_401_inside_a_200_is_recorded_as_the_servers` (D262:
  `client_status` 200, `upstream_status` 401, outcome failure,
  `error_type` `401`); `a_tool_error_is_tool_error`;
  `a_jsonrpc_error_wins`; `one_record_per_tool_call_across_the_two_hops`
  (D309); `an_agent_call_by_route_and_by_tool_is_one_record_each`;
  `an_agent_calls_end_row_has_its_request_id` (by route and by tool; D372);
  `an_agent_that_never_answers_leaves_an_end_row_without_a_status`;
  `an_id_without_the_charge_secret_writes_no_end_row`;
  `a_clients_own_request_id_is_never_used` (A2A and MCP);
  `a_tool_call_without_a_complete_answer_is_unknown_whatever_its_status`
  (the client leaves mid-call, on both MCP protocols; D373);
  `every_agent_request_of_a_tool_call_names_it_as_parent` (a broken stream
  and `agent_result`);
  `an_agent_call_for_a_task_poll_or_cancel_has_no_parent`;
  `only_sekishos_own_server_gets_the_request_header`;
  `a_card_fetch_leaves_no_record_and_no_gateway_error`;
  `a_step_up_beyond_the_cap_is_recorded` (Task 5's event, end to end);
  no row holds a tool argument or result (a marker string sent as an
  argument is found nowhere).
- [x] **Step 2: Run** them. Expected: FAIL.
- [x] **Step 3: Implement.**
- [x] **Step 4: Run** the tests and e2e `mcp` and `a2a` once. PASS.
- [x] **Step 5: Docs** as listed. Ask, then commit `feat(audit): MCP tool
  calls with the server's status, agent calls once (D365)`.

**As built (2026-12-25, `3a7a710`):** as planned, with these additions. Migration 0028
also adds `agent_tool_grants.id`: `tool_calls.grant_id` had nothing to name.
The writer's calls are in `audit/calls.rs`, the hooks' in `calls.rs`; both
records are written when a value is dropped, so once however a call ends.
The candidate for `caller` holds: a null value removes the header. The review
found that agentgateway's own errors were recorded as the server's; they are
now told apart by their exact form (D374). An agent request made for a tool
call has the coding tool `unknown` and, for a person acting as an agent, the
credential `session`; the tool call's own record has the tool. Not
test-first: the store's code and one hooks test. Left: the JSON-RPC code of
an agent's error inside a 200 isn't recorded; a revoked grant's ID leads
nowhere until grants are audit events. The scale test wasn't run.

---

### Task 8: Account and sign-in events (D274, D275, D277, D375, D376)

**Left by Task 5:** refusals by the sign-in, consent and connect pages and
a denied device sign-in leave no record yet. D359 covers them: record them
here, and take those lines out of `docs/audit.md`'s unrecorded list.

**Revised 2026-12-25, before it was built,** after a review of this text
against the code at `aec3f51`. What the review found, and the task now
settles:
- sessions end for nine reasons in the code, none of them `logout` or
  `admin`, and five are missing from `REASONS`;
- an idle session is deleted by the purge without ever being ended;
- `forget_users` is also called when a person is disabled, refused at the
  identity provider or loses their connector; `prune` also ends
  connections whose cap or URL changed; `Store::disconnect` doesn't go
  through `retire`;
- a consent page opened in another browser doesn't know who opened it;
  only a connect link does (`connect.rs:171`);
- a failed sign-in often changes nothing, so it has no transaction to
  join, and `auth.failed` didn't collapse, so anyone could make a row per
  request;
- `sekisho-server` depends on `sekisho-auth`, so an extractor in the server
  can't serve the sign-in pages;
- `Store::migrate` runs `mcp::prune` before `ensure_partitions`: once
  `prune` writes records, one retired row in a month without a partition
  would fail the migration, and every retry of it.

**Files:**
- Modify, `crates/sekisho-core/src/audit.rs`: `AuditContext`, `EVENTS`,
  `REASONS`, `COLLAPSING`.
- Modify, `crates/sekisho-store/src/`: `audit/{mod,writer}.rs`,
  `sessions.rs`, `users.rs` (`sign_in`, `set_disabled`), `dex_tokens.rs`
  (`save_dex_token`, `mark_idp_refused`), `offboarding.rs`,
  `oauth_state.rs` (`code_reused`, `approve_device`, `deny_device`),
  `oauth_clients.rs`, `consents.rs`, `mcp/{connections,servers}.rs`,
  `environments.rs` and `catalog/{sources,syncs}.rs` (they call `prune` or
  `forget_entries_of_source`), `lib.rs` (`migrate`: `ensure_partitions`
  before `prune`).
- Modify, `crates/sekisho-auth/src/`: `refusals.rs` (`audit_context`),
  `oauth.rs`, `consent.rs`, `clients.rs` (`kind_of`), `connect.rs`,
  `device.rs`, `registration.rs`, `tokens.rs`, `revalidate.rs`,
  `sweep.rs`, `local.rs`, `exchange.rs` (the `delegated_token.issued` line
  at `:311` becomes an event).
- Modify, `crates/sekisho-mcp/src/{flow,connections}.rs`.
- Modify, `crates/sekisho-server/src/`: `api/mod.rs` (the extractor),
  `api/{users,connectors,local_accounts,connections,environments,catalog_sources}.rs`
  (pass the context), `app.rs` (the hourly purge).
- Test: `crates/sekisho-store/tests/account_events.rs` (new),
  `crates/sekisho-auth/tests/{oauth,consent,connect,device}.rs` (those
  that exist; else in `oauth.rs`), `crates/sekisho-mcp`'s flow tests, e2e
  `people`, `mcp`. Tests that end a session with `"logout"` use
  `"revoked"`.
- Docs: `docs/audit.md` (the events, their reasons, who a record names and
  who it is about; what still isn't recorded),
  `docs/people-and-sign-in.md`, `docs/mcp.md` (connections Sekisho ends
  are recorded with the reason).

**Interfaces:**

*Who acts.*
- `AuditContext` gains `credential: Option<Credential>`, which
  `with_context` copies, and `AuditContext::system()` (no address, no
  User-Agent). Its actor is a verified person or agent, `anonymous`, or
  `system`; its address and User-Agent come from the connection (D277),
  never from a field the client wrote.
- `sekisho_auth::refusals::audit_context(actor, &RequestContext) ->
  AuditContext`, from `api_context`'s result, serves the sign-in pages. The
  server's extractor in `api/mod.rs` calls it for the verified caller,
  with their session as the credential. `sekisho-mcp` can't see
  `sekisho-auth` and is handed a finished context.
- Store functions that write these events gain a trailing `ctx:
  &AuditContext`. Background work (the hourly purge, the key-owner sweep,
  a scheduled sync, `migrate`) passes `AuditContext::system()`; a sync an
  admin applies passes the admin.

*Whom a record is about (decided by the owner, 2026-12-25, D375).* The
actor is who did it: the admin, or `system`. The **target** of
`session.ended`, `account.connected`, `account.connect_refused` and
`account.disconnected` is the person whose session or account it is: kind
`person`, their user ID, their email. What was ended or connected goes in
`details`. Task 13 lets a person read the rows that target them.

*Which way a record goes in (D376).*
- A change writes its record with `audit::record` in its own transaction
  (D358). Functions that change more than one row, or that have no
  transaction today (`create_session_for`, `approve_consent`,
  `delete_consent`, `register_oauth_client`,
  `save_dex_token`, the password reset's `end_user_sessions`), get one.
- A denied device goes through the writer too, after `deny_device`'s
  commit: anyone can ask for a code and deny it, so a record in the
  transaction would be a row per two requests (Task 8's review).
- What changes nothing goes through `AuditWriter`: refusals with
  `refused`, and `token.delegated_issued` with `submit`.
- `COLLAPSING` gains `auth.failed`, `account.client_denied` and
  `account.connect_refused`. The collapse key gains the target's ID for
  `account.*` events, so refusals about two people never share a row.
- `audit::record_many(conn, &[AuditEvent])` inserts in chunks of 500, for
  a change that ends many sessions or connections.

*Events:*

| Event | Written | Outcome and reason | Holds |
|---|---|---|---|
| `auth.succeeded` | By `save_dex_token`, the sign-in's last write, in its transaction: never for a sign-in that then failed | success | Actor the person; `details`: connector, flow (`code`, `device`, `connect`), client ID |
| `auth.failed` | By the callback, `finish_sign_in` and the device pages | failure: `idp_refused` (Dex refuses the code, or the callback carries `access_denied`, which Dex v2.46.1's sign-in never sends), `user_disabled` (actor the person: `SignInOutcome::Disabled` carries their ID and email), `unknown_account`, `other_browser`, `expired`, `denied` (Deny on the device page: nobody is signed in there, so `anonymous`), `unavailable` | Flow and client ID, where known |
| `session.opened` (new) | By `create_session_for`, in its transaction | success | Credential the session; client ID, `resource` if any. Joins a session to the address that redeemed its code |
| `session.ended` | Beside each write of `end_reason`, one row per session | success; the reason is `end_reason`, word for word | Target the person; `details`: the ended session's ID and client ID. The credential stays the actor's: the admin's session, the person's own on `/oauth/revoke`, none for `system` |
| `token.delegated_issued` | By the exchange, through the writer | success | Actor the agent on behalf of the person; environment; credential the `jti`; `details`: session, expiry |
| `account.client_registered` | By `register_oauth_client` | success | Actor `anonymous`; target the client; redirects |
| `account.client_approved` | By `approve_consent` | success | Target the client, its name and ID; environment; `details`: how it registered, redirect |
| `account.client_denied` | By `delete_consent`, or the writer when nothing changes | failure: `denied`; `cancelled` (Cancel after approving); `no_access` (the person can't use the environment); `other_browser` and `expired` (actor `anonymous`); since 2027-01-02 (issue #76) `not_found`, by the callback, for a client gone during the sign-in | As an approval, where known |
| `account.connected` | By `save_connection` only; a token refresh (`ConnectionLock::replace`, `try_replace`) records nothing | success | Server, its URL, scopes granted; `replaced` when there was one before |
| `account.connect_refused` | By `connect.rs` and `flow.rs`, through the writer | failure; reasons below | Server and URL, where known |
| `account.disconnected` | By `retire` and `Store::disconnect` | success; reasons below | Server, its URL, scopes, connection ID |

- **Why a session ended:** `revoked` (`/oauth/revoke`; the actor is the
  session's person), `disabled`, `offboarded`, `password_reset` and
  `connector_deleted` (the admin), `idp_refused`, `idle`, `reused` and
  `code_reused` (`system`: whoever holds a stolen token is unknown). Task
  11 adds `absolute_limit`.
- **Idle sessions are ended before they are purged.**
  `purge_sign_in_records` first ends, in batches of 500, open sessions
  past `idle_expires_at` (`ended_at = now`, `idle`, the idle time in
  `details`; `now`, so that the month has a partition), one record each.
  It then deletes sessions that ended more than 7 days ago. Two replicas
  can't record one session twice: the update holds only where `ended_at is
  null`.
- **Why a connection ended:** `retire(conn, ended: &[(Uuid, &'static
  str)], ctx, now)` reads the rows' person, server and URL before it
  deletes them. `forget_users` takes the reason from its caller:
  `offboarded`, `disabled`, `idp_refused` or `connector_deleted`.
  `forget_entries_of_source` passes `source_removed`;
  `delete_admin_oauth_client` passes `client_removed`;
  `Store::disconnect` writes `by_person`. `prune` compares each unusable
  connection with what is usable now: the same entry and URL under another
  cap is `cap_changed` (a wider cap ends it too, so the name isn't
  `cap_narrowed`); the same entry at another URL is `server_moved`;
  otherwise `no_environment`.
- **Why a connection was refused:** each `ConnectError` maps to one code:
  `NoSuchServer` `not_found`, `NotNeeded` `not_needed`, `Gone` `expired`,
  `OtherBrowser` `other_browser`, `BeyondCap` `scope_beyond_cap` (the
  scopes in `details`), `OtherIssuer` and `NoClient` `no_oauth_client`,
  `Server` `server_failed`, `WrongAnswer` `wrong_issuer`, `Refused`
  `server_refused`, `Superseded` `superseded`. `Store` is a failure, not a
  refusal: no record. The text in `Server` comes from outside and is never
  recorded. A link opened by someone else is `wrong_person`: the actor is
  who opened it, the target whose link it was. In `flow::finish` the actor
  is `anonymous` until the browser's cookie is checked.
- `clients::kind_of(id) -> ClientKind` tells from the ID alone how a
  client registered (built in, a document's URL, or registered), so an
  approval fetches nothing and `consents` needs no column.
- The page a person without access sees sends `decision=leave`, not
  `deny`: its refusal is already recorded, so leaving adds no row.
- `REASONS` gains `denied`, `cancelled`, `unknown_account`,
  `other_browser`, `not_needed`, `no_oauth_client`, `server_failed`,
  `wrong_issuer`, `server_refused`, `superseded`, `disabled`,
  `connector_deleted`, `password_reset`, `reused`, `code_reused`,
  `cap_changed`; it loses `logout`, `admin` and `cap_narrowed`, which
  nothing writes. `EVENTS` gains `session.opened`.
- `key.created` is Task 9's, with `personal_connections` (D249).

*Not recorded, and `docs/audit.md` says so:* malformed requests (no
`state`, a bad form token), refused registrations (429 or bad metadata),
and **what Dex refuses itself: a wrong password, an unknown email, a
refusal at the identity provider** (the person says no, or isn't in a
required group). Checked against Dex v2.46.1 on 2026-12-25: it answers on
its own page and never sends the browser back, so Sekisho hears nothing
(all run live: wrong passwords, an unknown email, a GitHub
`access_denied`, and an OIDC connector's `allowedGroups`). The docs say to
look in Dex's log: `failed login attempt: Invalid credentials.` with the
email typed, and `failed to authenticate` with the provider's reason. For
an OIDC connector's groups that is `user not a member of allowed groups`,
which doesn't name the person. Dex's metrics count the 401s by route.

- [x] **Step 1: Write the failing tests.**
  - Store: `each_way_a_session_ends_is_recorded_once` (every reason
    above, with its actor and target); `an_idle_session_is_recorded_
    before_it_is_purged` (nobody refreshes it; two purges at once leave one
    row); `each_way_a_connection_ends_is_recorded_with_its_reason` (every
    reason above, `cap_changed` for a wider and a narrower cap);
    `a_rolled_back_connection_leaves_no_record`;
    `refreshing_a_connection_records_nothing`;
    `migrate_prunes_in_a_month_without_a_partition`;
    `ending_3000_sessions_at_once_records_each`.
  - Auth: `a_sign_in_whose_dex_token_isnt_kept_is_not_a_success`;
    `each_refused_sign_in_has_its_reason`;
    `refused_sign_ins_collapse` (100 callbacks with
    `error=access_denied` from one address are one row, `count` 100);
    `a_link_opened_by_someone_else_names_both`;
    `refusals_about_two_people_are_two_rows`;
    `a_consent_in_another_browser_names_nobody`;
    `deny_cancel_and_leave_differ`;
    `an_approval_says_how_the_client_registered` (each `ClientKind`);
    `a_session_leads_to_its_sign_in`;
    `a_delegated_token_is_recorded_without_the_token`.
  - Both: every reason written is in `REASONS`; no token, code, `state`,
    cookie, header value, PKCE verifier or server error text in any row.
  - e2e `people`: a wrong password on Dex's page, then the right one:
    exactly one `auth.succeeded` and no `auth.failed` (a Dex upgrade that
    starts reporting it fails here).
- [x] **Step 2: Run** them. Expected: FAIL.
- [x] **Step 3: Implement.** Keep the lock order: the person, then their
  sessions, then their Dex token, then their connections.
- [x] **Step 4: Run** the tests, `cargo test -p sekisho-core -p
  sekisho-store -p sekisho-auth -p sekisho-mcp -p sekisho-server`, e2e
  `people` and `mcp` once. PASS.
- [x] **Step 5: Docs** as listed. Ask, then commit `feat(audit): account
  and sign-in events, each with its reason and whom it is about (D274,
  D275, D375, D376)`.

**As built (2026-12-25, `5351b6b`):** as planned, with these
differences. A device's `auth.succeeded` is written by `approve_device`,
that sign-in's real last write. A denied device goes through the writer, so
it collapses (the review's I1). A wrong or expired device code is
`auth.failed`, `expired`. `leave` by someone who has access by then counts
as *Deny*. The `system` rows of `/oauth/token` keep the address of the
request that presented the token. Any sync an admin starts names the admin.
URLs and client IDs are cut to 1,024 characters and long lists shortened,
since `details` over 4,096 bytes is dropped whole; control characters are
left out of lists, since `jsonb` refuses a NUL. `time`'s `formatting`
feature is on in two crates. Losing access to an environment ends no
connection and leaves no record (documented).

**For Task 9:** the server's extractor of `AuditContext` is in `api/mod.rs`
and answers 500 where there is no verified caller. A test that counts
audit rows after making a session needs
`sekisho_testkit::audit::rows_but_sessions`.

---

### Task 9: Admin changes, part 1: people, groups, keys, agents, budgets and sign-in setup (D345, D357, D358, D377, D378)

Every change to a person, group, key, agent, tool grant, budget, connector
or signing key is recorded, with the target's state before and after, in
the change's own transaction. This task also ends the `tracing` lines with
`target: "audit"` that plan 5b left (D345).

**Revised 2026-12-25, before building**, after checking the first text
against `00aa67e`: its view types live in `sekisho-server`, which the store
can't use; six of its events had nothing that writes them and ten changes
had no event; three ways to become an admin were outside it; and several
changes have no single transaction to join. The owner decided D377; D378
is ours.

**What the code does today (`00aa67e`):**
- The event names of the first text are already in `EVENTS` (Task 3).
- `target: "audit"` lines: hooks `authz.rs:543` (`agent_key.used`), `:583`
  (`delegated_token.used`), `:839` and `:850` (`key_limits.refused`),
  `a2a.rs:209` (`a2a.call`); server `api/agents.rs` (5), `agent_keys.rs`,
  `groups.rs`; store `agent_keys.rs` (4), `key_limits.rs` (2),
  `tool_grants.rs` (7), and `audit/writer.rs:218`, the writer's own line
  for each refusal, which stays.
- Two store calls for one change: `api/users.rs` `patch` (admin mark, then
  disabling), `api/agents.rs` `patch` (link, then description),
  `sekisho-auth`'s `local::invite` (user, then link) and `local::reset`
  (sessions, Dex token, link).
- Dex is changed first, and the database after, by `connectors::delete`,
  `local::reset` and `local::delete`. `connectors::put` changes only Dex.
- `Store::connector_deleted` returns early when nobody signed in through
  the connector.
- No code updates a budget or a group, deletes an agent, rotates a
  person's key or changes a key's limits.

**Files:**
- Create: `crates/sekisho-store/src/audit/change.rs`,
  `crates/sekisho-server/src/api/audited.rs`
- Modify, `crates/sekisho-core/src/audit.rs`: `EVENTS`, `REASONS`
- Modify, `crates/sekisho-store/src/`: `users.rs`, `groups.rs`, `keys.rs`,
  `key_limits.rs`, `agents.rs`, `agent_keys.rs`, `tool_grants.rs`,
  `budgets.rs`, `offboarding.rs`, `setup_links.rs`, `signing_keys.rs`,
  `sessions.rs`, `catalog/syncs.rs` (stale grants of an A2A entry)
- Modify, `crates/sekisho-auth/src/`: `local.rs` (invite, reset, delete,
  `admin_link`, the setup link, the first admin), `dex.rs` (`put_connector`
  says whether it created the connector; the testkit's fake too)
- Modify, `crates/sekisho-server/src/`:
  `api/{mod,users,groups,local_accounts,keys,me,agents,agent_keys,agent_grants,budgets,connectors,signing_keys}.rs`,
  `app.rs` and `main.rs` (signing-key rotation passes `system`)
- Modify, `crates/sekisho-hooks/src/{authz,a2a}.rs` (log lines),
  `crates/sekisho-testkit` and every test that calls a changed store
  function (hooks, mcp, cli, auth, server and store)
- Test: `crates/sekisho-store/tests/admin_changes.rs` (new),
  `crates/sekisho-server/tests/audit_coverage.rs` (new),
  `crates/sekisho-auth`'s tests of `/setup` and the setup link, e2e
  `audit`. About 35 assertions in eight files read the log lines
  (`audit.of(...)` in hooks `a2a.rs`, `limits.rs`, `readonly.rs`; server
  `agents.rs`, `agent_grants.rs`; store `agent_keys.rs`, `key_limits.rs`,
  `offboarding.rs`, `tool_grants.rs`): those about a change now read
  `audit_events`. None is dropped
- Docs: `docs/audit.md` (the events, what `before` and `after` hold, who a
  record is about, connector changes, what writes nothing),
  `docs/agents.md` and `docs/environments-and-keys.md` (records, no longer
  log lines), `docs/a2a-agents.md` (`a2a.call` is a `debug` line; the
  record is the agent call's), `docs/people-and-sign-in.md` (changes to
  people and groups, setup links and `admin-link` are recorded; people see
  changes to their keys and groups, once Task 13 serves them)

**Interfaces:**

*Writing a change.* In `sekisho_store::audit::change`:
- `fn change_event<T: Serialize>(ctx: &AuditContext, event: &'static str,
  target: Target, before: Option<&T>, after: Option<&T>, now) ->
  AuditEvent`, and `async fn record_change<T: Serialize>(conn: &mut
  PgConnection, …the same…) -> Result<()>`, which writes it. A change of
  many rows collects its events and calls `record_many`.
- The states are the store's own types, made for this: `PersonRecord`,
  `GroupRecord`, `KeyRecord`, `AgentRecord`, `GrantRecord`,
  `BudgetRecord`, `ConnectorRecord`, `SigningKeyRecord`. Each names its
  fields one by one, never a whole row, so a column added later isn't
  recorded by accident. None has a password, hash, ciphertext, key or link
  token, client secret or connector config. Times that only show use
  (`last_sign_in_at`) and spend are left out.
- Lists someone else chooses the length of (a key's models, entries and
  tools) go through `listed`; identity provider groups have sizes of their
  own, about 14 KiB in a state and 1.5 KiB for each list in `details`. As a last guard,
  `insert_rows` replaces a `before` or `after` over 16,384 bytes of JSON
  with `{"dropped": true, "bytes": n}`, as it does for `details`.
- **A call that changes nothing writes no record:** marking an admin who
  is one, disabling twice, revoking a revoked key, suspending a suspended
  one, joining a group one is in, giving a level already held, asking
  again for a grant, refusing a refused one, the same link or description.
  Each function compares under the lock it already takes. A person's own
  changes (`/me/keys`) are recorded like an admin's.
- Store functions that write these events gain a trailing `ctx:
  &AuditContext`, as in Task 8; background work passes `system()`.

*Whom a record is about (D375; keys and groups decided by the owner,
2026-12-25, D377).* The actor is who did it. The target is:

| Change to | Target |
|---|---|
| A person or a local account | The person (`person`) |
| A person's key, by anyone | The key's owner (`person`); `details.key_id` and `details.key_name`; the row's environment is the key's |
| Who is in a group | One row per person who joined or left: the person; `details.group`, `details.change` (`joined`, `left`). For an agent, the agent |
| An agent, its link, levels, keys and grants | The agent (`agent`, its user ID, its name); a key in `details.key_id`; a level's subject in `details` |
| A group made or deleted, a budget, a connector, a signing key | Itself (`group`, `budget`, `connector`, `signing_key`) |

So a person finds what an admin did to their keys and groups among their
own records (Task 13), without the admin's address (D376). An admin finds
a key's changes by `details.key_id` (Task 13's `key` filter).

*Events.* New in `EVENTS` are marked **+**. `group.updated`,
`budget.updated`, `agent.deleted`, `key.rotated` and `key.limits_changed`
leave `EVENTS`: nothing writes them. The change that first does adds them
back.

| Event | Written by | Holds |
|---|---|---|
| `user.admin_granted`, `user.admin_revoked` | `set_admin` and the users `PATCH` | `details.via`: `api`, `setup` (the first admin) or `setup_link` |
| `user.disabled`, `user.enabled` | `set_disabled`; the agents' twin writes `agent.*` | Before and after |
| `user.updated` | `sign_in` and `confirm_identity`, in their transaction, when the identity provider's groups or email differ from those stored (a first sign-in that brings groups too) | Actor `system`: the identity provider changed it. Before and after: these can make someone an admin through `SEKISHO_ADMIN_GROUPS` |
| `user.offboarded` | `offboard` | `after` lists, through `listed`, the environments, entries and sources handed over, and Git mode; `details`: the new owner and the counts |
| `group.created`, `group.deleted` | `create_group`, `delete_group` | The name; at deletion the number of members, and one `group.members_changed` (`left`) per member |
| `group.members_changed` | `add_member`, `remove_member`, `delete_group` | As above; never the member list |
| `local_account.created` | `invite`, `admin_link` and `/setup`, when they make the account | |
| `local_account.password_reset` | `reset` | Beside Task 8's `session.ended` rows |
| `local_account.deleted` **+** | `delete` | Beside `user.disabled` |
| `local_account.password_set` **+** | The setup link's use, in `use_up`'s transaction. Since D411 (2027-01-02) two records with one request ID: `unknown` before Dex is asked, then `success` or `failure`; count `success` | Actor `anonymous` with the client's address: holding the link proves nothing more |
| `local_account.admin_link_created` **+** | `sekisho admin-link` | Actor `system`; never the link |
| `key.created` | `create_key*` | `details.personal_connections` (D249), the limits in `after` |
| `key.suspended` **+**, `key.resumed` **+** | `suspend` | `details.by_admin` |
| `key.revoked` | `revoke_key`; `offboard`, one row per key, reason `offboarded` | |
| `agent.created`, `agent.updated` (description), `agent.disabled`, `agent.enabled`, `agent.linked`, `agent.unlinked` **+** | The agents functions | The entry linked, by its path |
| `agent_access.granted` **+**, `agent_access.taken` **+** | `grant_access`, `revoke_access` | `details`: the level, and the person or group |
| `agent_key.created`, `agent_key.suspended` **+**, `agent_key.resumed` **+**, `agent_key.revoked` | As for people's keys; `offboard` revokes those the person made, one row each, reason `offboarded` | The creator |
| `agent_key.rotated` | `rotate_agent_key`: one row, not also `agent_key.created` | `details`: the new key, the one it replaces and when that one ends, both creators |
| `tool_grant.requested`, `.approved`, `.refused`, `.revoked` | The grant functions, one row per tool | `details`: the grant's ID (as MCP call records name it, Task 7), the entry, the tool, and who asked |
| `tool_grant.stale` | `record_probe` and the catalog syncs, in their transaction: one row per grant | Actor `system`, or the admin who applies the sync |
| `tool.first_seen_read_only` | `record_probe`: **one row per probe and server**, the tools through `listed` with their count, so a server that renames its tools can't add a row for each | Target the server (`mcp_server`), actor `system` |
| `budget.created`, `budget.deleted`; `agent_budget.created`, `agent_budget.deleted` | `create_budget`, `delete_budget`: `agent_budget.*` whenever the budget's person is an agent, whichever route made it | The scope, limit and window |
| `connector.created`, `connector.updated`, `connector.deleted` | `api/connectors.rs`, through the writer | See below |
| `signing_key.rotated` | `rotate_signing_key`, when it makes a key | Key IDs and algorithms; actor `system` for the hourly check and the first key |

*Changes with no single transaction.*
- `Store::update_user` (admin mark and disabling) and `Store::update_agent`
  (link and description) each do a whole `PATCH` in one transaction and
  write a row per change; a `PATCH` that is refused changes nothing.
  `create_invited_account` makes the user and the setup link together;
  `reset_local_account` ends the sessions, deletes the Dex token and makes
  the link together (users, sessions, Dex tokens, links: the usual lock
  order).
- `local::reset` and `local::delete` still change Dex first. If the
  database then fails, the admin gets the error and tries again; deleting
  an absent password is fine, and that try records it.
- The setup link: `use_up` records the password; `set_admin` stays a
  transaction of its own and records the mark. Marking the user inside
  `use_up`'s would lock the link before the user, against `set_disabled`'s
  order.
- **Connectors live at Dex, so their records go through the bounded
  writer** (`submit`) once Dex has answered. `before` is read from Dex's
  list first; if that fails nothing is changed. `connector_deleted` still
  records the people's rows in its own transaction. As the view leaves out
  the config, an update that changed only a secret or an allowed group
  would look like no change: `details.config_replaced` is `true` on every
  update, and no key or value of the config is recorded.

*Log lines.* `agent_key.used`, `delegated_token.used` and `a2a.call` become
`debug`, target `audit`: the call records already name the credential, the
person and the agent. The four `key_limits.refused` lines keep their
fields (which environment, how many keys) as plain `warn` lines without the
target: the hook's two refusals are Task 5's records, and the store's two
are an admin's edit turned down as invalid, which changes nothing. The
rest go.

- [x] **Step 1: Write the failing tests.**
  - Store, `admin_changes.rs`: one test per event family for the row, its
    actor, target, `before` and `after`;
    `a_rolled_back_change_leaves_no_row`;
    `a_change_that_changes_nothing_writes_nothing` (each case above);
    `an_admin_revoking_a_persons_key_targets_the_person`;
    `deleting_a_group_records_each_member`;
    `offboarding_records_each_key`;
    `idp_groups_that_change_are_recorded`;
    `one_probe_is_one_first_seen_row`; `a_huge_state_is_dropped_not_lost`;
    `no_secret_reaches_an_admin_record` (a local account, a setup link, a
    key, an agent key, a rotated signing key: their secrets' text and
    hashes are in no audit row).
  - Auth: `the_first_admin_is_recorded`, `a_setup_link_that_makes_an_admin_is_recorded`,
    `admin_link_is_recorded` (and the link itself is in no row).
  - Server: a connector created, updated with only a new client secret
    (`config_replaced`, the secret in no row) and deleted; a `PATCH` of
    both fields writes two rows and a refused one none.
  - Server, `audit_coverage.rs`, three checks. (1) It reads `api/mod.rs`
    with `include_str!`, takes each `.route(…)` to its closing
    parenthesis (many span lines), and finds every `post`, `put`, `patch`
    and `delete`. Each method and path must be in `AUDITED`
    (`api/audited.rs`), as its events, as a reason it writes none
    (`/api/v1/check/references` reads only) or as `Pending(10)`; an
    `{action}` route lists the events of all its actions; a table entry
    without a route fails too. (2) Every name in `EVENTS` is in `AUDITED`,
    or in a list beside it naming the code outside the routes that writes
    it (sign-in, probes, `/setup`, `admin-link`) or the task that will. So
    no event is left without a writer. (3) No `target: "audit"` is left in
    `crates/*/src` except the three `debug` lines and `audit/writer.rs`.
  - e2e `audit`: an admin revokes a person's key; the row targets the
    person and names the admin.
- [x] **Step 2: Run** them. Expected: FAIL.
- [x] **Step 3: Implement** in this order, compiling after each: core and
  `change.rs`; people, groups and local accounts; keys and budgets; agents,
  agent keys and grants; connectors and signing keys; log lines and
  coverage.
- [x] **Step 4: Run** in WSL2: fmt, clippy, `cargo test --workspace` (the
  new parameters reach the hooks, mcp, cli and auth tests), then e2e
  `people` and `audit` once each. PASS.
- [x] **Step 5: Docs** as listed. Ask, then commit `feat(audit): admin
  changes to people, keys, agents, budgets and sign-in, with before and
  after`.

**Fixed after it (`1581a60`):** when Dex had deleted a connector and the
database then failed, a second try got 404, so the people who used it kept
their sessions. Now it ends their access.

**As built (2026-12-25):** by an Opus 5.6 agent, reviewed by another: 0
Critical, 2 Important, fixed in one round. A connector change, and a setup
link's password, now finish on a task of their own, with outcome `unknown`
when Dex never answered (`DexError::NoAnswer`, a 503); identity provider
groups got sizes of their own. `audited.rs` has a second table,
`ELSEWHERE`, for events no route here writes: Task 10 moves its own out of
`Pending`. Deleting a connector reads Dex's list first (404, or 503 when
Dex can't be asked). A call that changes nothing no longer notifies the
other replicas. `rows_but_changes` (testkit) leaves out change records.

---

### Task 10: Admin changes, part 2: providers, models, environments, catalogs, quarantine and settings (D177, D358, D378)

**Revised 2026-12-25 with Task 9:** three kinds of change had no event
(MCP client credentials, A2A agent credentials, Git mode on and off), and
deleting an environment ended its keys and budgets without a word.

**Revised 2026-12-26, before building**, after checking the text against
`67b5c15`: applying a source and changing an entry's owner had no event;
`model.updated` and `model.prices_changed` had nothing that writes them;
environments and sources were read for `before` outside a lock; turning Git
mode on takes two transactions; and the text didn't say what a replaced
secret, an unchanged sync or a save of an unchanged environment records.
The choices are ours, under D378.

**Reviewed the same day by three reviewers and a judge**, who upheld 13
points (2 Important, 11 Minor), all in the text below: the keys of a deleted
environment are locked and revoked before they are recorded,
`environment.updated` says what changed, a save that loses a race is tried
again, and Git mode has a lock order.

**What the code does today (`67b5c15`):**
- A source's first sync applies itself, and so does each new commit of Git
  mode. Every other sync only stores what it found: environments change when
  an admin calls `POST …/apply` (`Store::apply_source`).
- `catalog` and `plugins` sources are read whole at every sync (hourly by
  default), so their outcome is `ok` also when nothing changed.
- Models are only created and deleted: no route or function changes one.
- `save_environment` reads the stored row with no lock on it. Git mode saves
  every environment of the repository again on each new commit, each in its
  own transaction.
- `update_source` locks the source, but merges the patch with what it read
  before the lock, so of two edits at once one can be lost.
- `enable_git_mode` adds or updates the source in one transaction and writes
  the `git_mode` row in another.
- `set_mcp_settings` has no transaction. `PUT /package-registries` sets both
  registries.
- `catalog_quarantines` doesn't say which revision was quarantined.
- `api/delivery.rs` and `api/gateway.rs` change nothing.

**Files:**
- Modify, `crates/sekisho-core/src/audit.rs`: `EVENTS`
- Modify, `crates/sekisho-store/src/`: `audit/change.rs` (the new record
  types), `providers.rs`, `models.rs`, `environments.rs`, `install.rs`
  (package registries, the backfill's marker), `oauth_clients.rs`
  (`set_mcp_settings`), `catalog/{entries,sources,syncs,git_mode,registries}.rs`,
  `mcp/{servers,agents}.rs`
- Modify, `crates/sekisho-server/src/`:
  `api/{audited,providers,models,environments,catalog_sources,catalog_entries,connections,package_registries,registry_credentials,mcp_settings,obot_vmcps,git_mode}.rs`,
  `catalog/{sync,git_mode}.rs`, `main.rs` (the one-time quarantine backfill)
- Modify, `crates/sekisho-testkit/src/audit.rs`: `CHANGES` gains
  `provider.`, `model.`, `environment.`, `catalog_source.`, `catalog.`,
  `registry_credential.`, `package_registry.`, `mcp_settings.`,
  `mcp_client.`, `agent_credential.` and `git_mode.`, or every test that
  counts rows after its set-up (`rows_but_changes`) fails
- Modify: every test that calls a changed store function, in the auth, cli,
  gateway, hooks, mcp, server and store crates (`add_source` alone is
  called in 30 test files)
- Test: `crates/sekisho-store/tests/admin_changes.rs`,
  `crates/sekisho-server/tests/audit_coverage.rs`, e2e `audit`
- Docs: `docs/audit.md` (the events, what is recorded when only a secret
  changed, what a sync and an apply record, what writes nothing),
  `docs/catalogs.md` (each quarantine and lifting is recorded, D177; a sync
  that finds something new and each apply are one record each; an entry's
  new owner is recorded; a Git mode apply is recorded with its commit),
  `docs/providers-and-models.md` and `docs/environments-and-keys.md`
  (changes are recorded; a provider key's replacement is recorded, never the
  key; deleting an environment records its keys and budgets; a save that
  keeps losing to other changes of the same environment is 409, send it
  again), `docs/mcp.md` (which issuers a client's `PUT` refuses),
  `docs/README.md`'s list of what isn't proven end to end (the e2e suite now
  reads a quarantine's records too), and `docs/audit.md`'s last "not
  recorded" bullet (a sync that keeps an old version because of a key's
  limits: the apply's record now names the entry)

**Interfaces:**

*Rules.* `record_change`, `change_event` and Task 9's rules: a record type
made for each state, no secret in it, the 16,384-byte guard, a trailing
`ctx: &AuditContext` on each store function that writes an event, no record
for a call that changes nothing. Added here:
- **A secret that is given is always recorded.** Sekisho doesn't compare it
  with the one it has, so a call that gives a token, password, client secret
  or credential writes its record even when nothing else changed, with
  `details.secret_replaced = true`. States say `has_token` where a secret
  can be missing. No record has the secret, its hash or its length.
- **`before` is read under the lock the change is made under**, never from
  an earlier read.
- The target is the thing itself, with its ID and name. A catalog entry's
  `target_kind` is its kind (`mcp_server`, as `tool.first_seen_read_only`
  has it) and its name its path, such as `mcp-servers/tools/github`.

*Events.* New in `EVENTS` are marked **+**. `model.updated` and
`model.prices_changed` leave `EVENTS`: nothing writes them, and the change
that first does adds them back. `setting.changed` stays, marked
`Writer::Pending(11)` in `ELSEWHERE`: Task 11's session lifetime is the
first setting without an event of its own.

| Event | Written by | Holds |
|---|---|---|
| `provider.created`, `provider.deleted` | `create_provider`, `delete_provider` | Kind, base URL, region or endpoint, credential kind, `allow_private_network`, APIs, catalog key |
| `provider.updated` | `update_provider`, when any of those but the credential changed | Before and after |
| `provider.key_replaced` | `update_provider`, when a credential is given (a cloud identity given again changes nothing) | The credential kind before and after. Beside `provider.updated` when both happened: two rows |
| `model.created`, `model.deleted` | `create_model`, `delete_model` | Its provider and prices |
| `environment.created`, `environment.updated` | `save_environment`, `set_environment_owner` | See below |
| `environment.access_changed` | `save_environment`, when the access groups differ, and at creation when there are any | The groups alone, before and after, within about 14 KiB, as identity provider groups are; `details`: those added and removed, 1.5 KiB each |
| `environment.deleted` | `delete_environment` | See below |
| `catalog_source.created`, `catalog_source.updated` | `add_source`, `update_source` | Kind, URL, ref, folder, username, `has_token`, `allow_private_network`; `secret_replaced` when a token is given |
| `catalog_source.deleted` | `delete_source` | `details`: how many entries, MCP clients, agent credentials and tool grants went with it |
| `catalog_source.synced` | `record_sync` | See below |
| `catalog_source.applied` **+** | `apply_in`, for a source other than Git mode's | The commit applied before and after; `details`: how many entries were updated, removed and refused, and their paths, `listed_within` 1,024 bytes for each of the three |
| `catalog.entry_owner_changed` **+** | `set_entry_owner` | The owner's ID and email, before and after |
| `catalog.entry_quarantined`, `catalog.entry_quarantine_lifted` | `quarantine`, `lift_quarantine` | `details`: the reason, and the applied revision's commit and digest (null when none is applied); for a lifting, the reason it had |
| `registry_credential.created`, `.updated`, `.deleted` | `set_registry_credential`, `delete_registry_credential` | Host and username. A `PUT` always gives the password, so it is always recorded |
| `package_registry.created`, `.updated`, `.deleted` | `set_package_registries`: one row for each of `npm` and `python` that changed, by whether it was and is set | The URL |
| `mcp_settings.updated` | `set_mcp_settings` | The two host lists, `listed_within` 7,000 bytes each, and dynamic registration |
| `mcp_client.set` **+**, `mcp_client.deleted` **+** | `set_admin_oauth_client`, `delete_admin_oauth_client` (when there was one) | The server; issuer and client ID |
| `agent_credential.set` **+**, `agent_credential.deleted` **+** | `set_agent_credential`, `delete_agent_credential` | The entry; the header's name, never its value |
| `git_mode.enabled` **+**, `git_mode.updated` **+**, `git_mode.disabled` **+** | `enable_git_mode` (off before, or on), `disable_git_mode` | URL, ref, folder, username, `has_token`, `allow_private_network`, GitHub API URL, who owns what it creates |
| `git_mode.applied` | `record_sync`, for each commit applied | The commit before and after; `details`: how many files were applied and refused and how many environments are no longer in Git, and the names of the last two (a refused file without one, its path), `listed_within` 1,536 bytes each |

*Environments.*
- `EnvironmentRecord` has every field of the spec and the owner. Its lists
  are cut so that a state always fits the guard: models and tools 2 KiB
  each, entries of every kind (as paths) and access groups 3 KiB each,
  labels and scopes 1 KiB each, and the description and notice 200
  characters each. `environment.access_changed`
  has the access groups in full, up to its 14 KiB, and a longer list says it
  was cut (`listed_within`).
- `environment.updated` has `details.changed`, the names of the record's
  fields that differ, and for models, entries and tools those added and those
  removed, `listed_within` 512 bytes each: the six lists and the names fit
  `details`. So a change past a list's cut, or past the 200th character of
  the notice, still says what it was. A server with no list of tools is
  `<server>: every tool`, so dropping the list doesn't look like allowing
  less.
- Whether anything changed is decided on the whole stored spec, the bound
  entries and the owner, never on the cut record. A save that changes only
  the access groups writes `environment.access_changed` alone; one that
  changes them and more writes both rows; a new owner, by `PUT` or `PATCH`,
  is `environment.updated`.
- A save that changes nothing writes and announces nothing, so a new commit
  in Git mode has rows only for the environments it changed. A new
  `git_path` is stored but isn't a change to record.
- **The lock.** `save_environment` locks the environment's row `for no key
  update`, as its upsert does (`for update` would hold up new keys), after the
  owner's and the models', where its upsert locks it today, and reads
  `before` under it. If the owner it kept, or the entries it bound from,
  changed since its first read, or an environment was made meanwhile, that
  try rolls back. `upsert_environment` and `apply_git_environment` then save
  again from a fresh read, three tries in all, then Conflict ("try again"):
  Git mode doesn't read a refused file again until the next commit.
  `create_environment` never tries again: a taken name is Conflict. An insert
  uses `KEEP`, so an update is never recorded as a creation.
- `check_environment` (`Save::Check`) records nothing.

*Deleting an environment* ends its keys and budgets by cascade.
`delete_environment` locks the row `for update`, which a new key or a budget
of the environment waits for, then every key of it `for update` in ID order,
revoked ones too, which a key's budget, suspension and revocation wait for.
It then sets `revoked_at` on the keys not yet revoked, as `offboard` does,
since `KeyAbout::revoked` takes `after` from the stored row. Only then does
it read those keys with `about_keys`, and the budgets, and delete the
environment. The same
transaction then writes `environment.deleted`, with its budgets (its own,
those of a person in it and those of its keys) through `listed` in
`details`, and one `key.revoked` or `agent_key.revoked`, reason
`no_environment`, for each key not yet revoked, suspended and expired ones
too, as `offboard` does. They come from `about_keys` and `KeyAbout::revoked`,
so they target the key's owner or agent (D377).

*Sources.*
- `update_source` locks the source, then reads it, checks the patch and
  merges it under that lock. This also ends the lost edit.
- `catalog_source.synced` is written only for a sync whose outcome is `ok`: a
  source's first always, and another when it found new or updated entries, or
  when its missing entries aren't those of the last sync whose outcome was
  `ok`. It has the commit, and how many are new, updated and missing. An
  `unchanged` sync's report is empty and is never compared; a failed sync has
  its error in `GET …/syncs/latest`.
- A first sync writes `catalog_source.synced` and `catalog_source.applied`.
  An apply is always recorded: it moves the applied commit. The actor is who
  asked for the sync or the apply, `system` for the scheduler.

*Git mode.*
- `enable_git_mode` adds or updates its source and writes the `git_mode` row
  in one transaction, through inner functions that `add_source` and
  `update_source` share. Two first enables at once: the second is Conflict.
- **Lock order**, which is offboarding's: `enable_git_mode` locks the actor
  `for share`, then the source, then the `git_mode` row. `disable_git_mode`
  locks the source first, then the environments, then the `git_mode` row,
  where it reads `before`, and then deletes the source.
- Its source has no `catalog_source.*` rows. Were a source route to reach
  it, a change is `git_mode.updated` and a deletion `git_mode.disabled`.
- `git_mode.applied` commits with the sync's report, after the environments'
  own transactions: a sync that fails in between leaves their rows, which
  are true, and the next one writes `git_mode.applied`, without the
  environments that sync found gone from Git, whose paths are cleared
  already.
- The same commit applied again, after a `PUT` of the settings, is recorded
  again, with the same commit before and after.

*Settings and credentials.* `set_mcp_settings`, `set_package_registries` and
`set_registry_credential` read, compare
and write in one transaction, under one advisory lock, since a setting never
set has no row to lock. `set_agent_credential` locks its catalog entry `for
no key update`, as `set_admin_oauth_client` does, and
`delete_admin_oauth_client` now does too, before it reads the connections:
a deletion racing a replacement would otherwise remove only the replaced
client. Deletions take `before` from `delete … returning`. Deleting an MCP
client also removes the replaced ones kept for older connections, so several
rows can come back: `before` is the current one, whose `replaced_at` is null.
With no current one, nothing is recorded.

*An MCP client's issuer.* `put_client` refuses (400) an issuer with user
info, a query or a fragment, as `api/git_mode.rs`'s `api_url` does: it would
put a password in the audit, and RFC 8414 allows neither of the last two.
The issuer is stored exactly as typed, since it is compared as text.

*Routes that need care in the coverage table.* Git mode's proposal opens a
pull request at GitHub and changes nothing here, so it writes none. Making an
environment from an Obot vMCP is `environment.created`; importing Obot
catalogs is one `catalog_source.created` for each. A route whose sync runs
in the background lists the sync's events too. `Audit::Pending` goes, and
`ELSEWHERE`'s range starts at 11.

*Quarantine backfill (D177).* `catalog_quarantines` (migration 0009) holds
the history plan 3 kept, and cascades when its entry is deleted.
`Store::backfill_quarantines` runs in `serve`, after `ensure_partitions` and
before the server listens:
- If `install_settings` has `audit_quarantine_backfilled`, it does nothing.
- It calls `Store::ensure_partition_for` for each month in the history, at
  the original times.
- One transaction inserts the marker first (`on conflict do nothing`), so a
  second replica waits there and then finds it. It copies each row as
  `catalog.entry_quarantined`, and `catalog.entry_quarantine_lifted` where
  it was lifted, at the original time, through `record_many`. The actor is
  who did it, by the email they have now, with no address or credential;
  `details` has the reason and `backfilled: true`, and no revision, which
  the history doesn't hold.
- An error stops the start, as a missing partition does: a later backfill
  would copy again what this version has recorded since.
- It writes records only, so Task 15 sends no alert for them. Rows older
  than the retention go with their month (Task 12).
- Known limit, for `docs/audit.md`: a quarantine made or lifted by a replica still on
  the old version after the backfill isn't in the audit, only in the entry's
  `quarantine_history`.

- [x] **Step 1: Write the failing tests.**
  - Store, `admin_changes.rs`: one test per event family for the row, its
    actor, target, `before` and `after`; and
    - `a_change_that_changes_nothing_writes_nothing` (a provider, a source,
      an environment, both settings, the same owner again for an entry and an
      environment, a cloud identity given again, removing an MCP client that
      isn't there);
    - `a_replaced_secret_is_recorded_though_nothing_else_changed` (a source
      token, a registry password, an MCP client secret, an agent
      credential, a provider key, Git mode's tokens);
    - `new_access_groups_have_a_row_of_their_own`, and
      `a_group_list_longer_than_the_environments_share_is_whole_there`;
    - `the_largest_environment_fits_a_record`, and
      `a_change_past_a_lists_cut_names_what_changed` (a tool, and a tool list
      dropped);
    - `a_save_racing_a_save_records_the_right_before` (the test holds the
      row's lock until the save waits on it, `wait_event_type = 'Lock'`, as
      `tests/model_calls.rs` does);
    - `an_environment_made_meanwhile_is_a_conflict_for_a_create_and_an_update_for_a_put`;
    - `a_save_whose_owner_changed_meanwhile_keeps_the_new_owner` (by `PUT` and
      by Git mode);
    - `two_edits_of_a_source_at_once_both_stay`;
    - `a_sync_that_finds_nothing_new_is_not_recorded`,
      `a_failed_sync_is_not_recorded`, `a_sync_is_one_record_with_counts`,
      `a_first_sync_records_its_apply`, `an_apply_is_recorded`,
      `an_entry_newly_missing_is_recorded_once`,
      `the_largest_apply_keeps_its_counts` (a source's and Git mode's);
    - `an_entrys_new_owner_is_recorded`;
    - `deleting_a_replaced_mcp_client_records_the_current_one` (one row,
      with a connection keeping the replaced client), and
      `an_mcp_client_deleted_while_it_is_replaced_is_recorded_as_the_new_one`
      (the replacement's transaction is open when the deletion starts);
    - `git_mode_turns_on_whole_or_not_at_all`;
    - `deleting_an_environment_records_its_keys_and_budgets` (with a
      suspended key, an expired one and an agent's; each key's `after` says
      `revoked: true`), and `a_key_or_budget_made_meanwhile_is_recorded_too`
      (a key, and a budget for a key, whose transactions are open when the
      deletion starts);
    - `deleting_an_entry_keeps_its_quarantine_records` (the cascade on
      `catalog_quarantines` no longer loses history);
    - `the_backfill_runs_once_across_replicas`, and
      `the_backfill_makes_old_months`;
    - `no_secret_reaches_an_admin_record` for provider keys, source tokens,
      registry credentials, MCP client secrets, agent credentials and Git
      mode's tokens.
  - Server: `a_commit_records_only_the_environments_it_changed` (and Git
    mode's source has no `catalog_source.*` row);
    `an_issuer_with_credentials_is_refused`; a proposal writes no row;
    `git_mode()` in `tests/git_mode.rs` also waits for
    `synced("environments", 1)`, so `git_mode.applied` can't land between
    the counts `call()` compares; `audit_coverage` with no `Audit::Pending`, and no
    `Writer::Pending` under 11.
  - e2e `audit`: a quarantine and its lifting name the admin, the entry and
    its revision, and `install_settings` has `audit_quarantine_backfilled`,
    which shows that `serve` runs the backfill.
- [x] **Step 2: Run** them. Expected: FAIL.
- [x] **Step 3: Implement** in this order, compiling after each: core and
  `change.rs`; providers and models; environments; sources, syncs and
  entries; Git mode; MCP clients, agent credentials and settings; the
  backfill; coverage.
- [x] **Step 4: Run** in WSL2: fmt, clippy, `cargo test --workspace` (the
  new parameters reach seven crates' tests), then e2e `catalogs`, `audit`,
  `mcp` and `a2a` once each. PASS.
- [x] **Step 5: Docs** as listed. Ask, then commit `feat(audit): admin
  changes to providers, models, environments and catalogs; quarantine
  history kept (D177)`.

**As built (2026-12-26):** by an Opus 5.6 agent, reviewed by three others
and a judge: 0 Critical, 1 Important and 9 Minor upheld, all fixed in one
round, which the judge approved. The Important one: Git mode without a token
no longer applied its commit again after a `PUT` of the same settings, so
`enable_git_mode` now always moves its source's `updated_at`, while
`update_source` writes nothing for an unchanged patch. The backfill is in a
file of its own, `audit/backfill.rs`. Differences from the text: URLs in
records lose user info, query and fragment; `owner_email` is beside `owner`;
`catalog_source.synced`'s "first" means no earlier sync was `ok`; control
characters in an environment's description and notice are recorded as spaces;
`account.disconnected` is in the coverage table for each route that can end
connections. An environment's largest state is about 16,370 of 16,384 bytes:
do the sum again before adding a field or raising a cap.

---

### Task 11: Sessions end at an absolute limit (M4; D353, D366)

**Text reviewed before building (2026-12-26):** three Opus reviewers and a
judge (`task-11-text-review-judge.md` in the ledger folder): 4 Important
and 13 Minor points upheld and applied below, 11 rejected in whole or in
part. The choices they settled are our calls and part of D366.

**Found in the code (2026-12-21, checked again 2026-12-26):**
- `SESSION_IDLE` in `sekisho-store/src/sessions.rs` is 30 days, and
  `rotate` moves `idle_expires_at` to `now + SESSION_IDLE` on every
  refresh, so a session used weekly never ends. MCP clients' sessions are
  rows in the same table (`create_session_for`, with `resource`), so one
  change covers them.
- The access token's `exp` is `now + access_lifetime` (`tokens()` in
  `sekisho-auth/src/tokens.rs`), and `expires_in` is the full lifetime
  whatever `exp` is. The CLI trusts `expires_in`: capping `exp` alone would
  give nearly every session's end up to 55 minutes of 401 `token_expired`
  instead of "your Sekisho session has ended".
- A delegated token takes its subject token's `exp`, and the exchanges ask
  `session_live` (`exchange.rs`). So capping the access token's `exp`, and
  checking the end in `begin_refresh` and `session_live`, bounds every
  token, `--as` included, except the gateway's own subject token (60 s) and
  the caller token (120 s), which can end that much later. Neither opens
  anything at Sekisho past the end.
- The hooks don't look at `exp` again once a stream runs: they ask only
  whether the session has ended, which today a refresh or the hourly purge
  writes. Without more, a stream would go on for up to an hour.
- **Dex's own limits stay unset.** `e2e/dex.yaml` sets only
  `reuseInterval: 30s`. Unset means no limit in Dex v2.46.1, which is "at
  least as long" (D353). A value would do harm: Dex counts
  `absoluteLifetime` from the last sign-in, and the daily check of key
  owners uses the same Dex token, so at 720 h everyone's keys, and the
  agent keys they made, would turn invalid and their connected accounts be
  deleted 30 days after their last sign-in.
- **Correction to the research note:** `plan-6-standards.md` says a refresh
  Dex refuses at its `absoluteLifetime` surfaces as 503. Dex answers 400
  `invalid_grant` "Refresh token expired.", and `token_error`
  (`sekisho-auth/src/dex.rs`) maps every 400 to `DexError::Refused`, which
  is `invalid_grant` to the client. Step 1 has a test against Dex.

**The rules:**
- **One end.** A session has one end, `absolute_expires_at`, set at sign-in
  and never moved. With the limit at most 30 days it is also the idle limit
  D353 names, so `idle_expires_at` goes. A comment beside the setting's
  maximum says that raising it above 30 days needs an idle end again. The
  owner confirmed one limit, with no shorter one for unused sessions
  (2026-12-26, D353).
- **Whole seconds.** The end is stored in whole seconds (rounded down), so
  `exp` can be exactly the end.
- **When it takes effect.** New requests stop at the end exactly, by `exp`.
  Streams and calls already running are cut within about a minute of it.
- **What it leaves alone.** `absolute_limit` removes no connected account
  and touches no key.
- **Order in `begin_refresh`** for the current token: another client;
  already ended; `absolute_expires_at <= now` (end it as `absolute_limit`,
  commit, `Expired`); live. A rotated-away token goes the way it does now,
  also past the end: refused within 10 s, else the session ends as
  `reused`, since that is theft. The first end written stays.
- **A refresh that crosses the end.** After Dex answers and before the key
  is read, if `absolute_expires_at <= now`, `refresh` ends the session
  through its lock (`absolute_limit`), commits, records `session_expired`
  and answers `invalid_grant`. It rotates nothing and doesn't store what Dex
  said about the person; the next sign-in does.
- **Records.** A refused refresh is recorded with `session_expired`, as
  now. A `session.ended` of `absolute_limit` has the actor `system`, the
  person as target, and `expired_at` (the end, RFC 3339) in `details`
  beside `session` and `client_id`; `idle_since` goes.
- **A session's last 5 minutes.** The CLI refreshes for every request then,
  since no token has more left. Accepted: it is slower, nothing fails, and
  it ends with "your Sekisho session has ended". No CLI code changes.

**Files:**
- Create: `crates/sekisho-store/migrations/0029_session_absolute_end.sql`,
  `crates/sekisho-server/src/api/sign_in_settings.rs`
- Modify:
  - `crates/sekisho-store/src/sessions.rs`: `create_session_for` sets the
    end; `rotate` moves none; `begin_refresh` and `session_live` read it;
    `RefreshCheck::Idle` becomes `RefreshCheck::Expired`;
    `end_expired_sessions` replaces `end_idle_sessions`;
    `purge_sign_in_records` no longer ends sessions and deletes those that
    ended more than 7 days ago, as before. `SESSION_IDLE`, still used to
    purge registered clients 30 days after their last use, is renamed
    `CLIENTS_KEPT`
  - `crates/sekisho-store/src/install.rs` (the setting),
    `crates/sekisho-store/src/audit/change.rs` (`SignInSettingsRecord`)
  - `crates/sekisho-core/src/audit.rs`: only a comment that `idle` stays in
    `REASONS` for older records; `absolute_limit` is there already
  - `crates/sekisho-auth/src/tokens.rs`: `tokens()` sets `exp` to the
    earlier of `now + access_lifetime` and `absolute_expires_at`, and
    `expires_in` to `exp - iat`; the refresh that crosses the end.
    `refresh_token_expires_in` is not sent, as before
  - `crates/sekisho-server/src/{app,main}.rs` (`start_session_ends`),
    `src/api/mod.rs`, `src/api/audited.rs` (`PUT /api/v1/sign-in-settings`
    in `AUDITED`; `setting.changed` leaves `ELSEWHERE`)
  - `crates/sekisho-testkit/src/audit.rs` (`"setting."` in `CHANGES`)
  - `e2e/dex.yaml`: a comment and no value: "`absoluteLifetime` and
    `validIfNotUsedFor` stay unset, which in Dex means no limit. Sekisho
    ends sessions itself, and the daily check of key owners uses the same
    Dex token."
- Test: the files Step 1 names, and
  `crates/sekisho-server/tests/audit_coverage.rs` (`11..=17` becomes
  `12..=17`)

**Interfaces:**
- Migration 0029, in one transaction (run once on `postgres:18` by the
  review):

  ```sql
  alter table sessions add column absolute_expires_at timestamptz;
  update sessions set absolute_expires_at =
    date_trunc('second', created_at + interval '7 days');
  alter table sessions alter column absolute_expires_at set not null,
    drop column idle_expires_at;
  create index sessions_open_end on sessions (absolute_expires_at)
    where ended_at is null;
  ```

  No default: an insert that forgets the end must fail. Sessions older than
  7 days are ended and recorded at the first tick after the new `serve`
  starts, whether or not anybody uses them. The access tokens they still
  have stop with them, since ended sessions are known for 65 minutes.
- `Store::end_expired_sessions(&self, now, ctx) -> Result<u64>`: open
  sessions with `absolute_expires_at <= now`, 500 a transaction, `for update
  skip locked`, ended as `absolute_limit`, one record each, `Sessions`
  announced in the same transaction. It locks session rows only, so the
  order (person, sessions, Dex token) stands.
- `start_session_ends(store: Store, every: Duration) -> JoinHandle<()>`
  (`app.rs`, started in `main.rs`): a task of its own, `SESSION_END_EVERY` =
  60 s, first tick at once, on every replica. A failure is logged and tried
  again at the next tick. Not in `start_sign_in_upkeep`: its loop waits for
  the daily check at Dex, which would delay the minute.
- `GET /api/v1/sign-in-settings` → 200 `{"session_lifetime_hours": 168}`,
  the default when never set. `PUT` takes and answers the same body, a whole
  number from 1 to 720. Outside that: 422 on `session_lifetime_hours`. A
  missing or unknown field, a fraction or a string: 400 (`ApiJson`,
  `deny_unknown_fields`). Both admin only: 403, or 401 without a credential.
- `Store::session_lifetime_hours(&self) -> Result<i64>` and
  `Store::set_session_lifetime_hours(&self, hours: i64, now, ctx) ->
  Result<()>` (`Validation` outside 1–720). Stored in `install_settings` as
  `session_lifetime_hours`, in decimal; no row is 168. A value that can't be
  read or is out of bounds is an error, so no session opens (fail closed).
- The setter takes `lock_settings`, reads the value before under it, and
  writes `record_change("setting.changed", Target { kind: "setting", id:
  None, name: "session_lifetime_hours" }, before, after)` in the same
  transaction, both states `{"session_lifetime_hours": n}`, `before` being
  168 when it was never set. The same value again: 200, nothing written or
  recorded (D378).
- `create_session_for` reads the setting on its own transaction's
  connection. No replica caches it. A change applies to new sessions only.

- [x] **Step 1: Write the failing tests:**
  - `sekisho-store/tests/sign_in_state.rs`:
    `a_session_isnt_live_from_its_end_on` (`session_live` and
    `begin_refresh` at one second before and at the end);
    `a_new_limit_applies_to_new_sessions_only` (also through a refresh of
    the old one); `sessions_get_an_end_at_the_upgrade`, made as
    `migration_0008_keeps_existing_providers` (`providers_models.rs`):
    0001–0028, rows (open for 8 days and refreshed an hour ago, open for 1
    day, open for 8 days with a `resource`, already ended), then
    `Store::migrate`; afterwards `end_expired_sessions` ends exactly the two
    old open ones.
  - `sekisho-store/tests/admin_changes.rs`:
    `a_new_session_limit_is_recorded` (first `before` 168; the same value
    and refused ones, 0 and 721, record nothing).
  - `sekisho-auth/tests/oauth.rs`: `refreshing_never_moves_the_absolute_end`
    (daily; refused on day 7; exactly one `session.ended` and one
    `token.refresh_refused` `session_expired`);
    `an_access_token_never_outlives_its_session` (a refresh 2 minutes before
    the end: `exp` is the end and `expires_in` is 120; a session's first
    token: `expires_in` is 3600); `a_refresh_that_crosses_the_end_is_refused`
    (`T::refresh_racing` runs `t.advance(...)` while Dex answers; one
    `session.ended`, no new token).
  - `sekisho-auth/tests/mcp_sign_in.rs`:
    `an_mcp_clients_session_has_the_same_end`.
  - `sekisho-auth/tests/exchange.rs`: a token exchanged 2 minutes before the
    end has that end as `exp`; a subject token signed with `signed()` and an
    `exp` past the end, as one from before the upgrade, is refused and
    recorded `session_ended`. `exchange_agent.rs`: the first of these for
    `--as`.
  - `sekisho-auth/tests/dex.rs`,
    `dex_refuses_a_refresh_past_its_absolute_lifetime`, with a variant of
    `dex_with` in `tests/common/mod.rs` that adds lines under
    `refreshTokens`: with `absoluteLifetime: 5s`, sign in, wait 6 s, refresh
    once: `DexError::Refused` whose text contains `expired`. Never refresh
    within the 5 s. This one is expected to pass at once: it guards the next
    Dex pin.
  - `sekisho-mcp/tests/exchange.rs`: the gateway's exchange is refused once
    the session's end has passed.
  - `sekisho-hooks/tests/extproc.rs`,
    `a_session_past_its_end_has_its_stream_cut`: open a stream, move
    `absolute_expires_at` back by SQL, call `end_expired_sessions`, expect
    `session_ended`.
  - `sekisho-server/tests/people.rs`,
    `sessions_past_their_end_are_ended_by_themselves`: `start_session_ends`
    at 50 ms ends one, with no refresh and no purge.
  - `sekisho-server/tests/api.rs`:
    `admins_read_and_replace_the_sign_in_settings` (default, 1 and 720
    taken, 0 and 721 are 422 naming the field, a fraction and an unknown
    field 400, 403 for a person on GET and PUT, 401 for nobody).
  - e2e `people`, `a_session_ends_at_its_limit`: move one session's
    `absolute_expires_at` to `date_trunc('second', now()) + interval '10 s'`
    with `psql`; a refresh gives `expires_in` of 10 or less, and that token
    works at the gateway; after the end the gateway answers 401; **without a
    refresh** the database has one `session.ended` `absolute_limit` within
    75 s; then a refresh is 400 `invalid_grant`. Don't assert the gateway's
    reason: it is `token_expired` or `session_ended`, depending on when the
    minute's tick falls.

  These tests change with the rule, not the rule for them:
  `sign_in_state.rs` (`refresh_tokens_rotate_and_are_stored_hashed`: the end
  is 7 days after sign-in and doesn't move; `sessions_end_after_30_idle_days`
  is replaced by the ones above; the purge test calls `end_expired_sessions`
  first), `account_events.rs` (the `idle` way becomes `absolute_limit`;
  `an_idle_session_is_recorded_before_it_is_purged` becomes the same test
  for sessions past their end, 600 rows and two callers at once;
  `ending_3000_sessions_at_once_records_each`'s insert), the insert in
  `sekisho-store/tests/people.rs`, `sekisho-server/tests/people.rs` (it ends
  an unused session through the purge: `end_expired_sessions` instead), and
  `sekisho-store/tests/oauth_clients.rs` (its refresh on day 20 moves to day
  5).
- [x] **Step 2: Run** them. Expected: FAIL, except the Dex test.
- [x] **Step 3: Implement.**
- [x] **Step 4: Run** the suites of `sekisho-store`, `-auth`, `-hooks`,
  `-mcp`, `-server` and `-testkit`, then e2e `people` once. PASS.
- [x] **Step 5: Docs:**
  - `docs/people-and-sign-in.md`: sessions end 7 days after sign-in by
    default, however much they are used, MCP clients' and `--as` too; how to
    change it. "A change applies to sessions opened after it. Shortening the
    limit ends no session: to end someone's now, disable or offboard them.
    The limit doesn't touch environment keys or connected accounts, so CI
    should use a key, not a signed-in session." Also the streams paragraph,
    the "works for an hour" line and the claims table (`exp`: "an hour
    later, or when the session ends, if sooner"). And: "Leave Dex's
    `expiry.refreshTokens.absoluteLifetime` and `validIfNotUsedFor` unset.
    Unset means no limit, and Sekisho ends sessions itself. If you must set
    `absoluteLifetime`, it is also how often everyone who owns an
    environment key has to sign in: when it runs out, the daily check ends
    their sessions, removes their connected accounts, and makes their keys,
    and the agent keys they made, invalid until they sign in again. Make it
    at least a day longer than the session lifetime."
  - `docs/running.md`: one sentence in the Dex row, linking to that;
    upgrading: stop every old replica **before `sekisho migrate`** (from
    then on one can't sign anybody in or refresh); people and coding tools
    whose sign-in is older than 7 days sign in again, each with one
    `session.ended` record; 7 days applies at the upgrade whatever is set
    later; keys and connected accounts aren't affected.
  - `docs/api.md`: the route.
  - `docs/audit.md`: `absolute_limit` among `session.ended`'s reasons and in
    "Why a session ended" ("its time was up; the record says when. Sekisho
    looks once a minute"); `idle` only as "found in records from before
    sessions had a limit"; `setting.changed` in "Providers, environments,
    catalogs and settings"; "a session that nobody used" in "Who did it"
    becomes "a session whose time is up".
  - `docs/cli.md`: "or 30 days without a refresh" (`sekisho token`) becomes
    "or its time is up: 7 days after signing in, unless your admin set
    another limit"; after a `logout` that couldn't reach Sekisho, the
    session lasts "until its time is up".
  - `docs/mcp.md`: a tool's own session ends "7 days after it signed in,
    however much it is used, unless an admin set another limit; the tool
    then signs in again". Streams of a session that ran out are cut within
    about a minute (here, and where the bridge's streams are described). Use
    with nobody at the keyboard belongs on an environment key.
  - `docs/gateway.md`, "While a request runs": the same minute.

  Ask, then commit `feat(auth): sessions end at an absolute limit, 7 days by
  default (M4, D353, D366)`.

**As built (2026-12-26, `6bd650f`):** by an Opus 5.6 agent, reviewed by
three others and a judge: 0 Critical, 0 Important, 7 Minor upheld, all fixed
in one round, which the judge approved. As planned, with these additions:
`purge_sign_in_records` lost its `AuditContext`, which it no longer uses;
five more tests, one of them that a session's end leaves environment keys
and connected accounts alone; `docs/README.md` and `docs/agents.md` changed
too. A stored limit that can't be read stops sign-ins and also the `PUT`
that would mend it, so mending one takes SQL; the API can't write such a
value. The e2e run before the fixes met a race in the gateway, not in this
task: a request that crosses a config change could mix the two configs
(design 9.7). It is fixed in the fork (`3d250d1b`), and this task's last e2e
run used a gateway built from it. The pinned image has the fix from
`1.8.1-3` (2026-12-27); before it, e2e `mcp` could fail now and then in
`a_gateway_on_an_old_config_gets_no_token_for_a_server_that_moved`.

---

### Task 12: The log level, retention and legal hold (D351, D354, D360)

**Text reviewed before building (2026-12-26):** three Opus reviewers and a
judge (`task-12-text-review-judge.md` in the ledger folder): 11 Important and
6 Minor points upheld and applied below. The choices they settled are our
calls, part of D351 and D354.

**Found in the code (2026-12-26):**
- `init_logs` (`crates/sekisho-server/src/main.rs:854-867`) logs at `info`
  through `Targets`, as the whole subscriber's filter (a per-layer one lost
  lines in the e2e stack). The e2e build also keeps
  `sekisho_hooks::context` at `debug`, which three e2e suites read.
- `rmcp`, on which Sekisho's own MCP server runs, logs whole requests and
  results at `debug`: prompts, tool arguments and answers.
- `model_call_ids` (one row per model call) is what makes a repeat count once.
  After an ID is taken, a report can still come for at most 24 hours
  (`FALLBACK_MAX`).
- `DETACH … CONCURRENTLY` can't run in a transaction, so not with its record.
  `DROP TABLE` of a partition can, and takes ACCESS EXCLUSIVE on the parent.

**Files:**
- Create: `crates/sekisho-server/src/log.rs`,
  `crates/sekisho-store/src/audit/retention.rs`,
  `crates/sekisho-server/src/api/audit_settings.rs`
- Modify: `crates/sekisho-server/src/lib.rs` (`pub mod log`),
  `crates/sekisho-server/src/main.rs` (`log::init` instead of `init_logs`;
  `serve` starts the two loops), `crates/sekisho-server/src/app.rs`
  (`start_log_level`, `start_retention`), `crates/sekisho-server/src/api/mod.rs`
  (three routes), `crates/sekisho-server/src/api/audited.rs` (the three `PUT`s
  in `AUDITED` with one event each; their three `Writer::Pending(12)` lines
  go; `audit.retention_applied` becomes `Writer::By("retention, every
  hour")`), `crates/sekisho-store/src/install.rs` (the settings; the doc
  comment of `SETTINGS_LOCK` names them), `crates/sekisho-store/src/lib.rs`
  (exports), `crates/sekisho-store/src/audit/mod.rs` (the module),
  `crates/sekisho-store/src/audit/change.rs` (three record types),
  `crates/sekisho-store/src/audit/partitions.rs` (`partition_month`, the
  inverse of `partition_name`; the module comment on how one is dropped)
- Test: `crates/sekisho-store/tests/retention.rs` (new),
  `crates/sekisho-server/tests/log.rs` (new),
  `crates/sekisho-store/tests/admin_changes.rs`,
  `crates/sekisho-store/tests/offboarding.rs`,
  `crates/sekisho-server/tests/api.rs`,
  `crates/sekisho-server/tests/audit_coverage.rs` (`12..=17` becomes
  `13..=17`)
- Docs: `docs/audit.md`, `docs/running.md`, `docs/budgets-and-spend.md`,
  `docs/people-and-sign-in.md`, `docs/api.md`, `docs/README.md`
- Not changed: `Cargo.toml`, `Cargo.lock`, migrations, `ChangeKind`,
  `AppState::new`, `docs/cli.md` (there is no `sekisho` command for these).

**Interfaces: the log level**
- `sekisho_store::LogLevel { Error, Warn, Info, Debug }` with `as_str` and
  `parse(&str) -> Option<Self>` (exactly `error`, `warn`, `info`, `debug`).
- `log::init(variable: Option<&str>) -> Result<LogHandle, ConfigError>`:
  the value of `SEKISHO_LOG`; unset or blank is `info`; anything else that
  isn't a level is `ConfigError::Invalid { name: "SEKISHO_LOG", reason: "use
  error, warn, info or debug" }`. `run_service` prints that error to standard
  error (no log exists yet) and exits with `FAILURE`. It holds for `serve`,
  `migrate`, `admin-link` and `gateway-agent`.
- `log::subscriber(level: LogLevel, writer) -> (impl Subscriber, LogHandle)`
  builds `registry().with(reload).with(fmt::layer().with_writer(writer))`,
  where `reload` wraps the `Targets`; `init` installs it on standard output.
- The `Targets` for a level: `sekisho` (a prefix, so every `sekisho_*` crate)
  and `audit` at the level; everything else at the level or `info`, whichever
  logs less; with the `e2e` feature also `sekisho_hooks::context::LOG_TARGET`
  at `debug`, always.
- `LogHandle::apply(&self, stored: Option<LogLevel>)` sets the stored level,
  or the variable's when there is none. It reloads only when the level
  differs from the one in use.
- `app::start_log_level(store, handle, every) -> JoinHandle<()>`: reads the
  stored level and applies it, at once and then `every`
  (`LOG_LEVEL_EVERY` = 10 s). A failed read keeps the level in use and is
  logged as an error. `serve` starts it right after `Store::connect`.
- `Store::log_level() -> Result<Option<LogLevel>>`,
  `Store::set_log_level(Option<LogLevel>, now, &AuditContext) -> Result<()>`:
  `install_settings` row `log_level`; `None` deletes the row. A stored value
  that isn't a level is an error (`bad_column`).

**Interfaces: retention and the hold**
- `Retention { security_days, usage_days, spend_days: i64 }`, one
  `install_settings` row `audit_retention` holding it as JSON. Without the row:
  365, 90, 400. Bounds: security 90–3,650, usage 30–730, spend 90–3,650. A
  stored value that can't be read or is out of bounds is an error. A comment
  at the 30 says that it must stay far above `FALLBACK_MAX` (24 h).
  `Store::audit_retention()`, `Store::set_audit_retention(&Retention, now,
  &AuditContext)`.
- `LegalHold { reason: String, since: OffsetDateTime }`, one row `legal_hold`
  as JSON: the hold is on while the row is there. A row that can't be read is
  an error. `Store::legal_hold() -> Result<Option<LegalHold>>`,
  `Store::set_legal_hold(reason: Option<&str>, now, &AuditContext) ->
  Result<Option<LegalHold>>`: `Some` turns it on with `since` = `now`, or,
  while it is on, changes the reason and keeps `since`; `None` turns it off.
- All three setters take `lock_settings`, compare, write and record in one
  transaction. The same value again writes and records nothing.
- `Store::database_time() -> Result<OffsetDateTime>`: `select
  clock_timestamp()`.
- `Store::apply_retention(&self, now: OffsetDateTime) ->
  Result<RetentionReport>`, with `RetentionReport { held: bool, dropped:
  Vec<String>, spend_rows: u64, ids: u64, busy: Vec<&'static str> }`. `now`
  is the database's time; tests choose it. In this order:
  1. Read the hold and the days. An error ends the run: nothing is deleted.
     With the hold on, return with `held`.
  2. For `audit_events` (security days), then `tool_calls`, then `model_calls`
     (usage days): list the attached partitions from `pg_inherits` and turn
     each name into its month (`partition_month`; a name it can't read ends
     the run with an error). A month is due when the first day of the next
     month, 00:00 UTC, is at or before `now - days`. For each due month,
     oldest first, one transaction:
     `set local lock_timeout = '1s'`; `lock_settings`; read the hold and the
     days again (hold on: roll back and return with `held`; no longer due:
     skip); check in `pg_class` and `pg_inherits` that it is still attached
     (another replica may have dropped it: skip); `drop table <partition>`;
     record `audit.retention_applied`; commit.
  3. `spend_daily`, one transaction with the same first three steps: `delete
     from spend_daily where day < $1`, `$1` being the UTC date of `now -
     spend_days`. Record it when a row went.
  4. `model_call_ids`, last, one statement: `delete from model_call_ids where
     occurred_at < $1 and not exists (select from install_settings where name
     = 'legal_hold')`, `$1` being the first day, 00:00 UTC, of the oldest
     `model_calls` partition attached now. None attached: delete nothing. Not
     recorded: an ID is no record, and its call's month was.
  A lock not had within the second (`55P03`) rolls that transaction back, adds
  the table to `busy` and goes on with the next table. Any other error ends
  the run.
- `app::start_retention(store, every) -> JoinHandle<()>`, `RETENTION_EVERY` =
  1 hour, in a task of its own, started by `serve` beside
  `start_partition_upkeep`. The first run comes one `every` after the start,
  so an admin who restored an old backup can turn the hold on first. Each run
  takes `database_time()`. It logs at `info` what it removed, at `warn` the
  tables that were in use, and an error as an error; the next hour tries
  again.
- `purge_sign_in_records` and `prune_a2a_ids` are unchanged and go on under a
  hold: used-up sessions, links, codes and IDs, whose events are in the audit.
- Offboarding never deletes audit, model-call or tool-call rows or daily
  totals (D351); names stay as copied.

**Interfaces: the API** (admins; 403 for others, 401 for nobody, on `GET` and
`PUT`). Each `PUT` replaces its own resource and answers what `GET` answers. An
unknown or missing field or a wrong type is 400; a value out of bounds is 422
naming the field.

| Route | Body |
|---|---|
| `/api/v1/log-level` | `{"log_level": "debug"}`, or `null` to go back to `SEKISHO_LOG`. The field must be there. `GET` answers the stored level, `null` when none is. Another word: 422 on `log_level` |
| `/api/v1/audit-retention` | `{"security_days": 365, "usage_days": 90, "spend_days": 400}`, all three required |
| `/api/v1/legal-hold` | `PUT` `{"on": true, "reason": "…"}` or `{"on": false}`. Answers `{"on", "reason", "since"}`, the last two `null` while it is off. `since` in a `PUT` is 400. 422 on `reason`: with `on: true` missing, blank, over 500 characters or with a control character (it is trimmed first); with `on: false` present |

**Records**, each with the target kind `setting` and a state before and after:

| Event | Target's name | State |
|---|---|---|
| `audit.log_level_changed` | `log_level` | `{log_level}`, `null` when none is stored |
| `audit.retention_changed` | `audit_retention` | the three days; `before` holds the defaults the first time |
| `audit.legal_hold_changed` | `legal_hold` | `{on, reason, since}`; when it is turned off, `before` has the reason it had |

`audit.retention_applied`: actor `system`, outcome `success`, target kind
`table` and the table's name; `details` is `{"month": "2025-01", "days": 90}`
for a partition and `{"before": "2024-02-26", "days": 400, "rows": 123}` for
`spend_daily`. A run that removed nothing records nothing.

- [x] **Step 1: Write the failing tests.**
  `crates/sekisho-store/tests/retention.rs` (partitions through
  `ensure_partition_for`, that of `now` too, since the record goes there; rows
  by SQL; `now` fixed in 2025, so today's partitions are always newer):
  - `each_class_keeps_its_own_days_to_the_second`: months 2024-02, 2024-03,
    2024-11, 2024-12, 2025-01, 2025-03 and 2025-04 in all three tables, the
    defaults.
    At 2025-03-31 23:59:59 UTC, `audit_events` loses 2024-02 only, the two
    others lose 2024-02, 2024-03 and 2024-11. At 2025-04-01 00:00:00,
    `audit_events` loses 2024-03 and the two others 2024-12. One record each,
    with its month and days. Lowering `usage_days` to 30 then takes 2025-01
    from the two usage tables and nothing from `audit_events`.
  - `daily_totals_go_by_their_day`: 400 days, at 2025-04-01 00:00:00:
    2024-02-25 goes, 2024-02-26 stays; the total of a day whose `model_calls`
    month is gone is still there; one record with `rows`.
  - `an_id_goes_only_after_its_call`: calls made with `record_model_call` in a
    month that goes and in one that stays. The first's ID is gone, the
    second's stays and recording it again answers `new: false` and charges
    nothing. While a reader keeps `model_calls` in use, the month and its IDs
    stay.
  - `a_legal_hold_stops_every_deletion`: due months, days and IDs all stay,
    `held` is true and nothing is recorded; turned off, the same ones go.
  - `a_hold_turned_on_during_a_run_stops_the_rest`: an open transaction that
    read `audit_events` makes the run wait there; `set_legal_hold` starts
    waiting behind it (seen in `pg_locks`); when both are done, `tool_calls`
    and `spend_daily` have lost nothing and `held` is true.
  - `a_table_in_use_is_left_for_the_next_run`: a reader of `tool_calls` keeps
    its months, `busy` names it, it has no record, the other tables' months
    go, and an insert into `tool_calls` sent meanwhile gets through. Once the
    reader ends, the next run drops and records them.
  - `two_runs_at_once_drop_and_record_once`: two `apply_retention` at the same
    time, one record per month; a third removes and records nothing.
  - `an_unreadable_setting_deletes_nothing`: a broken `audit_retention`, days
    out of bounds, and a broken `legal_hold`: an error each, and everything is
    still there.
  `crates/sekisho-store/tests/offboarding.rs`:
  - `offboarding_keeps_the_persons_records`, in the three tables and
    `spend_daily`. It passes at once: nothing deletes them.
  `crates/sekisho-store/tests/admin_changes.rs`:
  - `the_log_level_retention_and_hold_are_recorded`: the states above, the
    defaults in the first `before`, nothing for the same value, a new reason
    keeps `since`, turning the hold off keeps its reason in `before`.
  `crates/sekisho-server/tests/api.rs`:
  - `admins_read_and_replace_the_log_level`, `…_the_audit_retention` and
    `…_the_legal_hold`, like
    `admins_read_and_replace_the_sign_in_settings`: the defaults; both ends of
    each bound taken and one past each refused; `inof`, `off`, `trace`, the
    empty string and `sekisho=debug` refused; 400, 401, 403 and 422 as above;
    a level saved after another admin turned the hold on leaves it on.
  - `old_records_go_by_themselves`: `start_retention` every 50 ms drops a
    month of 2024; with an hour, that month is still there after 200 ms.
  `crates/sekisho-server/tests/log.rs`, one test in a process of its own for
  the subscriber (a scoped one loses events while other tests run) and one
  that starts the program:
  - `the_level_follows_the_variable_then_the_setting`: `log::subscriber` at
    `warn` into a buffer, installed once, `start_log_level` every 50 ms.
    `info` is hidden; after `set_log_level(debug)` a `debug` line of
    `sekisho_server` shows and one with the target `rmcp::service` doesn't,
    while its `info` line does; after a broken stored value the level stays;
    after `None` it is `warn` again.
  - `a_bad_log_level_stops_the_start`: `SEKISHO_LOG=inof sekisho migrate`
    fails before it needs a database, and standard error names
    `SEKISHO_LOG`.
- [x] **Step 2: Run** them. Expected: FAIL, except
  `offboarding_keeps_the_persons_records`.
- [x] **Step 3: Implement.**
- [x] **Step 4: Run** `cargo test -p sekisho-store -p sekisho-server`, clippy
  and fmt, then e2e `hosts` (it reads the hook's debug line) and `audit`, once
  each. PASS.
- [x] **Step 5: Docs,** written from the code as built:
  - `docs/audit.md`:
    - the opening: "**There is no command, API or page to read them yet.**
      Sekisho [deletes them when they are old
      enough](#how-long-records-are-kept)." The paragraph on append-only
      tables ends: "The only way a record leaves is with its whole month."
    - a new section "How long records are kept", before "What isn't
      recorded": a table (kind, tables, default, bounds, longest a record
      stays: 31 days more than set for the monthly tables, a day more for
      `spend_daily`); `GET` and `PUT /api/v1/audit-retention`; "Records leave
      a whole month (UTC) at a time, once the month's last record is old
      enough"; Sekisho looks every hour, first an hour after it starts; "A
      shorter setting acts at the next look, and what is deleted can't be
      brought back. To keep more, raise the setting or turn on the legal hold
      before the records are due"; PCI DSS and SOC 2 expect 12 months for
      security records; the end of an agent call (`agent.call_ended`) is kept
      as long as security records, so it outlives the call's own record; a
      long read of a table, such as a `pg_dump`, puts its deletion off to a
      later hour; a database backup keeps records past their time; "`serve`
      drops tables that `migrate` made, so both must use the same database
      role".
    - "Legal hold" under it: `GET` and `PUT /api/v1/legal-hold`, with the
      bodies. "While it is on, Sekisho deletes no audit record, model, MCP or
      agent call or daily total, for the whole install. Once the request has
      answered, nothing more goes. It doesn't bring back what is gone. It
      doesn't cover ended sessions and used links, which are removed after a
      week and whose events are in the audit, what an admin deletes, or the
      logs of Sekisho, Dex and agentgateway. The reason is kept in the audit:
      put no personal data in it."
    - the four events in the tables of events, and "Quarantines from before":
      "Those older than the retention of security records are deleted again
      with their month; the entry's `quarantine_history` keeps them."
    - the sentence on log lines: "Each refusal is also a line in the server's
      log at `info`, … At the levels `warn` and `error` those lines stop; the
      records don't."
  - `docs/running.md`: `SEKISHO_LOG` in the settings table ("`error`, `warn`,
    `info` or `debug`; default `info`. Also read by `migrate`, `admin-link`
    and `gateway-agent`. A level that an admin set wins over it on every
    `serve`"); "Logs" instead of "there is no setting for the level yet":
    what each level adds, `PUT /api/v1/log-level`, that every replica takes it
    within 10 seconds and `null` goes back to the variable, that it doesn't
    reach the gateway agent, and "`debug` is for Sekisho's own lines: the
    libraries it uses stay at `info`, since theirs can hold prompts and
    answers. No level logs a token, a prompt, a tool's arguments or an
    answer"; in the upgrade note, that this version starts to delete old
    records, with the link.
  - `docs/budgets-and-spend.md`: "Sekisho doesn't delete them" becomes "and
    Sekisho deletes them after 90 days or more"; daily totals after 400; both
    link to the new section. Budgets don't change.
  - `docs/people-and-sign-in.md`, Offboarding: "Their audit records, calls and
    daily totals stay, with their name, until they are [old
    enough](audit.md#how-long-records-are-kept)."
  - `docs/api.md`: the three routes. `docs/README.md`: the audit row, and in
    the list of what isn't proven end to end, "a log level set by an admin,
    the deletion of old records and the legal hold (each proven inside
    Sekisho only)".
  Ask, then commit `feat(audit): the log level as a setting, retention by
  class and a legal hold (D351, D354, D360)`.

**As built (2026-12-26, `9dbb650`):** by an Opus 5.6 agent, reviewed by
three others and a judge: 0 Critical, 1 Important (no test noticed if the
days weren't read again inside each deletion) and 9 Minor upheld, 2 rejected;
all fixed in one round, which the judge approved. As planned, with these
details: a `SEKISHO_LOG` that isn't UTF-8 stops the start; a partition whose
name gives no month ends the run before any month of that table goes; what a
run deleted is logged as each deletion commits, so a run that fails partway
still says it. A stored retention or hold that can't be read stops every
deletion and can't be replaced through the API either: mending one takes SQL.
A host whose clock is months behind has its new records deleted as old; the
judge rejected a guard, since it would add a margin that D351 doesn't have.

---

### Task 13: Reading and exporting audit (D360, D361, D375, D377, D381)

**Text reviewed before building (2026-12-26):** three Opus reviewers and a
judge (`task-13-text-review-judge.md` in the ledger folder): 14 Important and
13 Minor points upheld and applied below. The choices they settled are our
calls: D359 and D361 amended, D381 new.

**Found in the code (2026-12-26):**
- `recorded_at` is the time of the INSERT, not of the commit. A model call's
  row waits for its budgets' locks before it commits (`record_once`), so a row
  can become visible after rows recorded later: "older than 5 s" isn't enough.
- A row can be recorded a day after it happened (`FALLBACK_MAX`), and the
  copied quarantines months after.
- The pool (20) serves the API, the hooks and sign-in.
- `AuditEvent::collapses()` refuses every success, and the writer's `Key` has
  no filter.
- `model_calls.input_tokens` leaves out cached tokens, OpenTelemetry's
  `gen_ai.usage.input_tokens` includes them; costs are in micro-USD.
- `semconv::own` leaks one string per distinct name: give it only the fixed
  column names, never a client's.
- `axum::serve`'s graceful end waits for open bodies without a limit.
- The CLI's `Server` allows 30 s for a whole exchange and reads it into memory.

**Files:**
- Create: `crates/sekisho-store/migrations/0030_audit_by_target.sql`,
  `crates/sekisho-store/src/audit/query.rs`,
  `crates/sekisho-server/src/api/audit.rs` (parameters, scope, cursor, answer),
  `crates/sekisho-server/src/api/audit_export.rs` (NDJSON, CSV, the body),
  `crates/sekisho-cli/src/commands/audit.rs`
- Modify: `crates/sekisho-core/src/audit.rs` (`collapses`),
  `crates/sekisho-store/src/audit/mod.rs` (the module),
  `crates/sekisho-store/src/audit/writer.rs` (`Key`),
  `crates/sekisho-store/src/lib.rs` (exports, the reads' semaphore,
  `with_audit_delay`),
  `crates/sekisho-server/src/api/mod.rs` (three routes under `require_user`,
  `ApiError::InvalidCursor`, the module's comment: these answers use the field
  names of `semconv`), `crates/sekisho-server/src/api/audited.rs` (in
  `ELSEWHERE`, `audit.viewed` becomes `Writer::By("an admin's read of the
  audit")` and `audit.exported` `Writer::By("an export of the audit")`; the
  routes change nothing, so `AUDITED` doesn't list them),
  `crates/sekisho-server/src/app.rs` and `src/main.rs` (exports at a stop; the
  CLI's arguments), `crates/sekisho-cli/src/server.rs` (a download to a file),
  `crates/sekisho-cli/src/commands.rs`
- Test: `crates/sekisho-store/tests/audit_query.rs`,
  `crates/sekisho-server/tests/audit_api.rs`,
  `crates/sekisho-server/tests/audit_coverage.rs` (the pending range becomes
  `14..=17`), `crates/sekisho-cli/tests/audit.rs`, unit tests beside the cursor
  and CSV code, e2e `audit`
- Docs: Step 5's table

**No new crate:** CSV is a few lines of RFC 4180.

**Interfaces: the routes.** For signed-in people (`require_user`): an
environment key, an agent's key, a delegated token and an MCP endpoint's token
get its 401.

| Route | Answers |
|---|---|
| `GET /api/v1/audit/events` | `{"records": [...], "next_cursor": …}` from `audit_events` |
| `GET /api/v1/audit/calls` | the same from `model_calls` and `tool_calls` |
| `GET /api/v1/audit/calls/{request_id}` | `{"calls": [...], "events": [...]}` |

Parameters besides the filters:

| Parameter | Meaning |
|---|---|
| `order` | `occurred` (default): browsing, newest first by `(occurred_at, id)`. `recorded`: a pull, oldest first by `(recorded_at, id)` |
| `from`, `to` | RFC 3339 with an offset; `from` included, `to` not. They bound `occurred_at` in a browse, `recorded_at` in a pull and an export |
| `limit` | 1–1,000, default 100 |
| `cursor` | The `next_cursor` of the page before |
| `format` | `ndjson` or `csv`: an export. It wins over `Accept`, where `application/x-ndjson` and `text/csv` ask for the same; any other `Accept` is JSON |

- **A browse** covers the last 24 h: with only `to`, the 24 h before it; with
  only `from`, until now. The window is fixed on the first page and kept in
  the cursor. It isn't widened by a `key` or `request_id` filter. `next_cursor`
  is null at the end (read `limit + 1` rows to know).
- **A pull** needs `from` or a cursor. `to` with it is 400. It serves rows
  below the watermark, and always answers a cursor: on an empty page the one
  it was given, or on the first page one at `from`.
- **`/calls` without `kind`** reads both tables with the same bounds and
  `limit + 1`, and merges them by the order's time and `id`.

**Interfaces: filters.** Exact and case-sensitive unless it says otherwise; all
given must match. `—` is 400 for that kind.

| Filter | Events | MCP and agent calls | Model calls |
|---|---|---|---|
| `actor`, `on_behalf_of` (a UUID) | yes | yes | yes |
| `environment`: a UUID is its ID, anything else its name as recorded | yes | yes | yes |
| `credential`: the ID of the credential used | `credential_id` | `credential_id` | `key_id`; a UUID (a session or a token) is 400, since model calls don't record it |
| `request_id` | yes | yes | yes |
| `coding_tool`: a `ToolName`, such as `claude-code` | yes | yes | yes |
| `event`: a name of `EVENTS`, or a prefix of one that ends in `.` (`key.`) | yes | — | — |
| `reason`: one of `REASONS` | yes | — | — |
| `key`: the environment key a change is about, `details->>'key_id'` | yes | — | — |
| `outcome`: `success`, `failure`, `unknown` | yes | yes | — |
| `target`: `<kind>:<id>`, split at the first colon. `mcp_server:<id>` is 9.11's "server" | yes | yes | — |
| `tool`: the MCP tool called | — | `kind=mcp` only | — |
| `model` | — | — | yes |
| `kind`: `model`, `mcp`, `agent` | — | chooses the table | chooses the table |

Without `kind`, `/calls` takes only the filters every kind has; for another
the 400 says which `kind` to add.

**Interfaces: errors**, by Task 12's rule:
- 400 `bad_request`, naming the parameter: one the route doesn't know, one
  given twice, empty, over 256 bytes or with a control character, one that
  doesn't go with the kind, order or format, a required one that is missing,
  and one of the wrong type (a time, UUID, whole number or `<kind>:<id>` that
  isn't one; `target=person:` needs a UUID).
- 422 `validation`, naming the field: a `limit` out of bounds; an unknown
  `order`, `format`, `kind`, `event`, `reason`, `outcome` or `coding_tool`;
  `to` not after `from`; an export over 31 days or whose `to` isn't yet 5 s
  past.
- 400 `invalid_cursor`: malformed, or of another route, order or filter, or
  with a `from` or `to` that isn't the cursor's own.

**Interfaces: the cursor.** Base64url without padding of the JSON `{v: 1,
route, order, at, id, from, to, filter}`. `at`, `from` and `to` are whole
microseconds since 1970 (`to` is null in a pull). `filter` is the hex SHA-256
of the filters as given, sorted by name, one `name=value` a line; `limit`,
`cursor`, `from` and `to` aren't in it. So a client may send only its filters
and the cursor. A pull starts at `(from, nil UUID)`. It isn't signed: it only
says where to go on, and the caller's scope is applied to every request.

**Interfaces: the watermark.** A statement of its own, run before the page's
query and on the same connection, outside a transaction:

```sql
with clock as materialized (select clock_timestamp() as now),
writers as (
  select coalesce(a.xact_start, '-infinity') as since
  from pg_locks l left join pg_stat_activity a on a.pid = l.pid
  where l.locktype = 'relation' and l.granted and l.mode = 'RowExclusiveLock'
    and l.database = (select oid from pg_database where datname = current_database())
    and l.relation in ('audit_events'::regclass, 'tool_calls'::regclass, 'model_calls'::regclass))
select least(clock.now - $1, (select min(since) from writers)) from clock
```

- A pull serves `recorded_at < watermark`. `$1` is 5 s: a margin for clock
  steps. `Store::with_audit_delay` sets it for tests, like
  `with_own_addresses`; it is no setting.
- Why it holds: a writer has that lock until its rows are visible, its
  transaction began before anything it recorded, and a writer that comes after
  the statement records later than it.
- When it gives `-infinity` it is asked once more, since the two views aren't
  read at one instant.
- It fails closed. A writer whose start can't be read (another role's, a
  prepared transaction) gives `-infinity`: an empty page, nothing skipped, and
  a `warn` once a minute at most. Readers, other tables' writers, `pg_dump`
  and other databases never hold it back. No privilege is needed.

**Interfaces: exports.** `/events` or `/calls` with a format.
- `from` and `to` are required, at most 31 days (31 × 24 h) apart. `order`,
  `cursor` or `limit` with an export is 400. The order is the pull's. So is an
  export over HTTP/1.0, where a cut one can't be told from a whole one.
- If the watermark hasn't passed `to`: 422 when `to` isn't 5 s past, else 503
  `unavailable`, "records from before `to` are still being written; try
  again". So exports that adjoin have no gap and no overlap.
- **Reading:** keyset pages of 1,000, the pull's query. Every audit read (page,
  request, export) takes a permit of `Store.audit_reads`, a quarter of the pool
  and at least 1, like `charges`, for as long as its query runs, also when the
  caller has gone: PostgreSQL goes on with the query. No connection,
  transaction or permit is held while waiting for the client. A month that
  retention deletes meanwhile is left out.
- **Sending:** a task reads, hashes and gives chunks to the body through a
  channel of one. After the last row it waits until the last chunk was taken,
  then sends an explicit end. **The body yields an error if the channel closes
  without that end,** so a cut export never looks whole.
- **Between pages** the caller is looked up again: a session that ended, a
  person disabled, or an export read as an admin by someone no longer one, ends
  it.
- **It ends early,** in an error, with `ended`: `client_gone`; `stalled` (the
  client took nothing for 30 s); `stopped` (`state.stopped()`); `not_allowed`;
  `error` (the database; also a log line).
- **The record:** one `audit.exported`, also for a person's own export, through
  the writer from a drop guard in the task. `success` when whole, else
  `failure`. `details`: `route`, `kind`, `format`, `filter` (as given, `from`
  and `to` too), `rows`, `bytes`, `sha256` (hex, of the bytes handed to the
  connection; a cut one may count a last chunk that didn't arrive),
  `complete`, and `ended` when not complete. No `audit.viewed`.
- **At a stop** `main.rs` waits, at most 1 s, for the export tasks to end
  before it flushes the audit, so their records are kept, and flushes again
  once the listeners have ended, if the budget has time left; and the admin
  listener's graceful end is given up when the drain's budget is over, so a
  client that reads nothing can't hold the stop.
- `Content-Disposition: attachment; filename="sekisho-audit-events.csv"` (or
  `-calls`, `.ndjson`). No records: 200, no NDJSON lines or the CSV header
  alone, `rows` 0.

**Interfaces: fields.** The answer and both exports hold the same names and
values.
- Each column of the table under `semconv::field_name(column)`; on calls also
  `sekisho.kind` (`model`, `mcp`, `agent`). `sekisho.schema_version` is
  `SCHEMA_VERSION`, as the names are made now; raising it later must say what
  becomes of older rows.
- `gen_ai.usage.input_tokens` is input plus cache reads plus cache writes (a
  missing count is 0 in the sum); the two cache counts keep their own fields.
- `sekisho.cost.<part>_usd` is `MicroUsd::to_usd_string`, a string: 1,234,567
  is `"1.234567"`. Never a float.
- Times are RFC 3339 UTC with six decimals; `definition_sha256` lowercase hex;
  an address without its mask.
- JSON leaves out nulls. A CSV cell is empty for null, and compact JSON for
  `before`, `after`, `details` and `labels`.
- CSV: UTF-8 without a BOM, CRLF, quoted by RFC 4180, a header with every
  column of the route in a fixed order, the same whatever the `kind` or
  whoever asks.
- **Formula guard:** a cell that starts with `=`, `+`, `-`, `@`, tab, CR or LF
  gets a leading `'`, unless it is only an optional `-` and digits
  (`jsonrpc_code`, and `error_type`, which is text). NDJSON is never changed.
- An export holds what the record holds, names and addresses included.

**Interfaces: who reads what.**
- **An admin** reads everything.
- **Anyone else** reads rows where they are the actor or the `on_behalf_of`,
  and events that target them (`person`, D375, D377). The condition is added on
  the server to every query, whatever the cursor or filter says. `actor`,
  `on_behalf_of` and `target=person:` take only their own ID; any other,
  a person's, an agent's or nobody's, is the same 403 (`ApiError::Denied`),
  which the middleware records (`access.refused`, `forbidden`): don't record
  it twice.
- **Where they are only the target,** `client_address`, `user_agent`,
  `credential_kind`, `credential_id`, `tool_name`, `tool_version`,
  `tool_session`, `request_id` and `trace_id` are left out (D376), in the
  answer and both exports. The filters `credential`, `request_id` and
  `coding_tool`, and the request route, then match only rows where they are the
  actor or the `on_behalf_of`: a match would confirm what is left out.
- Managing an agent doesn't show its records.
- **`audit.viewed`:** each admin's read answered 200, an empty one too, writes
  one through the writer, unless its filter has the admin's own ID as `actor`,
  `on_behalf_of` or `target`. `calls/{request_id}` always does. `details`:
  `route`, `kind`, `order` and `filter` (as given, with `from` and `to`, without
  `cursor` and `limit`; a page asked for by its cursor without `from` has the
  cursor's times), or `route` and `request_id`. No target: people aren't
  told (D381).
- **It collapses** (D359 amended): the one success that does.
  `collapses()` allows it, and `Key` gets `details`, the record's text, for
  `audit.viewed` alone. So the pages of one filter within 60 s are one row with
  a `count`, and another filter another row.

**Interfaces: `calls/{request_id}`.** `calls`: rows of both tables whose
`request_id` or `parent_request_id` (D373) it is; `events`: those with that
`request_id`; each oldest first, at most 1,000, each under the caller's scope,
found through the request indexes of all partitions. With nothing the caller
may read: 404, the same for an ID that doesn't exist.

**Interfaces: migration `0030`,** on the partitioned table, so on every
partition:

```sql
create index audit_events_target on audit_events (target_id, occurred_at, id)
  where target_id is not null;
create index audit_events_changed_key on audit_events ((details->>'key_id'), occurred_at, id)
  where details->>'key_id' is not null;
```

An `=` implies both predicates, so the queries don't repeat them (tried with
generic plans); the key filter must be written `details->>'key_id' = $1`.

**Interfaces: the CLI.** `sekisho audit export events|calls --from <time>
--to <time> [--format ndjson|csv] -o <file>`, all but `--format` (`ndjson`)
required. No browsing: that is the web UI's (plan 7).
- `Server` gets a download that streams to a file: 30 s to connect and 30 s
  without a byte, no limit on the whole time or size. An error answer is read
  as today.
- It writes a temporary file beside `-o` (0600 on Unix) and renames it only
  after a clean end. A cut export exits 1, leaves no file, and doesn't touch
  one that was there.
- It prints the file's path, its bytes and its SHA-256, computed from what it
  wrote, on stdout.

- [x] **Step 1: Write the failing tests.** Every "is left out" or "isn't
  there" first finds the row as an admin.

  Core and store (`audit_query.rs`):
  - `only_a_view_collapses_on_success`: `audit.viewed` does, no other success;
    in the store, with a short `collapse_window`, two reads in it are one row
    with `count` 2, a third after it another; another filter, another row;
  - `paging_never_skips_or_repeats`: 60 rows in pages of 7, both orders:
    groups of equal times, times 1 µs apart, IDs not in the order of the times,
    both sides of a month's end; rows inserted between pages never repeat one,
    and the pull has them later;
  - `calls_merge_both_tables`: equal and interleaved times, a page's end
    between the tables, each `kind` alone;
  - `a_late_row_is_pulled`: `occurred_at` 25 h old, and one two months old;
  - `a_row_that_commits_late_is_not_skipped`: an open transaction with an
    inserted row; a later row commits; the pull gives neither; after the commit
    it gives both, once. Also with the row held in `record_once` on a budget's
    lock;
  - `only_writers_of_the_audit_hold_a_pull_back`: an open transaction that read
    the audit and wrote another table doesn't; another role's writer, read by a
    role that isn't a superuser, gives an empty page and the same cursor;
  - `the_delay_holds_new_rows_back`: with 5 s the row isn't served and the
    cursor doesn't pass it; with zero it is;
  - `a_deleted_month_is_left_out`: a range over it answers the rest;
  - `a_new_month_has_both_indexes`;
  - `the_key_filter_finds_a_keys_whole_history`: created, rotated,
    suspended, resumed and revoked, for a person's and an agent's key; not a refused call made
    with it.

  Server (`audit_api.rs`), with the delay at zero:
  - `each_filter_selects_and_only_where_it_exists`: each row of the table above
    against a row that matches and one that doesn't, and each `—` as 400;
  - `bad_parameters_are_refused`: each case of the errors list; exactly 31 days
    is 200 and a second more 422;
  - `a_cursor_belongs_to_its_query`: another filter, order, route, `from`, or a
    broken one: 400 `invalid_cursor`; without `from` and with another `limit`:
    200; the default window doesn't move between pages;
  - `an_empty_pull_gives_its_cursor_back`, on the first page too;
  - `only_signed_in_people_read`: 401 on the three routes for no token, a
    person's key, an agent's key, an MCP endpoint's token, a delegated token;
  - `a_person_sees_only_their_records`: `actor`, `on_behalf_of` and
    `target=person:` of another person, an agent and nobody are the same 403,
    recorded once as `access.refused`; their own ID, in upper case too, is 200;
    another's `credential`, `key`, `environment` give none of their rows; an
    admin's cursor for the same filter gives only the person's own rows;
    `calls/{request_id}` of another and of nobody are the same 404; both
    exports the same; an admin whose mark is removed is a person at the next
    request; the calls their agent made for them are there, those of an agent
    they only manage aren't;
  - `a_person_sees_what_an_admin_did`: `session.ended`,
    `account.disconnected`, a key suspended and revoked, a group joined and
    left: with the admin's name, without the nine fields, in the answer and
    both exports; another member of the group sees none; whole for an admin;
  - `a_hidden_field_cannot_be_guessed`: `credential`, `request_id`,
    `coding_tool` and the request route with the admin's values don't find that
    row;
  - `an_admin_read_is_recorded`: unfiltered, by person, by environment, empty,
    and by request: one each, with `details` and no target; the next page none
    more; the admin's own ID none; two admins two;
  - `a_request_has_its_calls_and_events`: a model call; an MCP call and the
    agent call it made; a refused request, with events only;
  - `fields_are_opentelemetrys`: one golden record per table and format: input
    100, reads 20, writes 5 are 125, and 100 without cache counts; the cost, the
    hash, the address and the times as above; the CSV header; no name twice;
  - `csv_cells_are_guarded`: `user_agent`, `mcp_tool` and a client's name
    starting with each of the seven; `-32601` in `jsonrpc_code` and
    `error_type` unchanged; `-1+1` guarded; a comma, a quote and a line break
    read back whole; the NDJSON unchanged;
  - `the_export_hash_matches_the_bytes`, in both formats and over more than one
    page: one record, `complete`, with rows and bytes; no `audit.viewed`; no
    records: the header alone;
  - `a_cut_export_never_looks_whole`: the client goes away; the database fails
    after the first page; a stop; the session ends; the client stalls (a short
    limit): the reader gets an error where there still is one, and each leaves
    one `audit.exported` with `complete: false` and its `ended`;
  - `stalled_exports_leave_the_pool_free`: more of them than connections, and
    `/api/v1/me` still answers;
  - `the_longest_filter_fits_its_record`: no `details_dropped`.

  CLI (`audit.rs`, against the real server): both formats, the file's SHA-256
  is the record's; a download that takes longer than the idle limit in all, but
  never stops for that long, is whole (a short limit in the test); a cut one exits 1, leaves no file, and leaves
  an older file as it was; signed out exits 4.

  E2e `audit`, one test, `the_audit_is_read_and_exported`, through the admin
  listener and the CLI only: Ada makes a key, one model call and one MCP call
  with it; an admin revokes it; a refused call. The admin reads `events?key=`
  (created, revoked), `calls?actor=<Ada>` (both), and `calls/{request_id}`
  with the ID the gateway answered. Ada reads the same, the revocation without
  the nine fields, and gets 403 for `actor=<the admin>`. The admin pulls to the
  end; Ada makes a second key; the next pulls (at most 15 s) give that record
  once and nothing seen before. The CLI exports both formats: `complete`, the
  same SHA-256. Nothing read holds the key's secret, a session token or the
  provider's key. The suite's older tests keep reading the database.
- [x] **Step 2: Run** them. Expected: FAIL.
- [x] **Step 3: Implement**, store first, then the routes, the export, the
  CLI.
- [x] **Step 4: Run** `cargo test --workspace`, clippy and fmt, and e2e
  `audit` once, in WSL2. PASS.
- [x] **Step 5: Docs.**

  | Where | What |
  |---|---|
  | `docs/audit.md`, the top | "There is no command, API or page to read them yet" goes; link the new section |
  | `docs/audit.md`, new "Reading and exporting" | The routes, filters, orders and cursor; who reads what, the fields left out, that a request naming anyone else is 403, and that people aren't told when an admin reads their records; `audit.viewed`, `audit.exported` and their `details` |
  | the same, "Into a SIEM" | A loop with `order=recorded`: keep the cursor only once the page is stored, drop repeats by `sekisho.id`. Records come 5 s late, refusals and `audit.viewed` up to a minute, a call whose answer was cut up to a day. A long transaction that writes to the audit delays a pull but loses nothing. Each poll leaves an `audit.viewed` a minute, which the next one returns. **It runs as a signed-in admin (`sekisho token`) and stops when that session ends, after 7 days by default**, or when the person is no admin any more: the answers would then hold only their own records, with no error |
  | the same, "Keeping records longer" | One export per route and month, a day or more after its end and before retention deletes it, or the legal hold; months are by when a record was written |
  | the same, "Checking a file" | `sha256sum` against `event=audit.exported`. It proves the file is what Sekisho sent; saving a CSV from a spreadsheet changes it. A `serve` that is killed during an export leaves no record of it |
  | the same, fields | Each column's exported name, `schema_version`, input with the cache, costs in USD; import a CSV as text, the leading `'` isn't in the record, NDJSON is exact; an export holds names and addresses, so keep it accordingly |
  | the same, OCSF 1.10 | A guide of about ten rows by event prefix (`auth.` Authentication 3002, `session.` Authorize Session 3003, `account.`, `local_account.`, `user.`, grants and access User Management 3007, other admin changes Entity Management 3004, calls and refusals API Activity 6003) and five fields (time, actor, source address, status, message). Not an OCSF export |
  | `docs/audit.md`, "An event that isn't a refusal is never merged", "Identical refusals are one record" | `audit.viewed` is the exception, by filter |
  | `docs/audit.md`, "A long read of the table" | An export reads in short pages and doesn't put a deletion off |
  | `docs/budgets-and-spend.md`, the model-call records | They can be read; the exported input count includes the cache |
  | `docs/api.md` | The routes under who may call what, `invalid_cursor`, their field names as the exception to snake_case, paging |
  | `docs/cli.md` | `sekisho audit export` |
  | `docs/people-and-sign-in.md` | What a person can read about themselves |
  | `docs/agents.md` | Managing an agent doesn't show its records |
  | `docs/mcp.md` | Its paragraph on the call records links to reading them |
  | `docs/README.md`, `README.md` | "no way to read them yet" goes; what e2e now proves; release 3's row says audit is *pushed* to a SIEM |
  | Comments | `crates/sekisho-e2e/tests/audit.rs` and `audit_rows` in its `lib.rs`: "Nothing reads them through the API yet" |

  When roles are documented (plan 8), say that `serve` must own the audit
  tables, because it creates the partitions.
- [x] **Step 6: Commit.** Ask, unless the owner's word is in the ledger, then
  commit `feat(audit): read, page and export audit records (D360, D361,
  D381)`.

**As built (2026-12-27, `f4abd01`):** by an Opus 5.6 agent, reviewed by three
others and a judge: 0 Critical, 3 Important (a client that hung up freed its
place among the audit reads while its query went on; a cut export over
HTTP/1.0 looked whole; the docs' SIEM loop went on, with fewer records, when
its person was no admin any more) and 23 Minor upheld, 2 rejected; fixed in one
round, which the judge approved. As planned, with these details: the gateway
answers no request ID, so the e2e test takes it from the calls; no "changed"
event exists for a key; a cursor brings its own order. Deleting the unfinished
file on Ctrl-C has no test and wasn't tried by hand. May wait: a time limit on
one audit read, and a longer idle limit in the CLI (the judge's file).

---

### Task 13b: The auditor role and audit keys (D382, D383)

**Added 2026-12-27** from the approved design,
`.private/superpowers/specs/2026-12-27-auditor-role-and-audit-keys-design.md`;
read it first. It lands before Task 14, so that Task 17 proves it. Tasks 14
and 16 now take migrations 0032 and 0033 (Task 16: 0037 since 2027-01-02).

**Text reviewed before building (2026-12-27):** three Opus reviewers and a
judge (`task-13b-text-review-judge.md` in the ledger folder): 0 Critical, 1
Important and 12 Minor points upheld and applied below.

**Found in the code (2026-12-27, `268885d`):**
- The audit's three routes are in the `me` router, behind `require_user`, and
  their handlers take `Extension<Caller>`. `AuditContext`'s extractor
  (`api/mod.rs:407`) needs a `Caller` too: without one it answers 500.
- `caller.admin` decides four things in `api/audit.rs`: the reader, the 403
  for another person's ID, whether `audit.viewed` is written, and what
  `still_stands` asks again between the pages of an export.
- `Actor` has no way to name a credential that is nobody's. Only
  `audit_events` needs the new kinds: an audit key makes no call.
- A `sekaudit_…` token is neither a `sek_` key nor shaped like a JWT, so the
  hooks refuse it already (`Refusal::Malformed`, 401). Nothing changes there;
  a test holds it.
- `tests/audit_coverage.rs` reads the router's source: a new merged router,
  each changing route and each event must be named.
- An agent can't sign in to the API, and its keys and delegated tokens are
  refused on the audit's routes. So an agent already in a group that is later
  named in `SEKISHO_AUDITOR_GROUPS` gains nothing; the 422 is there so that
  nobody expects otherwise.

**Files:**
- Create: `crates/sekisho-core/src/audit_keys.rs`,
  `crates/sekisho-store/migrations/0031_auditors_and_audit_keys.sql`,
  `crates/sekisho-store/src/audit_keys.rs`,
  `crates/sekisho-server/src/api/audit_keys.rs`
- Modify: `crates/sekisho-core/src/{lib,access,keys,audit}.rs`;
  `crates/sekisho-store/src/{lib,users,offboarding}.rs` and
  `src/audit/{change,query,writer}.rs` (the last two: comments);
  `crates/sekisho-server/src/{auth,config,app,main}.rs`
  and `src/api/{mod,audited,audit,audit_export,users,local_accounts,me,groups}.rs`;
  `crates/sekisho-testkit/src/audit.rs` (`audit_key.` joins `CHANGES`)
- Test: `crates/sekisho-store/tests/{audit_keys,people,offboarding,admin_changes}.rs`
  (the last calls `update_user` and lists a person's fields),
  `crates/sekisho-server/tests/{audit_keys,audit_api,audit_coverage,people}.rs`
  and `tests/common/mod.rs` (the reader of the router's source moves here from
  `audit_coverage.rs`), `crates/sekisho-cli/tests/common/mod.rs` (its
  `Settings`), unit tests beside the code, e2e `audit`
- Docs: Step 7's table

**No new crate.**

**Interfaces: core.**

```rust
// access.rs: never while disabled, like `is_admin`
pub fn is_auditor(marked: bool, access: &Access, auditor_groups: &[String]) -> bool;

// audit_keys.rs
pub const AUDIT_KEY_LIFE: Duration = Duration::days(90);
pub const AUDIT_KEY_MAX_LIFE: Duration = Duration::days(365);
pub struct AuditKeyId(/* 12 characters, as an EnvKeyId */);
pub struct GeneratedAuditKey { pub id: AuditKeyId, pub token: String, pub secret_sha256: [u8; 32] }
pub fn generate_audit_key() -> GeneratedAuditKey;
pub fn parse_audit_token(token: &str) -> Option<(AuditKeyId, String)>;
```

- The token is `sekaudit_` + a 12-character ID + `_` + 32 random bytes in
  base64url (43 characters). `keys.rs` and this file share the code that makes
  and parses the two; `hash_secret` and `verify_secret` serve both.
  `GeneratedAuditKey`'s `Debug` hides the token.
- `ActorKind::AuditKey` and `CredentialKind::AuditKey`, both `"audit_key"`.
  `Actor::audit_key(name)` has no ID.
- `EVENTS` gains `user.auditor_granted`, `user.auditor_revoked`,
  `audit_key.created`, `audit_key.revoked`. `REASONS` stays as it is.

**Interfaces: migration `0031`.**
- `users.auditor boolean NOT NULL DEFAULT false`; `users_agent_is_no_person`
  is made again with `NOT auditor` among what an agent must be.
- `audit_keys (id text primary key, name text not null, secret_sha256 bytea
  not null check (octet_length(secret_sha256) = 32), created_by uuid not null
  references users, created_at timestamptz not null default now(), expires_at
  timestamptz not null, revoked_at timestamptz)`. The name isn't unique, and
  nothing deletes a row: records name its ID.
- `audit_events_actor_kind_check` and `audit_events_credential_kind_check`
  are made again with `'audit_key'` added, dropped and added in one `ALTER
  TABLE`: PostgreSQL carries both to every partition and then reads each only
  once to check them. Every replica is stopped meanwhile, as `docs/running.md`
  asks; it adds only that this upgrade takes longer the more audit records
  there are.

**Interfaces: store.**

```rust
pub struct AuditKey { pub id: AuditKeyId, pub name: String, pub created_by: Uuid,
    pub created_at: OffsetDateTime, pub expires_at: OffsetDateTime,
    pub revoked_at: Option<OffsetDateTime> }
impl AuditKey { pub fn state(&self, now: OffsetDateTime) -> KeyState; }
    // Revoked before Expired before Active; never another

// impl Store
pub async fn create_audit_key(&self, name: &str, created_by: &Uuid,
    expires_at: Option<OffsetDateTime>, ctx: &AuditContext) -> Result<(AuditKey, String)>;
pub async fn list_audit_keys(&self) -> Result<Vec<AuditKey>>;   // newest first
pub async fn find_audit_key(&self, id: &AuditKeyId) -> Result<Option<(AuditKey, [u8; 32])>>;
pub async fn revoke_audit_key(&self, id: &AuditKeyId, ctx: &AuditContext) -> Result<()>;

pub struct UserChange { pub admin: Option<bool>, pub auditor: Option<bool>, pub disabled: Option<bool> }
pub async fn update_user(&self, id: &Uuid, change: UserChange, now: OffsetDateTime,
    ctx: &AuditContext) -> Result<()>;   // replaces its two Option<bool>
```

- `create_audit_key` checks the name with `check_label`, as `env_keys` does.
  `expires_at`: 422 "must be in the future", or "an audit key lasts at most
  365 days"; none is now + `AUDIT_KEY_LIFE`. It locks its maker's row `FOR
  SHARE` and refuses a disabled one: `StoreError::Conflict`, "a disabled person
  can't make an audit key" (409; it is reached only when they are disabled
  while they ask). So offboarding, which locks that row `FOR UPDATE`, either
  lists the key or stops it.
- Revoking again changes nothing and records nothing. `NotFound` for an ID
  that isn't there. None of this calls `notify`: nothing caches these keys.
- The records' target is `audit_key:<id>` with the key's name; `details` holds
  `key_id`, so that the filter `key` finds them, and `expires_at`. They commit
  with the change (D358).
- `User` and `PersonRecord` gain `auditor`. A state still fits its 16,384
  bytes: `GROUPS_MAX_BYTES` stays, and the test with the largest groups holds
  it. `user.auditor_granted` and `user.auditor_revoked` target the person,
  with the states before and after, only when the mark changes, and without
  the admin mark's `via`: only the users API sets this one. The mark for an
  agent is a 422 on `auditor`, by `agent_cannot`.
- `Offboarded.audit_keys_made: Vec<AuditKey>`: the leaver's keys that are
  neither revoked nor expired, read in the same transaction, by name then ID.
  They are left alone. `user.offboarded`'s `details` gains the count,
  `audit_keys_made`.

**Interfaces: server.**

```rust
// auth.rs
pub struct Caller { /* as now */ pub auditor: bool }   // the mark or a group
#[derive(Clone)]
pub enum AuditCaller { Person(Box<Caller>), Key(AuditKey) }
impl AuditCaller {
    pub fn reads_everything(&self) -> bool;   // an admin, an auditor, any key
    pub fn id(&self) -> Option<Uuid>;         // the person's; none for a key
}
pub async fn require_audit_reader(State(state): State<AppState>, req: Request, next: Next) -> Response;
pub(crate) async fn still_stands(state: &AppState, caller: &AuditCaller) -> Result<bool, StoreError>;
```

- `require_audit_reader` guards a router `audits` with the audit's three
  routes, taken out of `me`. A bearer that `parse_audit_token` reads is judged
  as an audit key alone; any other goes to `caller()`, as `require_user` does.
  It puts an `AuditCaller` in the request, and for a person the `Caller` too.
- An audit key is found in the database at every request. Unknown, or known
  with a wrong secret: 401 "unknown key", reason `unknown_key`, actor
  anonymous, the ID recorded only when the key exists. Revoked: `revoked`;
  past its end: `expired`; both with the key as the actor.
- Anywhere else on the API an audit key is a token that doesn't verify, so
  `caller()` answers 401 and records `auth.refused` with `invalid_token`,
  anonymous. `bad_token` adds the key's ID if there is such a key, as it does
  for an environment key, so that a leaked one that is tried out can be found
  and revoked. That is one read of the database, only for a token
  `parse_audit_token` reads; if it fails, the ID is left out and the answer is
  the same 401. The message says where each kind of key works. `/internal` and
  the gateway (`malformed_credential`) name no key.
- `still_stands`: a person as now, except that who read everything must still
  read everything, as an admin or an auditor, whichever it was; a key must
  still be active. An export asks before each page of 1,000.
- `AuditContext`'s extractor takes the actor and the credential from an
  `AuditCaller::Key` when there is no `Caller`.
- `audit.viewed`: a key's every read; an auditor's as an admin's, not when the
  filter names only themselves. The collapsing key holds the credential, so
  two audit keys with one name never share a record.
- The 403 says "only admins and auditors read other people's records: …".
- `SEKISHO_AUDITOR_GROUPS`: parsed and refused at the start exactly as
  `SEKISHO_ADMIN_GROUPS`; `Settings.auditor_groups`, `AppState::auditor_groups()`.
- Adding an agent to an auditor group is 422 on `user`: "an agent can't be in
  an auditor group".

| Route (an admin's) | Body and answer |
|---|---|
| `POST /api/v1/audit-keys` | `{"name", "expires_at"?}`, unknown fields refused. 201: the key below and `token`, this once |
| `GET /api/v1/audit-keys` | Every key: `id`, `name`, `state` (`active`, `expired`, `revoked`), `created_by`, `created_by_email`, `created_at`, `expires_at`, `revoked_at` |
| `POST /api/v1/audit-keys/{id}/revoke` | 204, again too; 404 for one that isn't there |
| `PATCH /api/v1/users/{id}` | also takes `auditor`. An admin may change their own: it takes nothing from them |
| `POST /api/v1/users/{id}/offboard` | `audit_keys_made`: `[{"id", "name", "expires_at"}]` |

`GET /api/v1/me` gains `auditor` (the mark or a group). The users API gains
`auditor` (the mark) and `auditor_by_group`. An admin who is neither has
`false` in both and reads everything all the same.

- [x] **Step 1: Core, test first.** Unit tests: `an_auditor_by_mark_or_group`
  (the cases of `is_admin`'s test, disabled ones included);
  `an_audit_token_round_trips`; `neither_kind_of_key_parses_as_the_other`;
  `a_malformed_audit_token_is_none` (the cases of `parse_token`'s test);
  `an_audit_key_never_prints_its_secret` (`{:?}` of `GeneratedAuditKey`).
  They fail, then `cargo test -p sekisho-core` passes.
- [x] **Step 2: The migration and the store, test first.**
  - `an_audit_key_is_kept_hashed_and_expires`: no column holds the secret; no
    `expires_at` gives 90 days; now + 365 days is taken, 366 days and a past
    time are 422 on `expires_at`.
  - `two_audit_keys_may_share_a_name`; `revoking_an_audit_key_is_recorded_once`.
  - `a_disabled_admin_makes_no_audit_key`, and
    `offboarding_and_a_new_audit_key_never_miss_each_other`: with the leaver's
    row locked by an open offboarding, a creation waits, then is refused; the
    other way round, the key is in `audit_keys_made`.
  - `offboarding_lists_the_audit_keys_made`: the active ones only, not another
    admin's, still active afterwards, and the count in `user.offboarded`.
  - `an_agent_is_never_an_auditor`: 422 from `update_user`, and the CHECK
    refuses a direct `UPDATE`.
  - `the_auditor_mark_is_recorded`: granted and revoked, before and after, one
    record each, none when nothing changes; `admin`, `auditor` and `disabled`
    in one call leave three.
  - `an_audit_key_can_be_an_actor_in_every_partition`: a database migrated
    only to 0030 (as `tests/people.rs` does for 0004), with a partition and a
    record in it, then to 0031: a record with the new kinds goes into that
    partition and into one made afterwards, and an unknown kind into neither.
  Run `cargo test -p sekisho-store`: PASS.
- [x] **Step 3: The role in the server, test first** (`tests/people.rs`,
  `tests/audit_api.rs`).
  - `an_auditor_reads_everything`, by the mark and by a group: `/events`,
    `/calls`, `/calls/{request_id}` and an export hold others' records, the
    actor's address included; a filter on another person's ID is 200;
    `audit.viewed` and `audit.exported` name the auditor. A filter on their
    own ID leaves no `audit.viewed`.
  - `an_auditor_changes_and_reads_nothing_else`: every route of the `admin`
    router, taken from the source of `api/mod.rs` with its path parameters
    filled in, answers an auditor 403. The reader learns to say which router a
    route is in and to read `get`; `audit_coverage` keeps what changes
    something. The test fails if it finds 70 methods or fewer there (79 at
    `268885d`). Elsewhere an auditor is an ordinary person: another person's
    agent and its keys are 404, and `GET /api/v1/grants/pending` leaves out a
    request that waits for someone else.
  - `only_an_admin_makes_an_auditor`: an auditor's `PATCH` on themselves and on
    another is 403; an admin sets and removes even their own.
  - `losing_the_role_ends_it`: after the mark goes, the next read holds only
    their own records, and an export under way is cut and recorded as
    `not_allowed`. The same for a group; and an admin who is also an auditor
    keeps the export when only the admin mark goes.
  - `me` and the users API show the fields above; an agent into an auditor
    group is 422; `SEKISHO_AUDITOR_GROUPS` refuses what
    `SEKISHO_ADMIN_GROUPS` does, naming itself (beside its unit tests in
    `src/config.rs`).
- [x] **Step 4: Audit keys in the server, test first** (`tests/audit_keys.rs`).
  - `an_audit_key_reads_everything`: the three routes and both export formats,
    everyone's records, with the actor kind, name and credential above and no
    actor ID. The same read with two keys of one name leaves two
    `audit.viewed`.
  - `an_audit_key_opens_nothing_else`: **every** route of `api/mod.rs`, by the
    same reader, each method, `get` included: 401, and the routes that let the
    key in are exactly the audit's three. A route added later is in the test
    by itself. One of the refusals is read back: `invalid_token`, anonymous,
    the key's ID; with an ID that doesn't exist, no credential.
  - `an_admin_lists_and_revokes_audit_keys`: newest first, each `state`, the
    maker's email, no secret; revoking again is 204, an ID that isn't there
    404; a field the route doesn't know is 400, a bad name 422.
  - `only_admins_manage_audit_keys`: a person, an auditor, an environment key
    and an audit key get 403, 403, 401, 401.
  - `a_refused_audit_key_is_recorded`: an unknown ID, a wrong secret, revoked
    and expired: the status, the reason, the actor and the credential above.
  - `a_revoked_audit_key_ends_its_export`, and the same for one that expires
    during it: the body ends in an error, `audit.exported` says `not_allowed`.
  - `replacing_a_key_misses_nothing`: a pull with key A, its cursor taken on by
    key B while records are written, A revoked: every record once.
  - `an_audit_key_outlives_its_maker`: offboarded, `audit_keys_made` names the
    key and it still reads.
  - `the_token_is_shown_once`: only the creation's answer has it; no record, no
    list and no captured log line has the token or its secret.
- [x] **Step 5: The bookkeeping tests.** `api/audited.rs`: the two new changing
  routes with their events, and `user.auditor_granted` and
  `user.auditor_revoked` on `PATCH /api/v1/users/{id}`; `merged` in
  `audit_coverage.rs` gains `"audits"`. `cargo test -p sekisho-server`: PASS.
- [x] **Step 6: The e2e tests** (`crates/sekisho-e2e/tests/audit.rs`), which
  run in Step 8.
  - `an_audit_key_reads_the_audit_and_the_gateway_refuses_it`: made by the
    admin, it pulls a record of a model call another person made; as a bearer
    on a model route, the MCP endpoint and an A2A route it gets 401, each with
    an `auth.refused`; revoked, its next pull is 401.
  - `an_auditor_exports_the_audit`: an admin marks a person, whose `sekisho
    audit export` holds another person's records.
- [x] **Step 7: Docs**, from the code as built:

  | Page | What |
  |---|---|
  | `docs/audit.md`, "Who reads what" | Admins, auditors and audit keys read everything; `audit.viewed` for each |
  | the same, the start of "Reading and exporting"; "Exports"; "What a record holds"; "Changes" | An audit key works there too, not only a session token. An export is also cut when an auditor stops being one, or the key ends. An audit key can be the actor, with a name and no ID, and the credential. Whom an `audit_key.…` record is about |
  | the same, new "Audit keys" after it | Making, listing, revoking and replacing one; how long it lasts; that it works nowhere else, and that a refusal on another API route names it (one at the gateway doesn't); that it outlives its maker and what to do when they leave; a pattern for secret scanners, `sekaudit_[a-z2-7]{12}_[A-Za-z0-9_-]{43}` |
  | the same, "Into a SIEM" | The loop below, with an audit key. Its notes that change: one for `calls` runs in a directory of its own; a 401 and a 400 stop it, everything else is printed and tried again; a new key is put in the file before the old one is revoked. The key's `expires_at` belongs in a calendar: nothing warns before it. The warning about a person who loses the role stays, for programs that run as one |
  | the same, the tables | The four events; for OCSF, `audit_key.…` is Entity Management (3004), and a key as the actor has no `actor.user.uid`; "an admin" becomes "an admin, an auditor or an audit key" for `audit.viewed`, its collapsing and `audit.exported` |
  | `docs/people-and-sign-in.md` | "People": the mark, which an admin may remove from themselves, unlike the admin mark; "You": `auditor`; "Groups": `SEKISHO_AUDITOR_GROUPS` and agents; "Offboarding": `audit_keys_made` |
  | `docs/api.md` | Who may call what: auditors, and audit keys on three routes, so not every call needs a session token; the IDs that aren't UUIDs; the 401 and 403 rows; the new routes and fields |
  | `docs/running.md` | `SEKISHO_AUDITOR_GROUPS`; that the upgrade reads all of `audit_events` once, so it takes longer the more there is |
  | `docs/agents.md` | An agent and the auditor groups; who reads an agent's records |
  | `docs/cli.md` | Who `sekisho audit export` exports everything for |
  | `README.md`, `docs/README.md` | The role and the keys where audit is described; what e2e now proves |
  | Comments | Those that say only an admin's reads are recorded, or that only admins read everything |

  The loop for "Into a SIEM". The key reads everyone's records for months, so
  it is in no command's arguments, which others on the machine can see. A
  person's token is refused at the start, since it could answer with fewer
  records and no error. curl's own exit counts besides the status: a page cut
  short also says 200. Run it once by hand against the e2e stack, with a good
  key and then a revoked one.

  ```bash
  umask 077
  server=https://sekisho.example.com
  key_file=/etc/sekisho/audit-key
  next=$(cat cursor 2>/dev/null || echo "from=2026-12-27T00:00:00Z")
  while true; do
    key=$(cat "$key_file") || exit 1
    case $key in
      sekaudit_*) ;;
      *) echo "$key_file holds no audit key" >&2; exit 1 ;;
    esac
    # On curl's input: others on this machine can see its arguments.
    status=$(printf 'Authorization: Bearer %s\n' "$key" |
      curl -sS -m 300 -H @- -o page.json -w '%{http_code}' \
        "$server/api/v1/audit/events?order=recorded&limit=1000&$next") || status=000
    case $status in
      200) ;;
      401) echo "the audit key is revoked, expired or wrong" >&2; exit 1 ;;
      400) cat page.json >&2; exit 1 ;;
      *) echo "HTTP $status; trying again in a minute" >&2; sleep 60; continue ;;
    esac
    # Send them on here. Keep the cursor only once they are stored.
    jq -c '.records[]' page.json >> events.ndjson || exit 1
    cursor=$(jq -er .next_cursor page.json) || exit 1
    next="cursor=$cursor"
    echo "$next" > cursor.new && mv cursor.new cursor || exit 1
    [ "$(jq '.records | length' page.json)" -gt 0 ] || sleep 60
  done
  ```

- [x] **Step 8: Review, then commit.** Three reviewers and a judge (the rule at
  the top). After their fixes, in WSL2 on the final code: the workspace, fmt
  and clippy, and the e2e suites `audit` and `people` (offboarding and the
  users API change) once each on a fresh stack. Ask, then commit this task's
  files as `feat(audit): an auditor role and audit keys (D382, D383)`.

---

**As built (2026-12-27, `ba89829`):** by an Opus 5.6 agent, reviewed by
three reviewers and a judge (0 Critical, 0 Important, 3 Minor, fixed; the judge
approved the fixes). WSL2 on the final code: fmt and clippy (every feature)
clean, workspace 2153 passed; e2e audit 8/8, people 15/15, on gateway 1.8.1-3.
The SIEM loop in `docs/audit.md` was run by hand against the real stack: a good
key pulled every record once, a revoked key and a person's token were refused.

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
  `fd20:ce::254` (Google), `fd00:ec2::23` (AWS EKS Pod Identity),
  `fd00:c1::a9fe:a9fe` (Oracle), `fd00:a9fe:a9fe::1` (Akamai) and
  `fd00:42::42` (Scaleway), each from the vendor's own page.
- **Private:** 192.0.0.0/24, 198.18.0.0/15, 240.0.0.0/4 but its last
  address (Google Cloud allows all three as private subnets), fec0::/10,
  and 64:ff9b:1::/48, unless a cloud metadata or link-local IPv4 address is
  at one of the places RFC 6052 has for a /48, /56, /64 or /96 prefix
  (bytes 6, 7, 9, 10; 7, 9-11; 9-12; 12-15), whatever byte 8 is: then
  Never. Changed by the code review (2026-12-28): the last 32 bits alone
  refused every host behind a /48 or /56 prefix and let the metadata
  address through behind a /64 one.
- **The class of the IPv4 address inside:** 64:ff9b::/96, 2002::/16, and
  ::/96 after `::` and `::1`.
- Unchanged: everything else, the documentation ranges among it.

Only `classify` unwraps an address. `as_ipv4_if_mapped` stays as it is: the
connection goes to the address the lookup gave, which on an IPv6-only
network is the NAT64 one.

**Files:** `crates/sekisho-store/src/address.rs`. **Docs:**
`docs/running.md` (the paragraph on what Sekisho reaches),
`docs/providers-and-models.md`, `docs/catalogs.md`, `docs/mcp.md`,
`docs/environments-and-keys.md`: the ranges, once in `docs/running.md` and
linked from the others; that after an upgrade a host in a range that is now
private needs `allow_private_network`.

- [x] **Step 1: Write the failing test:** rows in `addresses_are_classified`
  (the module's own; its row for `fec0::1` becomes Private) for
  the first and last address of each range and the neighbours outside it;
  a public, a private, a loopback and a metadata IPv4 inside `64:ff9b::`,
  `2002:` and `::`; `resolve_checked` answers `64:ff9b::cb00:710a`
  unchanged. Run: FAIL.
- [x] **Step 2: Implement; docs.** `cargo test -p` for `sekisho-store`,
  `-outbound`, `-mcp` and `-server` pass. Review, ask, then commit
  `fix(address): judge more private, relay and metadata ranges (D362)`.

**As built (2026-12-28, `1b2a8e9`):** by an Opus 5.6 agent, reviewed by three
others and a judge (1 Important, 10 Minor, fixed). The code review changed the
64:ff9b:1::/48 rule and added three metadata addresses (above). Windows:
`sekisho-store`, `-outbound`, `-mcp` and `-server` 860 passed. Follow-up, not
part of it: an MCP server marked `Unsupported` at its daily check, by a failed
DNS lookup too, is asked again only after a day. Done 2026-12-31 (F1, the
owner's times): it is asked again after 1, 5 and then every 30 minutes, as when
the answer is unknown. An entry whose `sign_in` was set after such a
  refusal has its host and address checked at the same times, and comes back
  once they pass (F1b, 2026-12-31). Every entry that settles its sign-in now
  has its host and address checked daily (F1c, 2027-01-01); for those a failed
  lookup changes nothing.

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

- [x] **Step 3: Write the failing tests.** Time is always passed in; no test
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
- [ ] **Step 4: Run** them. Expected: FAIL. (Not on record: the first
  builder was stopped before it reported. Breaking the finished code, one
  behaviour at a time, showed that the tests fail instead.)
- [x] **Step 5: Implement.** Then on Windows: `cargo test -p` for
  `sekisho-core`, `-store`, `-testkit` and `-server`, `cargo test -p
  sekisho-e2e --no-run`, fmt, clippy. PASS.
- [x] **Step 6: Docs.**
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
- [x] **Step 7: Review** by three reviewers and a judge; ask, then commit
  `feat(alerts): signed webhooks with an outbox, retries and rotation (D362,
  D363)`. (`291a1c0`, 2026-12-28.)
- [x] **Step 8: On GitHub,** once the owner has pushed: the push's run
  passes, then once `gh workflow run ci.yml -f suites="alerts"`. A failure is
  investigated and fixed in a commit of its own. Then the as-built note.

**As built (2026-12-28, `291a1c0`):** by two Opus 5.6 agents, the second
checking and finishing the first's work, reviewed by three others and a judge
(1 Important, 11 Minor, fixed). The judge's corrections are in the text above.
Also: `format` may be left out and is then `standard`; at a send, private
addresses are judged by `Outbound::open` alone. Windows: `sekisho-core`,
`-store`, `-testkit` and `-server` 1001 passed. GitHub, on `272bdf4` (with
D388 merged): the push's run `52314878548` passed, about 2,230 tests; `alerts`
2 of 2 in run `52316201544`. Never tried: a delivery over `https://`, and any
real chat tool.

---

### Task 15: Alerts for budgets, quarantine and lost audit records (D362, D363, D177)

**Left by Task 14:** the `alerts` e2e tests delete their endpoints at the
end. Once alerts are sent, later suites on that stack would queue to them.

**Files:**
- Modify: `crates/sekisho-store/src/model_calls.rs` (crossings become
  outbox rows and `alerts_sent` rows in the charge's transaction),
  `crates/sekisho-store/src/budgets.rs` (`thresholds` read and set),
  `crates/sekisho-server/src/api/budgets.rs` (`thresholds` in the budget's
  body; validation), the quarantine store functions (outbox rows in their
  transaction), `crates/sekisho-store/src/audit/writer.rs` (on counted
  losses, one `audit.write_failed` alert per 10 minutes),
  `crates/sekisho-server/src/alerts/mod.rs` (the line for each type),
  `crates/sekisho-core/src/audit.rs` and
  `crates/sekisho-server/src/api/audited.rs` (two new events)
- Test: `crates/sekisho-store/tests/alerts.rs`, e2e `alerts`
- Docs: `docs/alerts.md` (each alert, its `data` fields and severity),
  `docs/budgets-and-spend.md` (thresholds; an alert per budget, window and
  threshold once; per-person budgets name the person only for endpoints
  that opt in), `docs/catalogs.md` (quarantine alerts), `docs/audit.md`
  (the two events), `docs/api.md` (`thresholds`, and `alerts` in a budget's
  status)

**Interfaces:**
- Event types: `budget.threshold_crossed` (`info` under 80 %, `warning`
  from 80 %), `budget.exhausted` (100 %, `critical`),
  `catalog.entry_quarantined`, `catalog.entry_quarantine_lifted`
  (`warning`), `audit.write_failed` (`critical`, the count lost),
  `webhook.test`. `data` carries IDs and names already in the records
  (budget, window, threshold, spent and limit in micro-USD and as USD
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

- [ ] **Step 1: Write the failing tests:**
  `a_crossing_sends_one_alert_across_replicas`;
  `a_rolled_back_charge_sends_nothing`; `a_jump_past_two_thresholds_
  sends_both`; `a_new_window_alerts_again`; `thresholds_are_validated`;
  `a_quarantine_and_its_lifting_alert`; `a_per_person_budget_names_the_
  person_only_when_opted_in` (in each format); `lost_records_alert_at_most_
  every_10_minutes`; `a_crossing_is_recorded_and_shown_without_an_endpoint`.
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the tests on Windows. PASS.
- [ ] **Step 5: Docs** as listed; `docs/alerts.md` no longer says that only
  the test event is sent. Review, ask, then commit `feat(alerts): budget,
  quarantine and lost-record alerts, sent once`.
- [ ] **Step 6: On GitHub,** after the push's run: `alerts` and `spend`,
  once. Then the as-built note.

---

### Task 16: Traces in TimescaleDB (D349, D355, D356, D369)

**Left by Task 4:** agentgateway's outbound call spans carry path and query
too: strip the query before a span is stored.

**Left by Task 1:** the image's init scripts already create the extension,
so the test that `serve` refuses to start without it must `drop extension
timescaledb` first (or use a database where it never existed); don't rely
on `store_with_timescaledb()` alone for that case.

**Left by Task 2:** join MCP traces by the public request span (or its
trace ID): inner spans carry no `sekisho.request_id` and are named after
the MCP method. Don't depend on `ExtProc` or end-of-request `RateLimit`
child spans (exported for about 1 request in 6 in one run). The exporter sends
uncompressed protobuf in batches of about 5 s: accept both gzip and
uncompressed, and wait for the batch before joining. Requests that match
no route also produce an `unknown` span: ignore them. `backendAuth.key`
arrives as `authorization: Bearer <key>` on gRPC and HTTP.

**Files:**
- Create: `crates/sekisho-store/migrations/0037_trace_spans.sql` (or the next free number),
  `crates/sekisho-store/src/traces.rs`,
  `crates/sekisho-server/src/otlp/{mod,grpc,http}.rs`,
  `crates/sekisho-gateway/src/render/tracing.rs`,
  `crates/sekisho-proto/proto/opentelemetry/proto/{collector/trace/v1/trace_service,trace/v1/trace,common/v1/common,resource/v1/resource}.proto`
  (vendored from `opentelemetry-proto` v1.12.0, with its licence note)
- Modify: `crates/sekisho-proto/build.rs`, `crates/sekisho-server/src/config.rs`
  (`SEKISHO_TRACES` = `off` (default) or `timescaledb`;
  `SEKISHO_TRACES_SECRET` or a generated one like the services secret),
  `crates/sekisho-server/src/app.rs` (the receiver on the hooks' gRPC
  listener and the services listener; the trace retention as the last
  step of `apply_retention`), `crates/sekisho-gateway/src/render/mod.rs`
  (`frontendPolicies.tracing` when traces are on, in the form Task 2
  proved), `Cargo.toml` (tonic's `gzip` feature; `pin-versions.sh`),
  `e2e/docker-compose.yml` (the Sekisho database on
  `timescale/timescaledb:<v>-pg18-oss` by digest, preloaded, telemetry
  off, an init script creating the extension; `SEKISHO_TRACES=timescaledb`)
- Test: `crates/sekisho-store/tests/traces.rs` (on
  `store_with_timescaledb`), `crates/sekisho-server/tests/otlp.rs`, e2e
  `traces` (new)
- Docs: `docs/running.md` (turning traces on: the operator installs
  TimescaleDB, Apache-2.0 edition features only, preloads it, sets
  `timescaledb.telemetry_level=off` and runs `CREATE EXTENSION`; the
  Timescale License's restriction on offering it as a service and why
  Sekisho uses none of those features; managed PostgreSQL offers that
  lack it; traces are optional and everything else works without them),
  `docs/audit.md` (traces are detail, sampled and best-effort; the
  records are the system of record; joining by request ID), `docs/api.md`

**Interfaces:**
- Migration `0037`: `trace_spans (start_time timestamptz, trace_id
  bytea, span_id bytea, parent_span_id bytea NULL, request_id text NULL,
  name text, kind smallint, end_time, status_code smallint, attributes
  jsonb CHECK (pg_column_size(attributes) <= 16384), received_at, primary
  key (start_time, trace_id, span_id))`, index `(request_id,
  start_time)`. A plain table: no extension is needed to migrate.
- At start with `SEKISHO_TRACES=timescaledb`, `serve` checks
  `pg_extension` for `timescaledb` (else refuses to start: "traces need
  TimescaleDB installed and preloaded; see docs/running.md") and runs
  `select create_hypertable('trace_spans', by_range('start_time',
  interval '1 day'), if_not_exists => true, migrate_data => true)`.
  Retention: `drop_chunks('trace_spans', older_than => <the run's now> -
  <traces_days>)`, only with traces on, in a transaction of its own like
  Task 12's others: 1 s `lock_timeout`, `lock_settings`, the hold and the
  days read under it, and one `audit.retention_applied` (target
  `trace_spans`, `details` `{before, days, chunks}`) when a chunk went.
- `traces_days` joins `/api/v1/audit-retention` and its record: default 30,
  1–90, and at most `usage_days` (422 on `traces_days`, also when only
  `usage_days` was lowered). A stored value from before has none, which
  reads as 30.
- Receiver: OTLP/gRPC `TraceService/Export` on `SEKISHO_HOOKS_GRPC_LISTEN`
  (`:9081`) and OTLP/HTTP `POST /v1/traces` on `SEKISHO_SERVICES_LISTEN`
  (`:9082`), protobuf, gzip, 8 MiB after decompression; JSON answered
  415; a missing or wrong bearer 401 (recorded as `auth.refused`, collapsed).
  Only spans with `sekisho.request_id` or the request span's name are
  kept; attributes from an allow-list (OTel HTTP, GenAI and MCP names;
  never `gen_ai.input.messages`, `gen_ai.output.messages`,
  `gen_ai.tool.call.arguments` or a header); duplicates ignored (`on
  conflict do nothing`); partial success reported as OTLP says. With
  traces off, both answer 404.
- Render: `frontendPolicies.tracing` with the receiver as host,
  `randomSampling: true`, `parentNotSampled: true`, the
  `sekisho.request_id` attribute and `backendAuth` with the secret.
- `GET /api/v1/audit/calls/{request_id}/trace` returns the request's
  spans to whoever may read one of its calls or events on Task 13's
  `calls/{request_id}`, found as the actor or `on_behalf_of` unless they are
  an admin or an auditor (D382). 404 otherwise, the same for an ID that
  doesn't exist and when traces are off. The route is in the `me` router,
  behind `require_user`, not in `audits`: an audit key reads Task 13's three
  routes only and gets 401 (D383). An admin's or an auditor's read writes
  `audit.viewed` like that route's. Test: a stranger's request and nobody's
  are the same 404; an admin's and an auditor's reads are recorded; an audit
  key gets 401.

- [ ] **Step 1: Write the failing tests:** store: the hypertable is made
  once, also on two replicas at once; `drop_chunks` honours retention and
  legal hold; `serve` refuses to start with traces on and no extension.
  Receiver: a gzip protobuf export is stored; a prompt in
  `gen_ai.input.messages` is dropped; a duplicate is ignored; 8 MiB + 1 is
  refused; JSON is 415; a wrong bearer is 401 and recorded. e2e `traces`:
  a model call's trace is joined to its `model_calls` row by request ID.
- [ ] **Step 2: Run** them in WSL2. Expected: FAIL.
- [ ] **Step 3: Implement**; run `validate.sh` on the rendered config.
- [ ] **Step 4: Run** `cargo test --workspace` and e2e `traces` once.
  PASS.
- [ ] **Step 5: Docs** as listed. Ask, then commit `feat(traces): an
  OTLP receiver keeping request spans in TimescaleDB (D349, D356, D369)`.

---

### Task 17: Acceptance

- [ ] **Step 1: The design's tests for 9.11 and 9.6 as they stand
  after this plan,** each an e2e test in `audit`, `alerts`, `traces`,
  `people` (one run, fresh stack, WSL2):
  - a model call, an MCP tool call (with a server's 401 inside a 200), an
    agent call by route and by tool, a refused request of each kind and a
    step-up beyond a cap each leave the record 9.11 describes, with the
    coding tool, the client address and no secret;
  - an admin change, an account event and a sign-in each leave a record
    with before and after where 9.11 says;
  - a person reads only their own records, those about them included (D375), an admin's change to their key among
    them (D377); an admin's `sekisho audit export` of 31 days
    is NDJSON and CSV with the right SHA-256 in `audit.exported`; a pull
    kept at its cursor gets each later record once (Task 13's e2e test);
  - an auditor and an audit key read everyone's records and reach nothing
    else, and the gateway refuses the key (Task 13b's e2e tests);
  - a budget crossing 80 % and 100 % sends one signed alert each to a
    `standard`, a `chat` and a `teams` endpoint, leaves one record each and
    shows both in its status; a quarantine alerts;
  - a session ends at its limit (Task 11's `a_session_ends_at_its_limit`);
  - traces on: a request's spans are joined to its record.
- [ ] **Step 2: The full pass.** Every e2e suite once on a fresh stack,
  `cargo test --workspace`, clippy and fmt, in WSL2. A timing test in
  doubt is repeated alone, and `hooks_add_under_5ms_median` is reported
  with refusals on (Task 5).
- [ ] **Step 3: `make check`** without the e2e target (Step 2 ran it).
- [ ] **Step 4: Docs.** README: audit, alerts, traces and sessions
  described as they now work, linking `docs/audit.md` and
  `docs/alerts.md`; `docs/README.md` lists both; the "not yet proven end
  to end" list is honest.
- [ ] **Step 5: The design's risks.** For each risk 9.11 and 9.6 name,
  and those below, write in the ledger whether it is answered and by
  which test. Then run `auditing-sekisho-docs` and fix what it reports.
- [ ] **Step 6: Independent review** (below). Fix every Critical and
  Important finding; ask, then commit.

---

## Spec coverage

Every item of the plans index's old row 6, and where it is built.

| Item | Where |
|---|---|
| OTLP receiver | Task 16 (D349, D355, D369) |
| Recorded events, filters, export, retention | Tasks 3, 5–10 (events), 13 (filters, export), 12 (retention, D351) |
| MCP tool calls (who, environment, server, tool, status) | Task 7 |
| Calls to agents, once (D106) | Task 7 |
| Their refusals with the reason | Task 5 |
| A step-up beyond a scope cap (D179) | Task 5, end to end in Task 7 |
| Account events (D274, D275), the client address (D277) | Task 8 (a key's creation: Task 9); Task 4 for gateway routes |
| Whom a record is about, and that they can read it (D375, D377) | Tasks 8, 9, 10 (the target), 13 (reading) |
| A server's 401 inside a 200 recorded as the server's (D262) | Task 7 |
| Signed alert webhooks for budgets and quarantine | Tasks 14, 15 |
| Quarantine audit events from `catalog_quarantines` (D177) | Task 10 (backfill), Task 15 (alerts) |
| Spend export in FOCUS with labels as they were (D352) | Labels kept per call: Task 6. FOCUS, CSV and JSON spend exports: **plan 6b** |
| Budget-status caching if needed | **Plan 6b** (measured there; plan 6 adds one insert per call, measured in Task 6) |
| Display currency (D368) | **Plan 6b** |
| Models the catalog doesn't price; `deprecated` models | **Plan 6b** |
| Agents named with their key's creator | Tasks 6, 7 (`on_behalf_of`) |
| Budgets on agents | Built in plan 5b (D347); alerts in Task 15 |
| Cache-rebuild report (D180): counts and spend kept apart | Kept: Task 6. The report: **plan 6b** |
| Mantle `reaches` (plan 1d minor 1) | **Plan 6b** |
| A built-in model with no prices charged nothing | **Plan 6b** |
| Gemini 4 cache ratios (D328) | **Plan 6b** |
| Hard caps and tiered prices (D284–D287), their spike | **Plan 6b** |
| The coding tool behind each call (D226–D229) | Task 4 (header, version, session, User-Agent), Task 6 (recorded) |
| Spend, cache rebuilds and refusals by tool; tool versions in use (D230) | Recorded: Tasks 5, 6, 7. Reports and the page: **plan 6b** |
| Hosts that refuse `stream_options` (D298, D299) | **Plan 6b** |
| Budgets on some models (D307) | **Plan 6b** (its alert text extends Task 15's) |
| M3: refusals recorded; the log level a setting (D354) | Tasks 5, 12 |
| M4: sessions' absolute lifetime (D353, D366) | Task 11 |
| PostgreSQL 18 (D350) | Task 1 |
| Retention classes and legal hold (D351) | Task 12 |
| The log of the log (D360) | Tasks 3 (`audit.started`), 12, 13 |
| An auditor role, and keys that only read the audit (D382, D383) | Task 13b; the pages for them: plan 7 |
| Design 9.12's audit and alert pages | Their API: Tasks 13, 14. The web pages: plan 7 (UI) |

## Self-review

- **Spec coverage:** every item above has a task or plan 6b; nothing of
  row 6 is left without an owner.
- **Placeholders:** none; `<v>` for the TimescaleDB image is fixed by a
  rule (the newest 2.32.x at least 14 days old, by digest), and Task 2's
  answers may change render strings, which the task says.
- **Type consistency:** `AuditEvent`, `AuditContext`, `ToolInfo`,
  `RequestContext`, `ModelCall`, `Charged`, `Crossing`, `ToolCall` and
  `record_change` are defined once (Tasks 3, 4, 6, 7, 9) and used with the
  same names later.
- **Corrections to the research made here:** Dex's absolute-lifetime
  refusal is `invalid_grant`, not 503 (Task 11 tests it), and Dex's limits
  stay unset (D366); D361
  pulls by `recorded_at`, not `occurred_at`, because rows arrive late; the
  outbound address checks miss several ranges (Task 14).
- **Risks the owner should know:** Tasks 9 and 10 touch about 50 write
  routes; existing sessions older than 7 days end at the upgrade;
  collapsing is per replica; a database superuser can still drop
  partitions (no hash chain in release 1, D360).

## Independent review

When Task 17's Step 5 passes, three reviewers and a judge with fresh
contexts on Opus (the owner's rule at the top) review the whole commit range of this plan: the code against this plan
and the design (9.1, 9.6, 9.11, 9.12, section 14's D349–D369,
D371–D378 and D381–D383), and
`docs/` and the README against the code as built. It looks hardest at:
a secret, token, prompt or URL path in any record, trace, log line or
webhook body; a refusal not recorded; a charge counted twice; an audit row
that can be changed; a person reading another's records; an audit key or
an auditor reaching anything but the audit; the webhook
client reaching a private or metadata address; a session or token that
outlives its absolute end; and docs that would lead to an insecure setup
(TimescaleDB's licence and telemetry, webhook verification). Critical and
Important findings are fixed before the user pushes; minors go to the
ledger.
