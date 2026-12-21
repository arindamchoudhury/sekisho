# Plan 6: the standards for audit, alerts, spend export and currency

Research note, 2026-12-21. Private: never link it from `docs/`. It builds on
`agents-standards-comparison.md` (plan 5b), whose M3 (refusals) and M4
(absolute session lifetime) are in plan 6's scope, and it agrees with
`plan-6-agentgateway-and-codebase.md` (the hooks, not OTLP spans, are the
system of record). ACH and Obot are covered by the sibling note
`plan-6-audit-ach-obot.md`. Nothing was run; no code was changed.

## What was read

| Standard | Version and date read | How |
|---|---|---|
| OWASP ASVS | 5.0, GitHub `master` `5.0/en`, chapters V16 (logging) and V7 (sessions) | Fetched 2026-12-21 |
| OWASP Logging Cheat Sheet; SSRF Prevention Cheat Sheet | Live pages | Fetched 2026-12-21 |
| NIST SP 800-92 | Final is still the 2006 original. Rev. 1 is an initial public draft (2023-10-11), comments closed 2023-11-29, nothing newer on CSRC | Fetched status page |
| NIST SP 800-53 Rev. 5 | Release 5.2.0 (2025-08-27): no AU change; it adds SA-15(13) "Logging Syntax" | AU-3, AU-5, AU-8, AU-9 text fetched (csf.tools); release notes via search |
| NIST SP 800-63B-4 | Final, pages.nist.gov sections 2.1.3, 2.2.3, 2.3.3, 5.1, 5.2 | Fetched |
| CIS Controls | v8.1 (June 2024), Control 8, safeguards 8.1-8.12 | Search of CIS navigator and assessment spec |
| PCI DSS | v4.0.1 (June 2024), still current; requirement 10 | Search (secondary sources; PCI SSC text not fetched) |
| ISO/IEC 27001:2022 Annex A, 27002:2022; ISO/IEC 42001:2023 A.6.2.8 | Paywalled | From knowledge plus secondary summaries |
| AICPA SOC 2 (2017 TSC, 2022 points of focus) | | From knowledge |
| NIS2 Implementing Regulation (EU) 2024/2690, Annex 3.2 | 2024-10-17 | Secondary text of 3.2.1-3.2.6 (EUR-Lex HTML would not load) |
| EU AI Act and Digital Omnibus on AI | Regulation (EU) 2026/1744, in force 2026-07-27: Annex III high-risk duties move to 2027-12-02 | Search |
| OpenTelemetry | Spec: logs data model Stable (spec v1.64.0 links); OTLP 1.12.0 (traces, metrics, logs Stable). Semantic conventions v1.46.0 (2026-12-14). **GenAI, MCP and A2A conventions moved** to `open-telemetry/semantic-conventions-genai` (first release v0.1.0, 2026-11-21), all Development | Fetched repo files via `gh` |
| OCSF | 1.10 (released 2026-11-20; schema.ocsf.io reports 1.10.0) | Fetched classes and profiles via `gh` |
| Standard Webhooks | Spec "Version 1.0.0", file last changed 2026-11-18 (`3d65b182`); libraries v1.4.2 (2026-12-04) | Fetched |
| FOCUS | 1.5, ratified 2026-12-03 (tag `v1.5`), announced 2026-12-10 | Fetched column and appendix files via `gh` |
| FinOps Foundation AI papers | "Managing AI Token Costs from Direct Model Provider APIs", "Token Economics" (Dec 2026) | Search summaries |
| ISO 4217 | List One published 2026-09-17 (178 codes): BGN withdrawn 2026-01, ANG replaced by XCG 2025-03 | Search (SIX list not fetched) |
| Council Regulation (EC) 1103/97, arts. 4, 5 | Consolidated text | Search of EUR-Lex |
| GDPR and case law; EDPB Guidelines 01/2025 (pseudonymisation, still draft v1); CJEU C-413/23 P (2025-09-04); CNIL délibération 2021-122 (logging) | | Search; GDPR articles from knowledge |
| OWASP Top 10 for Agentic Applications | 2026 edition (released 2025-12-09) | Search |
| MITRE ATLAS | Releases 2026.07 and 2026.09 cited by sources | Search (atlas.mitre.org not fetched) |
| Microsoft Teams connector retirement | MC1181996: Office 365 connectors (incoming webhooks) retired 2026-05-18..22 | Search |
| RFC 3339, 4180, 5424, 5425, 9421, 9530; CloudEvents 1.0.2; W3C Trace Context; GitHub, Stripe, Slack signing; Splunk HEC, Elastic, Datadog, Sentinel ingestion; IAS 21; BetrVG; Breyer C-582/14 | Published texts as known | **Not re-fetched** (see "Could not verify") |

## What is already settled, and where the standards press on it

- Release 1 exports audit as CSV or JSON on demand; streaming to a SIEM
  (OTLP, syslog) is release 3 **(decided, 2026-11-10)**. Tamper-evident audit
  and a compliance mapping are release 3 (design sections 5 and 13). The
  standards below ask for *protection* now (ASVS 16.4.2, AU-9, PCI 10.3.2),
  not for cryptographic integrity (AU-9(3) is High baseline only); release 1
  can meet the former without pre-empting release 3.
- Prompts and responses are not recorded (9.11). Every standard read
  agrees: OTel's GenAI content attributes are Opt-In, OWASP says never log
  sensitive data unless legally sanctioned, GDPR minimisation.
- 90 days retention, the per-install HMAC secret and the 1-hour retry
  window are **our calls** (section 14, "Our calls, open to change"); the
  standards argue for changing all three (sections 1, 3, 6 below).

---

## 1. Audit logging and security event logging

