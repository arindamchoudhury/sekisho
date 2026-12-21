# Plan 6 (audit and alerts): ACH, Obot and the standards

Research for plan 6, written 2026-12-21 under `.claude/CLAUDE.md` rule 7.
Private note: never link it from `docs/` or the README. Everything below
marked "recommend" is a proposal for the plan author; once chosen it is
**(our call)** unless the owner decides it (rules 5 and 6).

It builds on, and does not repeat: `coding-tool-attribution.md` (D226-D230),
`mcp-a2a-ach-obot-standards.md` (D262, D274-D277),
`agent-harness-policies.md` (D284-D287), `plan-5b-agents-ach-obot.md`.

## Sources read

| Source | Version read |
|---|---|
| ACH (`ackstorm/ach`), local clone, read only | `main` `7762b4b` (2026-12-19, v1.4.3) |
| Obot (`obot-platform/obot`), local clone, read only | `main` `2b9c255a0` (2026-12-20) |
| agentgateway | v1.8.1 at its tag (Sekisho's pin, fork `1.8.1-2`) |
| OpenTelemetry GenAI and MCP conventions | `open-telemetry/semantic-conventions-genai` `main` `2c35770e` (2026-12-19); all *Development* status. The GenAI pages moved there from the main semconv repo |
| OTLP specification | 1.12.0 (`otlp.md`) |
| FOCUS | **1.5, ratified 2026-12-03** (tag `v1.5`, `09d09ab0`, announced 2026-12-10); 1.4 was ratified 2026-06-04 |
| Standard Webhooks | spec on `main` (headers, signing, retries, security) |
| Stripe webhooks | docs (signatures, tolerance, retries) |
| GitHub webhooks | from knowledge, not fetched this session: `X-Hub-Signature-256` (HMAC-SHA256 hex of the body, no timestamp), `X-GitHub-Delivery` GUID, no automatic retry, 10 s timeout |
| NIST SP 800-63B-4 | `pages.nist.gov/800-63-4/sp800-63b.html`, reauthentication per AAL |
| OWASP ASVS | 5.0.0, V7 Session Management |

Sekisho today (for orientation): no audit tables in migrations 0001-0025;
refusals are logged at debug only (`crates/sekisho-hooks/src/authz.rs:194`)
while the server log is fixed at INFO (`crates/sekisho-server/src/main.rs:849-852`);
sessions end only after 30 idle days (`crates/sekisho-store/src/sessions.rs`,
`SESSION_IDLE`); spend is charged in the rate-limit hook
(`crates/sekisho-hooks/src/ratelimit.rs:428`, `sekisho-store/src/budgets.rs:315`);
`catalog_quarantines` rows cascade away with their entry (migration 0009),
so the audit must copy quarantine history, not reference it.

---

## 1. What is recorded, and how

### ACH (`7762b4b`)

- One closed vocabulary of actions and outcomes in Go:
  `internal/audit/events.go` (actions such as `platform.ek.create|revoke|suspend|resume|budget|exchange`,
  `platform.admin.*`, `platform.subscription.login|logout`, `content.get`;
  outcomes include refusal reasons: `not_admin`, `invalid_token`,
  `key_suspended`, `rate_limited`, `idp_refused`).
- Record shape, `internal/audit/emit.go:228-340`: action, outcome, actor
  `<ns>/<email>`, request ID `req_<ulid>`, key ID, target, environment,
  source IP (first `X-Forwarded-For` hop, spoofable), User-Agent, route,
  free-form `Extra`. No scrubbing: caller discipline; raw error strings
  are kept out by convention.
- Storage: none. `internal/audit/handler.go:438-443` writes slog JSON to
  stdout with `audit=true`; `docs/platform/collect-audit-events.md` ships
  it to Loki through Alloy, retention by Loki `retention_stream`.
  Delivery is only as reliable as log collection.
- Model, tool and agent calls: a LiteLLM callback
  (`examples/litellm/ach_audit.py`) writes `litellm.model.call|tool.call|agent.call`
  with outcome `success|guardrail_blocked|failed`, key, environment,
  `mcp.tool`, prompt/completion tokens, cost in USD, trace ID. It copies
  only named fields and takes identity from the authenticated key. It does
  not read an MCP result's `isError`.
- Gaps (`docs/reference/audit-events.md`): refusals by the forwarder write
  no audit line; admin changes have no before/after; tokens and bodies are
  never recorded.
- Querying: no API in the open-source part. EE
  (`ee/observability/evidence/traces.go`) reads Langfuse's ClickHouse with
  an offset cursor (max 50, line 319) and per-user scoping.

### Obot (`2b9c255a0`)

- **Admin audit**: `pkg/gateway/types/adminauditevent.go:63-86`: ID,
  time, actor (user ID, `system` or `agent:<id>`), action, resource kind
  and ID, parent ID, `Details` JSON (never a secret). Append-only, outlives
  its resource. Written **in the same transaction** as the change
  (`pkg/gateway/client/adminaudit.go:68-113`; best-effort and logged at
  error where the change lives elsewhere). Covers only agents, API keys,
  virtual MCP servers, profiles, access policies and delegations, not every
  admin change, and has no systematic before/after.
- **LLM audit**: `pkg/gateway/types/llmauditlog.go:16-90`: user, principal
  kind and ID, on-behalf-of, API key ID and a name snapshot, requested and
  served provider/model, fallback, reasoning effort, path, method,
  redacted headers, **request and response bodies** (optionally encrypted),
  response ID and status, outcome `success|canceled|error`, error, input,
  output, cache-read, cache-write and reasoning tokens, spend (float64 USD),
  request ID, raw User-Agent, client session ID, client IP, guardrail
  findings; about fourteen `(column, created_at)` indexes. Writes are
  batched (100, buffer 300) and **dropped with a warning when the buffer
  is full** (`pkg/gateway/client/llmauditlog.go:20-100`). Header redaction
  by name pattern (`pkg/gateway/server/llmaudit.go:60-92`). Session ID from
  `X-Claude-Code-Session-Id`, Responses `client_metadata.session_id`, or
  Anthropic `metadata.user_id` (`llmaudit.go:246-280`).
- **MCP audit**: `pkg/gateway/types/mcpauditlog.go:22-125`: principal,
  API key, client IP, client name/version from `initialize`, call type and
  identifier, bodies (deduplicated, zstd, encrypted), response status,
  error, duration, session, request ID, User-Agent. A legacy `APIKey`
  field could hold a bearer token: a past mistake that typed fields avoid.
  Outcome by HTTP status only (`pkg/auditlog/presenter.go:50-62`:
  401/403 denied, 408/504 timeout, other >= 400 failure); a tool result
  with `isError: true` is not read, so a server's 401 wrapped in a 200
  (Sekisho's D262 case) counts as success.

### Standards

- OTel MCP conventions (`docs/mcp`): `error.type` is the JSON-RPC error
  code when there is one, the HTTP status when there is no JSON-RPC code,
  and `_OTHER` for a `CallToolResult` with `isError: true`. `rpc.status_code`,
  `jsonrpc.request.id`, `mcp.session.id` link records.
- ASVS 5.0 V16 (logging) asks for who/what/when/where/outcome, no secrets,
  and logs protected from tampering; covered by the design below.

### Recommend for Sekisho

1. **One store, typed columns, written by Sekisho.** PostgreSQL tables per
   family, not one JSON blob: `audit_calls` (model, MCP tool, agent calls),
   `audit_decisions` (refusals with reason), `audit_admin` (admin changes),
   `audit_account` (D274/D275 account events). Shared columns: `id`
   (UUIDv7 or bigint identity), `occurred_at`, `request_id`, actor kind
   (`person|agent|system`), person ID, agent ID, acting person for `--as`
   (D342), environment ID and name snapshot, key ID and name snapshot,
   client address (D277), User-Agent (<= 256 chars), coding tool name and
   version, tool session (D229). Names are snapshotted because the person,
   key or environment may be deleted later; like Obot's admin audit, rows
   outlive their subjects (no foreign keys with cascade).
2. **Never tokens or content, by construction.** Only typed fields are
   written; no header or body copies to redact. This beats Obot's redaction
   list (which once let a bearer token into `MCPFields.APIKey`) and matches
   design 9.11. Admin before/after is built from the resource's public view
   type, which already omits secrets; secret fields show `"set"`/`"changed"`.
3. **Model calls from the hooks, not from the gateway's telemetry.** The
   rate-limit hook already has usage, cost and payer, and `extAuthz` has
   identity and the tool fields. Write the call record there, beside the
   spend charge, with four token counts and four spend figures (input,
   output, cache read, cache write; null, not zero, where the provider
   gives no cache counts, as design 9.6 says). Sekisho is the authority on
   identity and cost; telemetry only adds latency and response details
   (section 2).
4. **MCP status as the server gave it.** Store the HTTP status Sekisho saw
   from the server, the JSON-RPC error code if any, and `tool_error`
   (`isError`) separately; derive `outcome` (`ok|refused|denied_by_server|error|timeout`)
   and `error.type` per the OTel MCP rule. A server's 401/403 that reached
   the client as a 200 tool error (D262) is recorded with the server's
   status, so the audit shows it.
5. **Agent calls once, in `admit` (D106)**, with caller, agent, the
   delegating person for `--as`, and the key's creator for agent keys.
6. **Admin changes in the same transaction** as the change (Obot's good
   pattern), for every admin API write, not Obot's subset: action,
   resource kind and ID, before, after. A failed audit insert fails the
   change. Quarantine and lift (D177) are admin changes recorded with the
   entry's name and source, since the quarantine row cascades away.
7. **Refusals always recorded** (M3), with a closed reason enum shared
   with the error bodies (e.g. `no_access`, `budget_exhausted`,
   `key_expired`, `model_not_allowed`, `server_quarantined`,
   `scope_beyond_cap`, `invalid_token`). Unauthenticated noise (no
   credential at all) is counted in a metric, not stored per request,
   so a scan cannot fill the table; a presented but bad Sekisho key is
   recorded with its key ID if it parses.
8. **Writes buffered but never silently dropped.** Unlike Obot's dropped
   batches: a bounded queue with batch inserts (`COPY` or multi-row
   insert); when full, the hook waits briefly, then logs at error and
   counts `sekisho_audit_dropped_total`. Admin and account events are
   written synchronously in their transaction and never queued.
9. **Who reads what**: admins all; a person their own records (as actor
   or as the person an agent acted for); environment owners, if plan 7
   adds them, their environments. The audit API is itself audited only
   for exports (who exported what filter), not for every read.

### Risks

- Writing a row per model call in the hook adds database load on the hot
  path; the queue keeps it off the request's latency. Measure at the
  design's scale.
- Snapshotted names keep personal data after a person is offboarded;
  retention (section 7) bounds it, and the docs must say so.

---

## 2. OpenTelemetry: receiver, attributes

### ACH

- `internal/forwarder/proxy/otel.go`: an OTLP/HTTP **metrics** relay only:
  `POST /otel/v1/metrics`, protobuf or JSON, 4 MiB cap (413), requires an
  ACH credential (401), stamps `user.email`, `user.groups`,
  `ach.environment` on the resource and every data point, and drops forged
  spellings by folding keys (`user_email` and the like). Forwards
  protobuf; maps backend 429/503 through, else 502. Stores nothing. Logs
  and traces are not relayed (`docs/platform/collect-tool-metrics.md`).

### Obot

- `pkg/otel/otel.go`: an exporter only, configured by the standard
  `OTEL_EXPORTER_OTLP_*` variables through `autoexport`, `service.name`
  `obot`; no `gen_ai` attributes, no receiver.

### agentgateway v1.8.1

- Tracing (`otlpEndpoint`, `otlpProtocol`, path default `/v1/traces`)
  and **OTLP access logs** (`accessLog.otlp`: gRPC by default or HTTP,
  CEL `filter`, its own `fields`): one log record per request.
- Emits older GenAI names: `gen_ai.usage.cache_creation.input_tokens`,
  `gen_ai.usage.reasoning_tokens`, and a non-standard `gen_ai.usage.cost`;
  current ones for `gen_ai.request.model`, `gen_ai.provider.name`,
  `gen_ai.operation.name`, `gen_ai.response.model`, `gen_ai.tool.name`,
  `gen_ai.usage.cache_read.input_tokens`, `mcp.method.name`,
  `mcp.session.id`. Tool arguments and results are off by default.
- Also has a database request-log sink (`accessLog.database`, tables
  `request_logs`, `request_log_payloads`, no retention) and a Postgres
  budget store. Sekisho should not use either: no identity from Sekisho,
  no retention, and payloads.

### Standards

- **GenAI conventions** (Development): span `{gen_ai.operation.name} {gen_ai.request.model}`;
  required `gen_ai.operation.name`, `gen_ai.provider.name` (values such as
  `anthropic`, `aws.bedrock`, `azure.ai.openai`, `gcp.gemini`,
  `gcp.vertex_ai`, `openai`, `mistral`, `deepseek`, `x_ai`, `groq`,
  `ollama`); conditionally `error.type`, `gen_ai.conversation.id`,
  `gen_ai.request.model`; recommended `gen_ai.response.id`,
  `gen_ai.response.model`, `gen_ai.response.finish_reasons`,
  `gen_ai.usage.input_tokens` (SHOULD include cached tokens; for Anthropic
  = input + cache read + cache write), `gen_ai.usage.output_tokens`
  (includes reasoning), `gen_ai.usage.cache_read.input_tokens`,
  `gen_ai.usage.cache_write.input_tokens` (renamed from
  `cache_creation`), `gen_ai.usage.reasoning.output_tokens`,
  `gen_ai.conversation.compacted` (boolean; useful for D287).
  Content (`gen_ai.input.messages` and the like) is opt-in. **No standard
  cost attribute.** Tools: `execute_tool {gen_ai.tool.name}`,
  `gen_ai.tool.call.id`; agents: `invoke_agent`, `gen_ai.agent.id|name|version`.
- **MCP conventions**: `{mcp.method.name} {gen_ai.tool.name}`,
  `mcp.method.name` required, `jsonrpc.request.id`, `rpc.status_code`,
  `error.type`, `mcp.session.id`, `mcp.protocol.version`, `client.address`.
- **OTLP 1.12.0**: ports 4317 (gRPC) and 4318 (HTTP); `POST /v1/traces`,
  `/v1/logs`, `/v1/metrics`; protobuf and JSON (receivers MUST ignore
  unknown JSON fields); gzip MUST be supported; success is 200 with empty
  `partial_success`; partly rejected data returns `rejected_*` counts and
  the client MUST NOT retry; retryable only 408/429/502/503/504
  (`Retry-After` honoured); 400 for bad data; gRPC `UNAVAILABLE` with
  `RetryInfo` for throttling, `INVALID_ARGUMENT` for bad data. A size
  limit MUST be enforced, after decompression too, 64 MiB suggested,
  413 over HTTP. The spec does not cover authentication.

### Recommend for Sekisho

1. **Change design 9.11's source of truth**: Sekisho's hooks write the
   call records (section 1, point 3). The OTLP receiver is for
   enrichment only. Joining traces to hook records is fragile (spans
   arrive late, out of order, or not at all), and the hooks already know
   identity and cost.
2. **If enrichment is wanted, take access logs, not traces.**
   agentgateway's `accessLog.otlp` gives one record per request with
   exactly the CEL fields chosen (request ID, latency, response ID,
   finish reasons, served model); traces would need span assembly.
   Join on the request ID that `extAuthz` already sees. A missing log
   leaves the record whole, just without those fields.
3. **Receiver, if built**: OTLP/HTTP only (protobuf, JSON, gzip) on the
   private services listener (`SEKISHO_SERVICES_LISTEN`, 9082), not on
   the public one; agentgateway can send HTTP. gRPC adds a stack for no
   gain here. Sender authentication: the gateway's existing service
   credential (bearer) or listener-level network isolation, refusing
   everything else with 401. Size limit 4 MiB after decompression
   (agentgateway batches are small; ACH chose 4 MiB), 413 above.
   Bounded queue; when full answer 503 with `Retry-After` (never drop
   silently); malformed records go in `partial_success` with a count.
4. **Tools' own telemetry** (design 9.13 line about pointing a tool's
   export at Sekisho): follow ACH: an authenticated metrics relay that
   stamps identity from the Sekisho key and discards any identity
   attributes the tool sent (fold key spellings as ACH does). This is a
   relay to the customer's collector, not audit; consider leaving it to
   release 3 with SIEM streaming (decided, design line 156).
5. **Names**: in the audit API, exports and any OTLP Sekisho emits, use
   the current names: `gen_ai.provider.name`, `gen_ai.request.model`,
   `gen_ai.response.model`, `gen_ai.usage.input_tokens` (the semconv
   total, documented), `gen_ai.usage.cache_read.input_tokens`,
   `gen_ai.usage.cache_write.input_tokens`,
   `gen_ai.usage.reasoning.output_tokens`, `gen_ai.tool.name`,
   `mcp.method.name`, `mcp.session.id`, `gen_ai.conversation.id` for the
   tool session (D229), `gen_ai.agent.id`, `error.type`,
   `user_agent.original` (D230), `client.address`. Cost and Sekisho's own
   fields under `sekisho.*` (`sekisho.cost.usd_micros`,
   `sekisho.environment.id`, `sekisho.key.id`, `sekisho.refusal.reason`).
   Translate agentgateway's old names at the receiver. Since the GenAI
   conventions are Development, pin the semconv commit in the plan and
   name the mapping in one module.

### Risks

- GenAI names will change again before they are stable; one mapping
  module and a pinned commit keep the change small.
- `gen_ai.usage.input_tokens` means different things in providers' own
  usage and in semconv; the audit stores the four parts separately and
  exports the semconv total under its semconv name only.

---

## 3. Filtering, browsing, export, FOCUS

### ACH

- No audit query API outside EE; EE reads Langfuse with an **offset**
  cursor (`ee/observability/evidence/traces.go`, max 50). Export is
  whatever Loki/Grafana offers. No CSV, no FOCUS.

### Obot

- Filters: `IN` lists per field, `Since`/`Until`, **offset pagination
  plus `COUNT`** (`pkg/gateway/client/adminaudit.go:116-157`).
- Export: `pkg/api/handlers/auditlogexport.go` and
  `pkg/controller/handlers/auditlogexport/auditlogexport.go:23-60,235-300,378`:
  one-time and scheduled exports, **JSON Lines** streamed in 10,000-row
  batches to S3/GCS/Azure, file `<name>-<RFC3339>.jsonl`. Scheduled exports
  use an `updated_at` window plus **ID keyset** (`id > AfterID`) and skip
  `COUNT` (`pkg/gateway/client/auditlogexport.go`). No CSV, no FOCUS.

### FOCUS 1.5 (ratified 2026-12-03)

- New in 1.5 and directly useful: `PrincipalId`, `CredentialId` (MUST NOT
  hold an authenticating value), `RequesterDetails` (JSON array of
  `{key: Principal|Credential, value: {Type, Name, ...}}`), and AI model
  billing through `SkuPriceDetails` properties: `ModelDeveloper`,
  `ModelFamily`, `ModelId`, `ModelVersion`, `TokenDirection`
  (`Input|Output`), `TokenCacheAction` (`Read|Write|Uncached|Other`).
- Cost and Usage **mandatory** columns: `BilledCost`, `BillingAccountId`,
  `BillingAccountName`, `BillingCurrency`, `BillingPeriodEnd`,
  `BillingPeriodStart`, `ChargeCategory`, `ChargeClass`,
  `ChargeDescription`, `ChargePeriodEnd`, `ChargePeriodStart`,
  `ContractedCost`, `EffectiveCost`, `HostProviderName`,
  `InvoiceIssuerName`, `ListCost`, `PricingQuantity`, `PricingUnit`,
  `ServiceCategory`, `ServiceName`, `ServiceProviderName`.
- `Tags`: JSON object; user-defined keys unprefixed when there is one
  user scheme; provider-defined tags need a documented prefix; valueless
  tags are `true`; only finalized tags. Custom columns start `x_`
  (PascalCase). Currency ISO 4217. Units such as `Tokens`,
  `1000000 Tokens`. `ServiceCategory` has `AI and Machine Learning`.
- Few providers export above 1.3 yet; consumers that only read 1.2/1.3
  ignore the new columns.

### Recommend for Sekisho

1. **Keyset cursors everywhere**, on `(occurred_at, id)` descending, as an
   opaque base64 cursor that also encodes the filter's hash (a cursor
   reused with another filter is refused). No `COUNT` by default; an
   optional `?count=estimate` from the planner. Page size default 100,
   max 1,000. Offset pagination (both projects' browsing) gets slow and
   skips or repeats rows as new ones arrive.
2. **Filters** from design 9.11 (user, environment, key, model, coding
   tool, server, tool, time) plus outcome and refusal reason, request ID,
   tool session and agent. Every filter is an equality or `IN` on an
   indexed column; time range required for exports, default last 24 h
   for browsing.
3. **Export streamed, not stored**: `GET .../export?format=csv|jsonl|focus`
   streams chunked from a server-side cursor in batches (Obot's 10,000 is
   fine), so memory stays flat. CSV per RFC 4180 with a header row, and
   formula injection neutralised (a cell starting with `=`, `+`, `-`, `@`,
   tab or CR gets a leading `'`), since admins open these in spreadsheets.
   JSON Lines rather than one JSON array (design says "JSON": JSON Lines
   is JSON per line and streams). Cap one export at the time range
   (e.g. 31 days) or a row cap, and record the export in the admin audit.
   Object-storage scheduled exports (Obot) are release 3 (design line 156).
4. **FOCUS 1.5 as the target** (latest ratified when plan 6 is written,
   as design 9.6 asks). One row per spend record **per price part**
   (uncached input, cache read, cache write, output), so
   `SkuPriceDetails.TokenDirection`/`TokenCacheAction` are exact, or
   aggregated per hour/day per (environment, key, model, part) behind a
   `granularity` option. Mapping:
   - `ChargeCategory` `Usage`, `ChargeClass` null, `ChargeFrequency`
     `Usage-Based`;
   - `BilledCost` = `EffectiveCost` = `ListCost` = `ContractedCost` =
     micro-USD / 10^6 as a decimal string (no float), `BillingCurrency`
     `USD` (spend stays USD, CLAUDE.md);
   - `ServiceProviderName` the model's provider (Anthropic, OpenAI...),
     `HostProviderName` where it ran (AWS for Bedrock, Microsoft for Azure,
     or the provider), `InvoiceIssuerName` the provider that bills the
     customer's provider key (Sekisho does not invoice);
   - `ServiceCategory` `AI and Machine Learning`, `ServiceName` the
     provider's model service (e.g. "Claude API", "Amazon Bedrock");
   - `BillingAccountId`/`Name` the install (Sekisho's install ID and
     name), `SubAccountId`/`Name`/`Type` the environment;
   - `ChargePeriodStart/End` the call's hour (or the aggregation window),
     `BillingPeriodStart/End` the calendar month (UTC);
   - `PricingUnit` `1000000 Tokens`, `PricingQuantity` tokens / 10^6,
     `ConsumedUnit` `Tokens`, `ConsumedQuantity` tokens,
     `ListUnitPrice` the per-million price used;
   - `SkuId` `<provider>/<model>`, `SkuPriceId` `<provider>/<model>/<part>[/<tier>]`
     (D285 tiers), `SkuPriceDetails` `{ModelDeveloper, ModelId, TokenDirection, TokenCacheAction}`;
   - `PrincipalId` person or agent ID, `CredentialId` the key's ID
     (never its secret), `RequesterDetails` with types `Person`/`Agent`
     and `Key` and names;
   - `Tags`: the environment's labels **as recorded with the spend**
     (snapshot per record, as plan 6's row says), unprefixed; Sekisho's
     own tags under a documented prefix, `sekisho/`, e.g.
     `sekisho/coding-tool`;
   - custom columns `x_CodingToolName`, `x_CodingToolVersion`,
     `x_ToolSessionId`, `x_RequestId`.
   Unpriced models (plan 6's warning) export cost 0 with
   `x_PriceMissing: true`, never a silent 0.
5. **Units in the API**: money as integer micro-USD in JSON
   (`spend_usd_micros`) plus a display string; never floats (Obot stores
   float64 USD).

### Risks

- Per-part FOCUS rows multiply row counts by up to four; offer the
  aggregated granularity as the default for big ranges.
- FOCUS 1.5's AI properties are new; tools may ignore them. The rows stay
  valid FOCUS without them.

---

## 4. Alerts and webhooks (budgets, quarantine)

### ACH

- No webhooks. Budgets are LiteLLM ceilings with Prometheus alert rules
  only (`docs/using/keys-and-budgets.md`).

### Obot

- No budget or quarantine alerts. Its "webhooks" are MCP validation
  filters (`pkg/mcp/webhookhelper.go`: `WEBHOOK_URL`/`WEBHOOK_SECRET`
  handed to a filter image), not notifications.
- Outbound safety, `pkg/safehttp/client.go:20-240`: blocks loopback,
  private, link-local and cloud metadata addresses in a checking dialer,
  strips `Authorization` on cross-origin redirects, but **honours
  `HTTP(S)_PROXY` from the environment, does not check the proxy, and lets
  a host that does not resolve locally through when a proxy is set**: a
  gap Sekisho avoids.

### Standards

- **Standard Webhooks**: headers `webhook-id` (stable across retries, the
  idempotency key), `webhook-timestamp` (Unix seconds),
  `webhook-signature` (space-separated `v1,<base64>`; several during
  rotation). Signed content `<id>.<timestamp>.<body>`. `v1` = HMAC-SHA256;
  `v1a` (Ed25519) deprecated in favour of `v2a`. Secrets `whsec_` +
  base64 of 24-64 random bytes, one per endpoint. Constant-time compare,
  timestamp tolerance. Payload `{type, timestamp, data}`, under ~20 KB.
  Retries with exponential backoff and jitter over days (example:
  now, 5 s, 5 min, 30 min, 2 h, 5 h, 10 h, 14 h, 20 h, 24 h). 2xx success;
  3xx is failure (no redirects); 410 disables the endpoint; honour
  `Retry-After`; 15-30 s timeout; disable failing endpoints and tell
  someone; SSRF guarded by a filtering proxy or address checks.
- **Stripe**: `Stripe-Signature: t=...,v1=...[,v1=...]`, signed
  `t.body`, 5-minute tolerance, a fresh timestamp and signature per
  retry, retries for 3 days, manual resend for 30 days.
- **GitHub** (from knowledge): `X-Hub-Signature-256` over the body only,
  no timestamp (so replays are not detectable), `X-GitHub-Delivery`,
  manual redelivery only.

### Recommend for Sekisho

1. **Standard Webhooks v1**, not a home-made header. Receivers have
   libraries in every language; the timestamp and ID stop replays, which
   GitHub's scheme lacks.
2. **Secret per endpoint, not per install** (design 9.6 says per-install:
   change it, our call). A per-install secret means every per-environment
   endpoint owner can forge alerts to every other endpoint. Generated by
   Sekisho (`whsec_` + 32 random bytes), shown once, stored encrypted like
   provider keys. **Rotation**: a new secret signs alongside the old one
   (two `v1,` signatures) for an overlap the admin sets (default 24 h),
   then the old one is dropped.
3. **Events**: `budget.threshold_crossed` (50/80/100 % default,
   per design), `budget.exhausted` (hard cap refusal began),
   `budget.reset` optional; `catalog.quarantined`, `catalog.quarantine_lifted`;
   plan 6 may add `model.unpriced` and `model.deprecated` (both on plan
   6's row). Body `{type, timestamp, data}` with `data` as design 9.6
   lists (budget, scope, spend, limit, threshold, reset date), money as
   integer micro-USD and display values, never personal data beyond IDs
   and names already in the admin view. One event per threshold per
   window: record "crossed" in the spend row so a restart does not resend.
4. **Delivery**: through `sekisho-outbound` (D178): https only (plain
   http only with the existing `allow_plain_http` for tests), every
   resolved address checked and pinned, private addresses refused unless
   the admin allows private targets per endpoint, Sekisho's own addresses
   refused, no redirects (3xx = failure), **no proxy** (keep the crate's
   rule: an `HTTPS_PROXY` in the environment is ignored; if a customer
   needs one, add an explicit admin-set proxy whose own address is
   checked, never the environment variable), credentials in URLs refused,
   15 s timeout (lower than the crate's 30 s), response body read capped
   (e.g. 64 KiB, kept 1 KiB in the log).
5. **Retries**: design says "up to an hour". Recommend Standard Webhooks'
   schedule shortened to about a day (now, 5 s, 5 min, 30 min, 2 h, 5 h,
   10 h, 24 h, with +/-10 % jitter), honour `Retry-After` within it, 410
   disables the endpoint. A budget alert that arrives after an hour is
   still useful; one lost in a receiver's maintenance window is not. This
   changes design 9.6: record it.
6. **Delivery log**: table `webhook_deliveries` (endpoint, event ID,
   attempt, time, status, latency, error class, first 1 KiB of response),
   kept with the audit's retention; failed-for-good deliveries are a dead
   letter the admin can resend by hand (Stripe's model). An endpoint
   failing for 24 h is disabled and the admin is told in the UI and the
   audit. Deliveries are queued in PostgreSQL (`FOR UPDATE SKIP LOCKED`),
   so several replicas do not double-send and a restart loses nothing.

7. **Chat tools**: design 9.6 says a chat tool's incoming webhook can
   receive the alerts, but such endpoints expect their own body (e.g.
   `{"text": ...}`) and check no signature, so a Standard Webhooks body
   shows as nothing. Give each endpoint a `format`: `standard` (default,
   signed) or `chat` (a plain `{"text": "..."}` message, still sent with
   the signature headers, which chat tools ignore). The secret in a chat
   URL is the URL itself: store webhook URLs encrypted and show them
   masked.

### Risks

- Admins point a webhook at an internal chat tool on a private address;
  the per-endpoint "allow private" switch covers it, recorded in the
  admin audit.
- Changing the retry window and the secret scope edits design 9.6; both
  are our calls and can still change.

---

## 5. Budgets, prices, cache, currency

### ACH

- LiteLLM ceilings per user, environment and key, post-paid, refused with
  HTTP 422 `budget_exceeded`, USD only, no alerts, no model-scoped budgets
  (`docs/using/keys-and-budgets.md`). `internal/observability/budget.go`
  projects a cycle linearly and shows null, not zero, when unknown.

### Obot

- Budgets per model-access profile (`pkg/gateway/types/llmgatewaybudget.go:19-69`):
  per user or shared, admins exemptable, limits on spend, tokens, input,
  output or requests, windows (`1d`, `6h`, `M`, calendar), **`Models []string`
  (empty = all)**. Checked by summing usage rows over the window per
  request (`pkg/gateway/client/llmgatewaybudget.go:299-319`): no holds, so
  concurrent calls overshoot; no alerts.
- Spend split into input, cache read, cache write, output and thinking
  spends (`pkg/gateway/client/tokenactivity.go:140-170`). No currency or
  exchange-rate support.

### Recommend for Sekisho

1. **Budgets naming models (D307)**: like Obot's `Models` list, but match
   on the catalog's model ID, not the client-sent name, and a call
   charges every budget that names its model plus every unscoped one in
   scope (the strictest wins at check time).
2. **Hard caps with a worst-case hold** as D284-D286 already settle
   (prompt bounded by `Content-Length` then the gateway's count, plus the
   largest answer allowed, at the highest rate that applies; held in the
   check's transaction, replaced by the charge, expired after an hour).
   Obot's sum-per-request check overshoots under concurrency; holds do
   not. For the audit: record the hold amount on the refusal
   (`audit_decisions`) and on the call, so "refused although it would
   have fit" can be explained afterwards.
3. **Tiered prices (D285)**: record which tier priced the call
   (`price_tier` column, e.g. `contextOver:200000`) so the audit and
   FOCUS (`SkuPriceId`) explain the figure.
4. **Cache spend and the cache-rebuild report (D180)**: the four parts
   are stored separately per call (section 1); the report sums cache-write
   spend after gaps longer than the cache life (5 min or 1 h) per tool
   session, and uses `gen_ai.conversation.compacted` or the tool session
   change where available. Providers without cache counts show "no figure",
   not 0 (design 9.6; ACH's null-not-zero).
5. **Per-tool attribution (D226-D230)**: the coding tool and version on
   every call record and spend row; report spend by tool from the call
   table, not by adding a dimension to `spend` counters.
6. **Display currency** (neither project has it). Design 9.6 already
   decides the model (2026-11-10): budgets are kept in the display
   currency, spend stays USD and is converted with the current rate at
   every check and display, and a rate change moves each budget's USD
   equivalent. Plan 6 settles only changing the currency and rounding.
   Recommend:
   - store a budget's limit as an integer in the currency's **minor unit**
     (ISO 4217 exponent: 0 for JPY, 2 for EUR) plus the currency code; the
     rate as an exact decimal (`numeric`, e.g. `0.92` display units per
     USD) with who set it and when (an admin change, audited);
   - at check time compare in micro-USD: `limit_minor / 10^exp / rate`
     rounded **down** to whole micro-USD, so rounding never lets spend
     pass the cap; for display, round spend half-even to the minor unit
     and label converted figures "at rate R set on D";
   - webhooks and 402 bodies carry both the USD micro figures and the
     display amounts with the rate used, so a receiver can check them;
   - changing the display currency itself: refuse while budgets exist in
     the old currency unless the admin converts them all in one
     transaction at a rate they confirm (each budget's before/after in the
     admin audit);
   - exports stay USD (FOCUS `BillingCurrency` USD); FOCUS has no column
     for an internal display rate, so add `x_DisplayCurrency` and
     `x_DisplayRate` only if asked.

### Risks

- With the decided model a rate update can push a running budget over
  its cap at once (its USD equivalent shrinks); the rate screen should
  show which budgets a new rate would exhaust before saving.
- The worst-case hold can refuse calls a soft budget would allow near the
  cap; the 402 body should say "would exceed" with the hold amount.

---

## 6. Log level, refusals, sessions

### ACH

- Log level: platform API and forwarder use slog with default options
  (INFO, fixed); the operator has zap flags (`--zap-log-level`,
  `cmd/ach/cmd/operator.go:101,138,166`).
- Sessions: console sessions have an absolute life equal to the refresh
  TTL and are revalidated every access TTL
  (`internal/platformapi/auth/console_session.go:22-28`); but OAuth
  refresh rotation re-puts the session with a fresh TTL
  (`internal/platformapi/auth/oauth_token.go:470-495`), so CLI and tool
  sessions slide with no absolute bound. `ACH_OAUTH_REFRESH_TTL` defaults
  to 720 h, minimum 1 h (`cmd/ach/cmd/platform_api.go:145,234`). Revoking
  bumps a session generation (`oauth_store.go:192-201`).

### Obot

- Log level: `logger/log.go` keeps a slog `LevelVar` with `SetLevel` and
  text or JSON output; a `--debug` flag (`pkg/cli/root.go:18`);
  `OBOT_SERVER_LLM_GATEWAY_LOG_LEVEL` defaults to `warn`
  (`pkg/services/config.go:151-156`).
- Sessions: local-auth sessions last 7 days, fixed
  (`pkg/localauth/provider.go:46`); recovery 1 h
  (`pkg/recovery/service.go:26`).

### Standards

- **SP 800-63B-4** reauthentication: an overall timeout SHALL be set at
  every AAL: AAL1 SHOULD be no more than 30 days (inactivity optional),
  AAL2 SHOULD be no more than 24 h with inactivity SHOULD be no more than
  1 h, AAL3 SHALL be no more than 12 h with inactivity SHOULD be no more
  than 15 min (sections 2.1.3, 2.2.3, 2.3.3).
- **ASVS 5.0**: 7.3.1 inactivity timeout and 7.3.2 absolute maximum
  session lifetime (L2), 7.1.1 both documented (L2), 7.4.1 terminated
  sessions unusable (L1), 7.4.2 all sessions end when the account is
  disabled or deleted (L1; Sekisho's offboarding does this).

### Recommend for Sekisho

1. **Log level a setting**: `SEKISHO_LOG` with `tracing_subscriber`'s
   `EnvFilter` syntax (default `info`), plus `SEKISHO_LOG_FORMAT=json|text`.
   Refusals stop depending on it: they go to `audit_decisions`
   (section 1) and are also logged at `info` with reason and request ID,
   no key or token.
2. **Absolute session lifetime (M4)**: add `absolute_expires_at` set at
   sign-in and never moved by refresh; a refresh past it fails and the
   tool signs in again. Settings `SEKISHO_SESSION_IDLE` (default 30 days
   today; recommend 7 days) and `SEKISHO_SESSION_MAX` (default 30 days,
   AAL1's ceiling, since Sekisho does not know which factors Dex's
   upstream used). Document both (ASVS 7.1.1). Sessions that exist at the
   upgrade get `created_at + max` so none outlive the new rule.
   Delegated `--as` tokens (D342) and MCP tokens end at their session's
   absolute end. Unlike ACH, the absolute bound covers CLI and tool
   sessions, not only the console.
3. Session end and sign-in are account events in the audit (D274 family),
   so the absolute expiry shows as "session ended: max lifetime".

### Risks

- A 30-day absolute life makes every coding tool sign in again monthly;
  the CLI should refresh the browser flow cleanly, and the docs say why.

---

## 7. Retention and deletion at scale

### ACH

- No database: Loki's `retention_stream` (e.g. one year) per
  `docs/platform/collect-audit-events.md`.

### Obot

- `pkg/gateway/client/retention.go`: a cleanup loop each interval; MCP and
  LLM retention in days (default 90, `pkg/services/config.go:151-156`),
  entitlements may override, admin events and revoked keys kept for the
  larger of both, 0 keeps forever. Deletes in batches:
  `DELETE ... WHERE id IN (SELECT id ... WHERE created_at < ? LIMIT ?)`
  (`pkg/gateway/client/adminaudit.go:161-179`, `llmauditlog.go:433-452`).
  Fine at small scale; at tens of millions of rows it leaves bloat for
  vacuum and competes with inserts.

### Recommend for Sekisho

1. **Native range partitions by month on `occurred_at`** for
   `audit_calls` and `audit_decisions` (the high-volume tables); retention
   drops whole partitions (`DETACH PARTITION ... CONCURRENTLY`, then
   `DROP`), which is instant and leaves no bloat. A background job creates
   the next two months ahead and drops those wholly past retention. No
   `pg_partman` dependency: a few lines of SQL in Sekisho.
   Retention granularity is then a month: a 90-day setting keeps 90-120
   days; document "at least N days".
2. **Admin and account events** (low volume) are not partitioned; kept
   longer (default 400 days, our call, since they are evidence of who had
   access) and deleted in batches by `id` like Obot.
3. **Indexes per partition**: btree `(occurred_at DESC, id DESC)` for the
   keyset order, and btree `(person_id, occurred_at DESC, id DESC)`,
   `(environment_id, ...)`, `(key_id, ...)`, `(model, ...)` for the filters
   that matter; BRIN on `occurred_at` is a cheap extra for time-range
   scans in large partitions, but the btree serves the cursor. Keep the
   index set small: Obot's fourteen composite indexes slow every insert.
   Primary key `(occurred_at, id)` because partition keys must be in it.
4. **Retention setting**: `audit_retention_days` (default 90, design
   9.11), minimum 7, 0 not allowed (forever would grow without bound;
   admins who need forever export). A change is an admin change, audited.
5. **Scale check in the plan**: tens of millions of rows per month means
   hundreds of inserts a second at peak; measure batch insert throughput
   and a filtered keyset page on a 50 M-row partition set in WSL2 before
   calling it done.

### Risks

- Partition maintenance must run even if the server was down at month
  end; create ahead and refuse to start if the current month's partition
  is missing and cannot be made.
- Moving to partitions later is a rewrite; do it in plan 6's first
  migration.

---

## Decisions for the plan author to record

| Proposal | Changes | Kind |
|---|---|---|
| Call records written by Sekisho's hooks; OTLP only enriches, via access logs not traces | design 9.11 first bullet | our call |
| No content, no tokens, typed columns; names snapshotted | design 9.11 | our call |
| MCP outcome from the server's status, JSON-RPC code and `isError` kept apart (OTel rule) | 9.11, D262 | our call |
| Every refusal recorded with a closed reason; `SEKISHO_LOG` | M3 | our call |
| Admin changes in the same transaction, before/after from public views | 9.11 | our call |
| Keyset cursor, streamed CSV/JSON Lines/FOCUS, CSV formula guard | 9.11 | our call |
| FOCUS 1.5 target, one row per price part, mapping above | 9.6 | our call |
| Standard Webhooks v1, **per-endpoint** secrets with rotation | 9.6 says per-install | our call, change |
| Retries about 24 h, not 1 h; delivery log; auto-disable | 9.6 says up to an hour | our call, change |
| Webhooks via `sekisho-outbound`, no environment proxy, 15 s | D178 | our call |
| Display currency: limits in minor units, exact decimal rate, check rounds down, display half-even, currency change converts all budgets in one audited step | 9.6 (model decided; rounding and currency change our call) | our call |
| Absolute session lifetime, defaults idle 7 d / max 30 d | M4 | owner may want to set defaults |
| Monthly partitions for call and decision records; admin/account events 400 days | 9.11 retention | our call |