| Standard and clause | What it requires | What Sekisho must do | R1 |
|---|---|---|---|
| ASVS 16.1.1 (L2) | Inventory of logs: events, formats, storage, access, retention | A `docs/audit.md` table of every `event.name`, its fields, who can read it, its retention class | must |
| ASVS 16.2.1; AU-3; PCI 10.2.2; OWASP cheat sheet "when, where, who, what" | Each record: type, time, where, source, outcome, identity of every subject | The minimum record below; `event.outcome` on every record | must |
| AU-3(1) | Organisation-defined extra content | Environment, key ID, model, tool, cost, reason codes | must |
| AU-3(3) (privacy baseline); ASVS 16.2.5; GDPR 5(1)(c) | Limit PII in records; prohibit, hash or mask sensitive data by class | The "never record" list below; client address and User-Agent only on security and account events (D275), not on every model call | must |
| ASVS 16.2.2; AU-8; CIS 8.4; ISO 27001 A.8.17; PCI 10.6.1-10.6.3 | Synchronised clocks; UTC or explicit offset; at least two time sources (CIS) | RFC 3339 UTC `Z`, microseconds; `recorded_at` from PostgreSQL's clock; documented NTP requirement; replica-vs-database skew check | must |
| ASVS 16.2.4; SP 800-53 SA-15(13) | Machine-parseable, common format | NDJSON with OpenTelemetry attribute names (section 2) | must |
| ASVS 16.3.1; PCI 10.2.1.4; NIS2 3.2.3(d) | Log **all** authentication attempts, success and failure, with the authentication type | Sign-in success and failure, refresh refused (expired, absolute end, reuse detected), key use refused (unknown, revoked, expired, invalid creator), delegated or caller token refused, token exchange refused. This is M3 | must |
| ASVS 16.3.2 (L2; L3 = all decisions) | Log failed authorization attempts | Every `extAuthz`, MCP, A2A and API refusal with its reason code: `wrong_environment`, `delegation_refused`, `budget_exhausted`, scope beyond a cap (D179), tool not granted | must |
| ASVS 16.3.3, 16.3.4 | Security events, bypass attempts, control failures (backend TLS failures) | Respelled keys (D332), oversize MCP answers (D333), rejected `x-sekisho-*` overrides, gateway-to-provider TLS failures that a hook sees | should |
| ASVS 16.4.1; OWASP | Encode against log injection | Store structured fields; cut and filter User-Agent (D229 already: 256 printable ASCII); CSV export guards formula injection (section 2) | must |
| ASVS 16.4.2; AU-9; PCI 10.3.2; ISO 27002 8.15 | Protect logs from unauthorised access, modification and deletion; privileged users can't erase their own records | No API or UI edits or deletes audit rows; a trigger refuses `UPDATE`/`DELETE` on audit tables; retention only drops whole partitions | must |
| AU-9(4); AU-9(6); PCI 10.3.1 | Management of audit limited to a subset of privileged users; read-only access | Only admins read others' events; people read their own (design 9.11); retention and log-level settings admin-only and audited | must |
| AU-9(2); ASVS 16.4.3; PCI 10.3.3; CIS 8.9; NIS2 3.2.6 | Copy to a separate system | Release 1: on-demand export plus a cursor pull API a SIEM can poll (section 2); push streaming stays release 3 | should |
| AU-9(3); PCI 10.3.4 (change detection on logs) | Cryptographic integrity / change detection | Release 3 by decision. Cheap now: SHA-256 of each export file recorded in the `audit.exported` event (open question Q5 on a hash chain) | could |
| AU-5; PCI 10.7.2 | Alert on audit logging failure; defined action | Admin and account events written in the change's own transaction (no change without its record). Gateway-path records through a bounded retrying writer; lost records counted, an `audit.write_failed` alert and an `audit.records_lost` event | must |
| AU-5(4) | Shut down or degrade on audit failure | An opt-in "fail closed when audit can't be written" | could (release 2) |
| PCI 10.2.1.3; OWASP "record all access to logs"; CNIL 2021-122 | Log access to audit logs | `audit.viewed` (admin reading others' events: filter, row count) and `audit.exported` (filter, format, rows, file SHA-256) | must |
| PCI 10.2.1.6; NIS2 3.2.3(k) | Log initialisation, stopping, pausing of logs | `audit.started` per replica start (version, replica ID), `settings.changed` for log level and retention, legal hold on/off | must |
| PCI 10.2.1.2, 10.2.1.5, 10.2.1.7; NIS2 3.2.3(b),(e),(f); SOC 2 CC8.1, CC6.2, CC6.3 | All admin actions; changes to credentials; creation and deletion of objects; config changes | `admin.change` with before and after (secrets redacted to `"<changed>"`), key and agent-key create, rotate, revoke; grants; budget and price changes; provider key rotation (D: `PATCH /providers`) | must |
| AU-10 | Non-repudiation: bind actions to the authenticated identity | Actor always from the verified credential, never from a client-asserted field; the delegation chain on every record (person, agent, key creator, `jti`) | must |
| AU-6; CIS 8.11; PCI 10.4.1, 10.4.1.1; SOC 2 CC7.2, CC7.3 | Review, correlate, analyse; automated review | Filters (9.11), export, pull API; alerts for budget, quarantine and audit failure. No anomaly detection (decided not planned) | should |
| AU-11; CIS 8.10 (minimum 90 days); PCI 10.5.1 (12 months, 3 online); CNIL (6-12 months, up to 3 years justified); AI Act art. 26(6) (6 months, high-risk only) | Retention per policy | Two classes (section 6): security records 365 days, per-request usage records 90 days; legal hold | must |
| AU-12; AU-12(1) | Generate records at the components; system-wide, time-correlated trail | Records written by the hooks and API (agentgateway note A3); W3C `trace_id` kept to join gateway spans | must |

**The minimum record (derived from AU-3, PCI 10.2.2, ASVS 16.2.1, OCSF API
Activity's required `actor`, `api`, `src_endpoint`).** Names follow section 2.

| Field | Content |
|---|---|
| `id` | `uuidv7`, generated by the database |
| `event.name` | Dotted type: `model.call`, `mcp.tool_call`, `agent.call`, `access.refused`, `auth.succeeded`, `auth.failed`, `session.ended`, `account.client_approved`, `account.connected`, `account.disconnected`, `key.created`, `admin.change`, `alert.sent`, `catalog.quarantined`, `audit.exported`, ... |
| `event.outcome` | `success`, `failure`, `unknown` (stream ended with no status) |
| `sekisho.reason` | Stable reason code on every failure (the same codes as the API's errors) |
| `time` | When it happened (request start, decision), RFC 3339 UTC, microseconds |
| `recorded_at` | Database `clock_timestamp()` at insert: one clock for all replicas |
| Actor | `sekisho.actor.type` (`person`, `agent`, `anonymous`, `system`), `user.id`, `gen_ai.agent.id`, `sekisho.on_behalf_of` (the person in `act.sub`; a key's creator) |
| Credential | `sekisho.key.id` (the public `<id>` of `sek_<id>_...`), `session.id`, `sekisho.token.jti`; never a secret |
| Where from | `client.address` (D277), `user_agent.original` (D229), `sekisho.tool.name`, `sekisho.tool.version` |
| Where | `sekisho.environment`, `service.instance.id` (replica), `service.version` |
| Target | Model, MCP server and tool, agent, catalog entry, setting: type plus ID plus name at the time |
| Result | `http.response.status_code` as the client saw it **and** the upstream's (D262: the MCP server's 401/403 behind the client's 200), `error.type` |
| Correlation | `trace_id` (W3C, from agentgateway's `traceparent` when present), `sekisho.request.id`, A2A `a2a.task.id` |
| Change | `before`, `after` for admin changes; secrets as `"<changed>"` |
| Aggregation | `count`, `first_seen`, `last_seen` for collapsed refusals (below) |

**Never recorded:** any Sekisho token (session, refresh, delegated, caller,
MCP endpoint), the secret part of a key, provider keys, MCP OAuth tokens,
authorization codes, PKCE verifiers, `state`, client secrets, webhook
secrets, Git credentials, install or data keys, cookies; request and answer
bodies, prompts, tool arguments and results (OTel marks these Opt-In); query
strings of OAuth endpoints. Claims of a JWT that failed verification are
never recorded as an identity: only `kid` and the reason (they are
attacker-chosen).

**Refusal volume (M3).** The comparison suggested rate-limiting refusal logs
per key. ASVS 16.3.1 and PCI 10.2.1.4 ask for every failed attempt, so
collapse instead of drop: identical refusals (same reason, credential ID,
client address, route) within 60 s become one record with `count`,
`first_seen`, `last_seen`. A burst stays visible as a number.

**Ordering for a pull API.** `uuidv7` and sequences are assigned before
commit, so a row can commit after a later one; a consumer paging by cursor
would skip it. Serve only rows older than a short watermark (for example
5 s, or rows whose `xid8` is below `pg_snapshot_xmin(pg_current_snapshot())`)
and document that cursors are stable.

## 2. Event schemas and transport

| Standard | Status (read 2026-12-21) | What it means for Sekisho | R1 |
|---|---|---|---|
| OTel logs data model | Stable; a record with `EventName` is an Event; timestamps in ns | Shape of release 3's OTLP export; release 1's JSON maps onto it one-to-one | should |
| OTLP | 1.12.0; logs, traces, metrics Stable; gRPC 4317, HTTP 4318 `/v1/logs`; retry 408/429/502/503/504 with `Retry-After`; `partial_success` not retried | If the OTLP receiver stays (agentgateway note A3), it is enrichment only, authenticated (ASVS 13.2.1), answers per OTLP's retry rules | should |
| OTel semantic conventions v1.46.0 (stable parts) | `client.address`, `error.type`, `rpc.status_code` Stable; `user_agent.original` Stable | Use these names | must |
| OTel GenAI, MCP, A2A conventions | **Moved** to `semantic-conventions-genai` (v0.1.0, 2026-11-21), all **Development**. Names: `gen_ai.provider.name`, `gen_ai.request.model`, `gen_ai.response.model`, `gen_ai.usage.input_tokens` (SHOULD include cached), `gen_ai.usage.cache_read.input_tokens`, `gen_ai.usage.cache_write.input_tokens`, `gen_ai.usage.output_tokens`, `gen_ai.usage.reasoning.output_tokens`, `gen_ai.conversation.id`, `gen_ai.agent.id`/`.name`; MCP: `mcp.method.name`, `gen_ai.tool.name`, `mcp.session.id`, `mcp.protocol.version`, `jsonrpc.request.id`; `error.type` = JSON-RPC code, else HTTP status, else `tool_error` when `isError`; A2A: `a2a.method.name`, `a2a.task.id`, `a2a.task.state` | Adopt these names in exports, pinned to a stated version. They churn: v1.40.0 of the main repo said `cache_creation.input_tokens`, the GenAI repo now says `cache_write`. So exports carry `schema_version` and Sekisho renames only with a new export version | must |
| OCSF 1.10 | Classes: API Activity (6003), Authentication (3002), Account Change (3001), Authorize Session (3003), Entity Management (3004), User Access Management (3005). New since 1.6-1.10: profile `ai_operation` with objects `ai_model`, `ai_agent` (with delegation), `ai_capability` (MCP tool, resource, prompt), `message_context`; profile `record_integrity` (attestations, hash chains) | Document a mapping table (`event.name` to `class_uid` and `activity_id`); an OCSF JSON export is cheap once the mapping exists | could |
| ECS | 9.x continues; converging into OTel semconv (shared subset, not identical) | Don't use ECS names; Elastic maps OTel names | avoid |
| CEF (ArcSight) | Pipe-delimited header plus key=value; escaping pitfalls; Sentinel ingests via AMA syslog | Lossy for nested before/after; not in release 1 | avoid |
| RFC 5424 syslog over TLS (RFC 5425) | | Release 3 (decided) | n/a |
| CloudEvents 1.0.2 | `id`, `source`, `specversion`, `type`; `time` RFC 3339 | Not needed for audit; webhooks use Standard Webhooks (section 3) | could |
| W3C Trace Context Level 1 | `traceparent` | Record `trace_id` from agentgateway so audit rows join gateway traces | should |
| RFC 4180; OWASP CSV Injection | CSV quoting; cells starting with `=`, `+`, `-`, `@`, tab, CR are formulas in spreadsheets | CSV export prefixes such cells with `'`; UTF-8; one header row; same column names as JSON | must |

**How SIEMs ingest (release 1 vs release 3).** All four take NDJSON files and
HTTP polling today: Splunk (HEC `/services/collector/event` takes
`{"time": <epoch>, "event": {...}}`; files via the forwarder), Elastic (Elastic
Agent's HTTP JSON/CEL input; OTLP via EDOT), Datadog (Agent file tailing;
HTTP logs intake; OTLP), Microsoft Sentinel (Codeless Connector Framework
REST poller with paging; Logs Ingestion API with a DCR; ASIM "Audit Event"
and "Authentication" schemas). So a **cursor-paginated
`GET /api/v1/audit/events`** returning NDJSON is the release-1 path that every
SIEM can poll without Sekisho pushing anything; push (OTLP, syslog, HEC)
stays release 3.

**Recommendation.** Release 1 offers: (a) NDJSON (and the same as a JSON
array for small pulls) and (b) CSV, both from the same flat record with
OTel names where one exists and `sekisho.*` for the rest; (c) the cursor
pull API; (d) a published field list with the semconv version. Avoid CEF,
LEEF, RFC 3164 syslog, ECS names, invented names where OTel has one, and
putting OCSF's structure into the stored schema.

## 3. Alerts and webhooks

| Standard and clause | What it requires | What Sekisho must do | R1 |
|---|---|---|---|
| Standard Webhooks, "Webhook headers" | `webhook-id`, `webhook-timestamp` (Unix seconds), `webhook-signature` (space-separated list) | Send exactly these | must |
| Standard Webhooks, "Signature scheme" | Symmetric: `v1,` + base64 HMAC-SHA256 over `msg_id.timestamp.body`; secret 24-64 random bytes, shown as `whsec_` + base64 | Sign so; 32-byte secrets; `whsec_` format so receivers' libraries work unchanged | must |
| Standard Webhooks, "Additional considerations" | **Symmetric keys must be unique per endpoint** | One secret per webhook URL, not one per install (changes the design's per-install secret, an our call) | must |
| Standard Webhooks, `v2a` | Ed25519 over SHA-256 of `endpoint_id.msg_id.timestamp.body`; `v1a` deprecated | Later option for receivers that can't hold a shared secret | could |
| Standard Webhooks, rotation | Sign with old and new keys during rotation, both in the header | Rotate endpoint secrets with a 24-hour overlap | should |
| Standard Webhooks; Stripe (300 s default); Slack (5 min) | Receiver checks timestamp tolerance; `webhook-id` as idempotency key | Re-sign each attempt with a fresh timestamp; keep `webhook-id` stable across retries; document a 5-minute tolerance | must |
| Standard Webhooks, payload | `type` (dotted), `timestamp` (event time, ISO 8601), `data`; keep small (< 20 KB); thin payloads | `budget.threshold_crossed`, `budget.exhausted`, `catalog.entry_quarantined`, `catalog.entry_quarantine_lifted`, `audit.write_failed`, `webhook.test`; no prompt content (section 10) | must |
| Standard Webhooks, delivery | 2xx success; 3xx failure (don't follow); 410 disables the endpoint; honour 429, 502, 504, `Retry-After`; timeout 15-30 s; exponential backoff with jitter over **days** | Retry 24 h or until the budget window resets, whichever is first (design says 1 h); 410 disables; failures visible | must |
| Standard Webhooks, "Visibility into failures" | Delivery log, manual replay, test message | Per-endpoint attempt log (time, status, latency, error class; no response body), "send test", "redeliver" | should |
| Standard Webhooks extension "endpoint verification" | Endpoint proves opt-in before deliveries | Not needed when admins add URLs | could |
| RFC 9421 HTTP Message Signatures (+ RFC 9530 `Content-Digest`) | General signatures over chosen components | Few receivers verify it; Standard Webhooks has libraries and MCP Events use it | could |
| GitHub `X-Hub-Signature-256` | HMAC over body only, no timestamp | Shows the gap Standard Webhooks closes (no replay protection) | n/a |
| OWASP SSRF Cheat Sheet, case 2 | Block private, loopback, link-local, multicast, `0.0.0.0/8`; normalise IPv4-mapped `::ffff:0:0/96` and NAT64 `64:ff9b::/96`, `64:ff9b:1::/48` before checking; block `169.254.169.254`, `fd00:ec2::254`, `metadata.google.internal`; resolve A and AAAA, check all; connect to the checked address (SNI and Host keep the name); no redirects; HTTP(S) only; egress filtering | `sekisho-outbound` already pins the checked address and refuses redirects; check its range list covers the mapped and NAT64 forms, `100.64.0.0/10` and `198.18.0.0/15`; require `https://` unless the admin's private-host allowance applies; never show response bodies | must |
| Alert-fatigue practice (OWASP "alarm fog"; SRE practice) | Deduplicate, hysteresis, severity | Once per (budget, window, threshold); a rate change that crosses back and forth doesn't re-fire; `severity` (`info` 50%, `warning` 80%, `critical` 100% and quarantine) | must |

**Chat tools.** The design says "a chat tool's incoming webhook can receive
the alerts". Slack and Google Chat incoming webhooks take `{"text": ...}` and
refuse a body without it; Microsoft retired Teams' Office 365 incoming
webhooks on 2026-05-18..22, and Teams Workflows webhooks expect Adaptive
Cards. So either add a top-level human-readable `text` to every body (Slack,
Mattermost, Google Chat then work; verify that Slack ignores the other keys)
or a per-endpoint `format: standard | slack | teams`. Chat endpoints don't
verify signatures, which is acceptable for notifications.

**Durability.** Alerts go through a PostgreSQL outbox in the same transaction
as the charge or quarantine that caused them, delivered by one replica
(`FOR UPDATE SKIP LOCKED`), so a crash or restart loses none.

## 4. Spend export: FOCUS 1.5

FOCUS 1.5 (ratified 2026-12-03) is the latest ratified version, so the design's
rule picks it. It adds the AI Model Billing feature (SKU Price Details
properties `ModelDeveloper`, `ModelFamily`, `ModelId`, `ModelVersion`,
`TokenDirection`, `TokenCacheAction`) and requester attribution
(`PrincipalId`, `CredentialId`, `RequesterDetails`), and removes or renames
nothing. Reasoning tokens and caching beyond Read/Write/Uncached were left
out of 1.5.

| Clause (column) | What it requires | What Sekisho must do | R1 |
|---|---|---|---|
| Mandatory columns (`v1.5` content constraints) | BilledCost, BillingAccountId, BillingAccountName, BillingCurrency, BillingPeriodStart/End, ChargeCategory, ChargeClass, ChargeDescription, ChargePeriodStart/End, ContractedCost, EffectiveCost, HostProviderName, InvoiceIssuerName, ListCost, PricingQuantity, PricingUnit, ServiceCategory, ServiceName, ServiceProviderName | All present on every row | must |
| BilledCost | "MUST reflect amounts as invoiced ... not estimated or inferred"; "MUST be 0 for charges generated by entities that are not responsible or authorized for invoicing" | Sekisho doesn't invoice, and some charges are estimates: BilledCost = 0 (see Q1) | must |
| EffectiveCost | MUST equal BilledCost for uncovered Usage; MUST be 0 for entities that don't originate the data | 0, following BilledCost (Q1) | must |
| ListCost, ContractedCost | List = provider's suggested price; Contracted = negotiated terms, equals List if none | ListCost at the catalog price; ContractedCost at what Sekisho charged (admin prices are the negotiated terms); a custom `x_SekishoChargedCost` and `x_Estimated` (true for early-ended streams) | must |
| BillingCurrency; CurrencyFormat | ISO 4217 alpha code; matches the invoice | `USD` (design); FinOps tools convert | must |
| NumericFormat | Plain decimals, no symbols, `-` only for negatives | micro-USD written as 6-decimal strings, never rounded | must |
| DateTimeFormat | UTC, `YYYY-MM-DDTHH:mm:ssZ` | Charge period per hour or day; billing period the UTC calendar month | must |
| ServiceProviderName, HostProviderName, InvoiceIssuerName | Who provides, hosts, invoices | Anthropic/OpenAI/Google...; AWS for Bedrock, Microsoft for Azure; invoice issuer accordingly | must |
| BillingAccountId/Name | The billing account | The Sekisho provider entry (one per provider key/account) | must |
| ServiceCategory / ServiceSubcategory | Allowed values | `AI and Machine Learning` / `Generative AI` | must / should |
| ChargeCategory, ChargeClass | `Usage`; `Correction` only for corrections | `Usage`, ChargeClass null | must |
| SkuId, SkuPriceId, SkuMeter, SkuPriceDetails | One SKU per token kind; details only with a SkuPriceId; `TokenCacheAction` only on input-only meters: `Uncached`, `Read`, `Write`; `TokenDirection` `Input`/`Output` | Four rows per (model, period, attribution): "Input Tokens" (Uncached), "Cache Read Input Tokens" (Read), "Cache Write Input Tokens" (Write), "Output Tokens"; `ModelId` the provider's ID | must |
| ConsumedQuantity/Unit, PricingQuantity/Unit | Raw tokens; priced block | `Tokens`; `1000000 Tokens`, PricingQuantity = tokens / 1e6 | must |
| PrincipalId, CredentialId, RequesterDetails (Conditional: "includes requester attribution") | IDs, never a value that authenticates; RequesterDetails `[{"key":"Principal","value":{"Type","Name","Email"}}, ...]` | PrincipalId = person or agent UUID; CredentialId = key ID or session ID (`--as`: principal the agent, credential the delegated session); Email omitted unless the admin opts in (section 6) | should |
| Tags | Provider-defined keys carry a documented prefix; one user scheme has none | `sekisho/environment`, `sekisho/person`, `sekisho/agent`, `sekisho/key`, `sekisho/tool`; environment labels unprefixed, as they were when recorded (design 9.6) | must |
| Commitment, capacity reservation, contract commitment, split-allocation columns | Conditional on operating model | Not applicable; omit | n/a |
| Metadata (FocusVersion, DataGenerator) | | `1.5`, `Sekisho <version>` | should |
| Validation | FinOps Foundation's validator exists | Run the FOCUS validator on a sample export in tests | should |

FinOps for AI guidance (FinOps Foundation, Dec 2026) asks to tag token
charges by direction and cached/uncached, show cache-hit ratio and cost per
token per team: the four-SKU split and the cache-rebuild report (design 9.6)
cover it.

**Each charge once.** The agentgateway note found `budgets.rs` `charge` can
double count when an answer is lost. A per-request spend record keyed by the
request ID (unique) makes the export and the budgets agree; accounting
practice (and FOCUS's reconciliation tolerance) assume no duplicate rows.

## 5. Money and currency

| Source | What it says | What Sekisho must do | R1 |
|---|---|---|---|
| ISO 4217 (List One 2026-09-17) | Alpha code, numeric code, minor units (0 for JPY, 3 for KWD/BHD, 4 for CLF); codes are withdrawn (BGN 2026-01 to EUR; ANG 2025-03 to XCG) | A built-in table of current codes and minor units; display amounts rounded to the currency's minor unit; the display currency can be changed (a withdrawn currency forces it) | must |
| Integer storage (practice; FOCUS NumericFormat) | No floating point for money | Keep `MicroUsd(i64)`; the rate as an exact decimal (integer with fixed scale, e.g. ×10⁹, or digits plus exponent) | must |
| Council Reg. 1103/97 art. 4(2), 4(3) | Rates not rounded or truncated in conversion; no inverse rates derived from a rate | Store one rate "1 USD = r display"; convert both ways with that rate, never a stored rounded inverse; round only the result | must |
| Council Reg. 1103/97 art. 5 | Round to the nearest minor unit; exactly half rounds up | Displayed amounts: half away from zero ("half up") once, after summing in micro-USD. Banker's rounding (half-even) suits large statistical sums but finance users and auditors expect half-up on shown amounts | must |
| IAS 21.21-23 | Transactions recorded in the functional currency at the spot rate of the date; monetary items at the closing rate | Spend stays USD (it is invoiced in USD); conversion is management information, not accounting. Label every converted figure "at rate r set on date d"; exports stay USD (design) | should |
| FOCUS rounding tolerance appendix | max(100 subunits, √rows × 0.5 subunit) between detail and invoice | Export unrounded micro-USD so sums reconcile with the provider's invoice | must |
| Rate staleness (practice; design defers fetching) | | Store `rate_set_at` and who set it; show its age; warn when older than 35 days | could |

**Budget checks under a rate (recommendation).** A budget's limit is kept in
the display currency's minor units, as entered. At each rate change compute
its USD limit once: `limit_usd_micro = floor(limit_minor × 10^(6 − minor_units) / r)`
(round down, so the USD limit never exceeds what the admin entered) and
compare spend in micro-USD; never round spend before comparing. Threshold
alerts use the same USD limit, so the check and the alert agree.

**When the rate changes.** It is an `admin.change` (old and new rate, who,
when). The UI previews which budgets would cross a threshold or be used up
at the new rate before it is saved. Crossings caused by the rate send alerts
with `reason: rate_changed`, at most once per threshold per window. Hard-cap
holds already taken keep their USD amount; new holds use the new limit. The
rate in force is stored on each refusal and alert.

**Changing the display currency.** Admin enters the new currency and a rate;
each budget's amount is converted (rounded half-up to the new minor unit),
shown for confirmation, and recorded per budget as before and after.

## 6. Retention, privacy and data protection

| Source | What it requires | What Sekisho must do | R1 |
|---|---|---|---|
| GDPR 5(1)(e) storage limitation; 5(1)(c) minimisation | Keep no longer than needed; only what is needed | Retention classes below; client address and User-Agent only on security and account events | must |
| GDPR 6(1)(f) legitimate interest; art. 88 and national employment law; art. 13 information | Lawful basis for monitoring employees (security, cost control); tell them | `docs/audit.md` lists every field, purpose and retention, so customers can write their notice and records (art. 30) | must |
| GDPR 35; EDPB WP248 criteria | DPIA likely for systematic monitoring of employees | The same page states what a DPIA needs (fields, access, retention, exports); no prompts | should |
| Germany BetrVG §87(1) no. 6 (works council co-determination for systems *able* to monitor behaviour or performance) | Agreement before use | Per-person reports (spend, tool, cache rebuilds) are such a system; an install setting "per-person reports to admins only" (people still see their own) helps agreements | should |
| CJEU C-582/14 Breyer | Dynamic IP addresses are personal data | `client.address` treated as personal; absent from FOCUS and spend exports | must |
| GDPR 32; EDPB Guidelines 01/2025 (draft); CJEU C-413/23 P (2025-09-04) | Pseudonymisation lowers risk; pseudonymised data may not be personal for a recipient without the key | Exports identify people by UUID by default; names and emails only on opt-in; an option to replace UUIDs with a keyed HMAC per export for FinOps tools | should |
| GDPR 15 (access) | A person can get their data | People see their own events (9.11); add "export my events" (JSON) | should |
| GDPR 17(3)(b), (e); 21(1) | Erasure and objection yield to legal obligations and legal claims; compelling legitimate grounds for security logs | Offboarding does **not** delete the person's audit records; they expire with their class. Documented | must |
| CNIL délibération 2021-122 | Traceability logs kept 6-12 months; longer only if justified (up to 3 years) | Security class default 365 days | should |
| CIS 8.10; PCI 10.5.1; SOC 2 (12-month audit periods common) | ≥ 90 days; 12 months with 3 online | Security class configurable 90 days to 3 years (longer if justified, no cap enforced); usage class ≥ 30 days | must |
| Legal hold (litigation practice; GDPR 17(3)(e)) | Suspend deletion when a claim is expected | Install-wide hold that pauses retention drops, audited, shown in the UI | should |
| ISO 27002 8.15 (admins can't erase their own records) | | Shortening retention takes effect after 7 days, sends an `audit.retention_reduced` alert, and is recorded | should |

**Retention classes (recommendation, changes the 90-day our call).**

| Class | Holds | Default | Range |
|---|---|---|---|
| Security | sign-in, refusals, account events, admin changes, alerts, audit reads and exports, settings | 365 days | 90 days to 3 years |
| Usage | per-request model, MCP and agent call records | 90 days (as now) | 30 days to 3 years |
| Spend | daily totals per person or agent, environment, key, model and tool, with token counts and costs; no address or User-Agent | 400 days (13 months, for year-on-year) | 90 days to 7 years |

Monthly range partitions on PostgreSQL 19 make each class a partition drop
(agentgateway note). The FOCUS export reads per-request rows inside the
usage window and daily totals beyond it.

## 7. Sessions (M4)

| Clause | What it requires | Sekisho today | Recommendation | R1 |
|---|---|---|---|---|
| SP 800-63B-4 §5.2 | Periodic reauthentication SHALL be performed; both timeouts end the session; reauthentication resets both; limits documented | Idle 30 days slid on every refresh; no overall limit | Add an overall limit | must |
| §2.1.3 (AAL1) | Overall timeout SHALL be set, SHOULD ≤ 30 days; inactivity optional | | Maximum allowed 30 days | must |
| §2.2.3 (AAL2) | Overall SHOULD ≤ 24 h; inactivity SHOULD ≤ 1 h | | 24 h available as the "AAL2" setting | should |
| §2.3.3 (AAL3) | Overall SHALL ≤ 12 h; inactivity SHOULD ≤ 15 min | | Not a target for a developer CLI | n/a |
| §5.1 | Access and refresh tokens may outlive the session; an access token alone isn't proof of presence | Delegated token `exp` = min(now + 1 h, the access token's `exp`) | Also capped by the session's absolute end | must |
| SP 800-63C-4 / §5.2 | IdP and RP sessions are separate; RP decides | Refresh asks the IdP through Dex | Dex's `expiry.refreshTokens.absoluteLifetime` documented ≥ Sekisho's, and its refusal handled as "sign in again", not 503 | should |
| ASVS 7.1.1, 7.3.1, 7.3.2 | Document and enforce inactivity and absolute lifetimes; justify deviations from 800-63B | | Document both in `people-and-sign-in.md` | must |
| ASVS 10.4.8 | Refresh tokens have an absolute expiry | None | The same absolute end for MCP clients' refresh tokens | must |
| ASVS 7.5.2 | People can see and end their sessions | `logout` ends the current one | List and end sessions in the UI | could |
| ASVS 16.3.1 | Log session events | | `auth.succeeded`, `auth.failed`, `session.refresh_refused` (expired, absolute end, reuse detected), `session.ended` (logout, admin, offboarding) | must |

**Defaults (recommendation).** Absolute session lifetime 7 days by default,
settable from 1 hour to 30 days, stored at session creation
(`absolute_expires_at`) and checked at refresh and by the hooks; idle window
min(30 days, absolute). 7 days sits inside AAL1's 30-day ceiling and spares
developers a daily sign-in; installs that treat their IdP sign-in as AAL2
set 24 h. Delegated tokens (`--as`): at most 1 hour, never past the
session's absolute end, and issued only from a session whose sign-in is at
most 24 hours old, because acting as an agent is the riskier use (NHI10).

## 8. What an assessor of an AI-agent governance product expects

| Source | Expectation | Plan 6 item | R1 |
|---|---|---|---|
| ISO/IEC 42001 A.6.2.8 (event logs, at minimum while the AI system is in use), A.6.2.6 | Logs of use, operation and monitoring | Model, MCP and agent call records exist with outcome | must |
| NIST AI RMF 1.0 GOVERN 1.6 (inventory), MANAGE 4.1 (post-deployment monitoring); NIST AI 600-1 | Inventory of AI systems in use; monitoring | "Tool versions in use" page (D229), models in use per environment, deprecated-model warnings | should |
| OWASP LLM Top 10 2025 LLM10 Unbounded Consumption; MITRE ATLAS AML.T0034 Cost Harvesting (.002 agentic resource consumption) | Spend limits, alerts on abnormal consumption | Budgets, hard caps (D284), threshold alerts; refusals by key | must |
| OWASP LLM06 Excessive Agency; Agentic ASI02 Tool Misuse; ATLAS AML.T0053 AI Agent Tool Invocation | Record tool calls and who approved them | MCP tool-call record carries the tool's definition digest (plan 5b grants) and the grant ID that allowed it | should |
| Agentic ASI03 Identity and Privilege Abuse | Trace every action to a human | Delegation chain (person, agent, key creator, `jti`) on each record (AU-10) | must |
| Agentic ASI07 Insecure Inter-Agent Communication; ASI08 Cascading Failures | Correlate agent-to-agent chains | `a2a.task.id`, `trace_id`, caller and callee on agent call records | should |
| Agentic ASI10 Rogue Agents | Detect and stop | Per-agent spend and refusal views; `agent.suspended` events | should |
| OWASP LLM03 / ASI04 supply chain | Provenance of what was delivered | Quarantine and lifting events (D177) with the catalog commit | must |

---

## Recommended decisions

Each is **(our call)** unless the owner decides otherwise; section numbers
are the design's.

1. **Audit record (9.11).** Every record carries `id`, `event.name`,
   `event.outcome`, a reason code on failure, `time` (RFC 3339 UTC, µs),
   `recorded_at` (database clock), actor type and IDs with the delegation
   chain, credential ID (never a secret), environment, target, the status
   the client saw and the upstream's, `trace_id` and request ID; client
   address and User-Agent on security and account events only.
2. **Refusals are recorded (M3; 9.11).** Every authentication and
   authorization refusal (gateway, MCP, A2A, token exchange, API, sign-in),
   with its reason. Identical refusals within 60 s collapse into one record
   with a count, first and last time. The server's log level becomes a
   setting.
3. **Audit is insert-only (9.11, 10).** No API edits or deletes records; a
   database trigger refuses updates and deletes; retention drops monthly
   partitions; shortening retention takes effect after 7 days and alerts.
4. **The log of the log (9.11).** Admin reads of others' events
   (`audit.viewed`), exports (`audit.exported`, with the file's SHA-256),
   replica starts, log-level, retention and legal-hold changes are
   recorded.
5. **Audit write failures (9.11).** Admin and account events commit with the
   change; gateway-path records use a retrying writer; lost records are
   counted, recorded and alerted (`audit.write_failed`). Requests are never
   failed for audit in release 1.
6. **Field names (9.11).** Exports use OpenTelemetry names where one exists
   (stable ones, and the GenAI/MCP/A2A conventions pinned to a stated
   version), `sekisho.*` otherwise, and carry `schema_version`; Sekisho
   renames only with a new export version.
7. **Export formats (9.11).** NDJSON (JSON array for small pulls) and CSV
   from the same flat record; CSV guards formula injection; a
   cursor-paginated `GET /api/v1/audit/events` that serves rows only below a
   commit watermark. No CEF, LEEF or syslog in release 1; an OCSF 1.10
   mapping is documented and its export left to release 3 unless cheap.
8. **Webhooks follow Standard Webhooks (9.6, 10).** `webhook-id`,
   `webhook-timestamp`, `webhook-signature` (`v1`), `whsec_` secrets of 32
   bytes, **one secret per endpoint** (replacing the per-install secret),
   24-hour overlap on rotation; body `type`, `timestamp`, `data` and a
   top-level `text` for chat tools.
9. **Webhook delivery (9.6).** PostgreSQL outbox; exponential backoff with
   jitter for 24 hours or until the budget window resets (replacing "up to
   an hour"); 3xx is failure, 410 disables, `Retry-After` honoured, 30 s
   timeout; attempt log without response bodies; test and redeliver.
10. **Webhook URLs (10).** `https://` required unless the admin allows the
    host; the outbound check also normalises IPv4-mapped and NAT64
    addresses and blocks CGNAT, benchmarking and metadata names.
11. **Alert de-duplication (9.6).** One alert per (budget, window,
    threshold), with `severity`; a rate change can fire a crossing once,
    marked `rate_changed`.
12. **FOCUS 1.5 (9.6).** The spend export targets FOCUS 1.5: four token SKUs
    per model with `TokenDirection` and `TokenCacheAction`; ListCost at the
    catalog price, ContractedCost at what Sekisho charged, BilledCost and
    EffectiveCost 0 because Sekisho neither invoices nor states invoiced
    amounts (Q1); `x_SekishoChargedCost`, `x_Estimated`; PrincipalId and
    CredentialId as IDs; tags `sekisho/...` plus unprefixed labels;
    ServiceCategory `AI and Machine Learning`, subcategory `Generative AI`.
13. **One spend record per request (9.6).** Keyed by request ID, unique, so
    a retried charge never double counts.
14. **Currency (9.6).** ISO 4217 codes with minor units from a built-in
    table; one exact rate "1 USD = r"; no derived inverse; amounts shown
    rounded half up to the minor unit once, after summing in micro-USD; a
    budget's USD limit = floor of its display amount over the rate;
    converted figures labelled with the rate and its date; exports stay USD.
15. **Rate and currency changes (9.6).** Recorded with before and after,
    previewed for budgets that would cross or run out; changing the
    currency converts each budget with confirmation and records each.
16. **Retention classes (9.11).** Security 365 days (90 days to 3 years),
    usage 90 days (30 days to 3 years), daily spend totals 400 days; an
    install-wide legal hold. Offboarding never deletes audit records.
17. **Privacy in exports (9.11, 9.6).** People are UUIDs by default; names,
    emails and client addresses only on opt-in (never in FOCUS); optional
    keyed pseudonyms per export; `docs/audit.md` lists fields, purposes and
    retention for customers' notices and DPIAs.
18. **Absolute session lifetime (M4; 9.1).** 7 days by default (1 hour to 30
    days), stored at creation, checked at refresh and in the hooks, also for
    MCP clients' refresh tokens; idle = min(30 days, absolute); delegated
    tokens end with the session and need a sign-in at most 24 hours old.
19. **Session events (9.1, 9.11).** Sign-in success and failure, refresh
    refused (with reuse detection), session ended, all recorded.
20. **AI-governance fields (9.11).** MCP tool-call records keep the tool's
    definition digest and the grant that allowed the call; agent calls keep
    `a2a.task.id` and `trace_id`.

## Open questions for the owner

- **Q1. FOCUS cost columns.** Conformant (BilledCost = EffectiveCost = 0,
  amounts in ListCost, ContractedCost and `x_` columns), or amounts in
  BilledCost/EffectiveCost, which breaks two MUSTs and double counts when a
  FinOps tool also loads the provider's own FOCUS data? Recommended:
  conformant, with the docs saying which column to sum.
- **Q2. Retention.** Accept the three classes (changes the 90-day our call),
  or keep one 90-day setting and document that PCI and SOC 2 users should
  raise it?
- **Q3. Per-endpoint webhook secrets and 24-hour retries** replace two our
  calls in section 14. Agree?
- **Q4. Per-person budget alerts in chat channels** disclose one person's
  spend to a channel. Name the person by default, or only on opt-in?
- **Q5. Hash chain now?** A per-partition SHA-256 chain column costs little
  and would make release 3's tamper evidence a verifier, not a migration.
  Release 3 is where the design puts it; build the column now or wait?
- **Q6. An auditor role** (reads audit and spend, changes nothing) for
  separation of duties (AU-9(6), PCI 10.3.1), or admins only in release 1?
- **Q7. Session defaults.** 7 days (recommended) or 24 h (AAL2's SHOULD);
  and is "sign-in at most 24 hours old for `--as`" wanted?
- **Q8. The OTLP receiver.** The agentgateway note and this one both make
  the hooks the system of record; drop the receiver from release 1, or keep
  it as authenticated enrichment?
- **Q9. Is the cursor pull API "JSON export on demand"** (release 1) or
  "streaming to a SIEM" (release 3)? Recommended: release 1, since Sekisho
  pushes nothing.

## Where this note differs from `plan-6-audit-ach-obot.md`

Read after both were written; they agree on Standard Webhooks with
per-endpoint secrets, FOCUS 1.5, refusals always recorded, partitions,
an exact stored rate with the USD limit rounded down, and the currency
change converting every budget with confirmation. Three points differ; the
plan author picks one of each:

| Point | ACH/Obot note | This note | Why this note's choice |
|---|---|---|---|
| Rounding of displayed amounts | Half-even | Half-up (away from zero) | Reg. 1103/97 art. 5 and what finance readers expect on single shown figures; half-even's bias advantage matters only when rounded values are summed again, which this design never does (it sums micro-USD first) |
| Session limits | Idle 7 days, absolute 30 days default | Absolute 7 days default (1 h to 30 days), idle min(30 days, absolute) | 800-63B-4 sets the AAL1 ceiling at 30 days, not the default; 7 days bounds a stolen refresh token four times tighter. Either meets ASVS 7.3.2 |
| Security and admin record retention | 400 days, single `audit_retention_days` for the rest | Security 365 days, usage 90 days, spend totals 400 days | Both exceed PCI's 12 months; the numbers can be reconciled (400 days for security records also works) |

## Could not verify

- PCI DSS v4.0.1, ISO/IEC 27001/27002/42001 and SOC 2 texts are paywalled or
  were read only through secondary sources; clause numbers are the
  well-known ones. NIS2 Implementing Regulation Annex 3.2 items (j), (l) and
  3.2.7 were not confirmed (EUR-Lex HTML wouldn't load).
- Not re-fetched: RFC 3339, 4180, 5424, 5425, 9421, 9530, CloudEvents
  1.0.2, W3C Trace Context, GitHub/Stripe/Slack signing details, Splunk HEC,
  Elastic, Datadog and Sentinel ingestion, IAS 21, BetrVG, Breyer, EDPB
  WP248.
- Whether Slack's incoming webhooks ignore unknown top-level keys beside
  `text` (assumed; test it).
- ISO 4217 minor units were not read from SIX's own list.
- The Digital Omnibus's changes to AI Act articles 12 and 26 were not read
  article by article; only the section-level postponement.
- OTel GenAI conventions are Development and moved repositories in
  November 2026; names may change again before release 1 ships.
