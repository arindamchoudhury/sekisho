# Plan 6 research: agentgateway v1.8.1 telemetry, the hooks, and the codebase as built

Private note (2026-12-21). Never linked from `docs/`. Written for plan 6
("Audit and alerts", plans index row 6). agentgateway was read at `v1.8.1`
(`b22a72a0`) with `git show`/`git grep` in `C:\Users\arind\Projects\agentgateway`
(checkout untouched); the fork's branch `sekisho/v1.8.1` (head `ac3c24da`)
changes nothing in telemetry, ext_authz, rate limiting or the catalog (its five
commits: config watch, MCP `Host`, CI twice, #4670 TLS). Sekisho was read at
`c6b8aad`. Nothing was built or run.

Legend: **[code]** read in source at the tag; **[docs]** only in the config
schema's descriptions, `schema/cel.json` or upstream docs; **[SDK docs]** the
OpenTelemetry Rust SDK's documented defaults, not read here (the registry
source isn't on this machine); **[exp]** needs an experiment.

---

## Part A. agentgateway v1.8.1

### A1. OpenTelemetry export

**Two ways to configure tracing.**

- `config.tracing` (`RawTracing`): `otlpEndpoint`, `headers`, `otlpProtocol`
  (`grpc` default, or `http`), `path` (default `/v1/traces`), `fields`
  (`add`/`remove`, CEL), `randomSampling`, `clientSampling`. It is parsed into
  `trc::DeprecatedConfig` (`crates/agentgateway/src/config.rs:503-560`)
  **[code]**: the name says it is the deprecated form. The endpoint may also
  come from `OTLP_ENDPOINT`, `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` or
  `OTEL_EXPORTER_OTLP_ENDPOINT` (config.rs:513) **[code]**.
- The frontend policy `frontendPolicies.tracing` (`TracingConfig`): a target
  (`host`, `service` or `backend`) with backend `policies` (TLS, auth),
  `attributes` (name → CEL), `resources` (name → CEL, e.g. `service.name`),
  `remove`, `randomSampling`, `clientSampling`, `parentNotSampled`, `filter`
  (CEL, keep semantics), `path`, `protocol` (default `grpc`). This is the
  current form; `httpproxy.rs:1487-1530` builds the tracer from it per request
  **[code]**.

**Sampling (verified, and important for audit).** `TraceSampler::trace_sampled`
(`telemetry/log.rs:544-577`) **[code]**: with no incoming `traceparent`,
`randomSampling` decides and **defaults to false**; with a sampled
`traceparent` (`-01`), `clientSampling` decides, default true; with an
unsampled one (`-00`), `parentNotSampled` decides, **default false**. So by
default nothing is traced, and even with `randomSampling: true` **a client
that sends `traceparent: 00-…-00` opts its request out of the trace** unless
`parentNotSampled: true` is set. `parentNotSampled` exists only on the
frontend policy, not on `config.tracing`.

**Export pipeline.** One span per request, emitted when the request's
`DropOnLog` drops, i.e. **at the end of the request** (for a stream, when the
stream ends) (`log.rs` `impl Drop for DropOnLog`, `trc.rs` `Tracer::send`)
**[code]**. Kind `Server`; name `span.name` from `fields.add`, else the MCP
method, else `"<METHOD> <path match>"`; status error on a gateway error or a
5xx, with `error.type` (`trc.rs` `request_span_status`) **[code]**. Child spans
(MCP upstream calls, outbound policy calls) are buffered on the request and
flushed with it (`log.rs` after `t.send`) **[code]**. Spans go through the SDK's
`BatchSpanProcessor` (`trc.rs` `new_trace_processor`) **[code]**; its defaults
(queue 2,048 spans, batches of 512, every 5 s, **spans dropped when the queue
is full**, `OTEL_BSP_*` env vars) are **[SDK docs]**, opentelemetry 0.33.1
(agentgateway's `Cargo.lock`). The gRPC exporter is agentgateway's own
`PolicyGrpcSpanExporter` (`trc.rs:363-450`): one `export` call per batch, **no
retry** on failure **[code]**; the HTTP exporter is `opentelemetry_otlp`'s
with agentgateway's client (retry behaviour **[SDK docs]**, unverified). The
queue is in memory: a crash or kill loses it.

**What a span carries by default** (`log.rs` attribute list built in
`Drop for DropOnLog`, about lines 1940-2160) **[code]**:

- every request: `gateway`, `listener`, `route`, `route_rule`, `endpoint`,
  `src.addr`, `src.identity`, `http.method`, `http.host`, `http.path`,
  `http.version`, `http.status`, `grpc.status`, `tls.sni`, `trace.id`,
  `span.id`, `jwt.sub`, `protocol`, `retry.attempt`, `error`, `reason`,
  `duration`; plus OTel HTTP semconv attributes (`HttpSemconvAttributes`);
  `connection.id`/`request.id` only at DEBUG;
- LLM (OTel GenAI semconv v1.40.0): `gen_ai.operation.name`,
  `gen_ai.provider.name`, `gen_ai.request.model`, `gen_ai.response.model`,
  `gen_ai.response.id`, `gen_ai.response.finish_reasons`,
  `gen_ai.usage.input_tokens`, `gen_ai.usage.cache_creation.input_tokens`,
  `gen_ai.usage.cache_read.input_tokens`, `gen_ai.usage.output_tokens`,
  `gen_ai.usage.reasoning_tokens`, image/audio counts, `gen_ai.request.*`
  params (temperature, top_p, max_tokens, seed, penalties, …),
  `agw.ai.original_model`, `agw.ai.time_to_first_token`,
  `agw.ai.time_per_output_token`, `agw.ai.usage.cost.total`, and on traces
  only `agw.ai.usage.cost.{input,output,cache_read,cache_write,reasoning,…}`
  and `…cache_write_details.1h|12h`. **The cost is agentgateway's catalog
  cost, never Sekisho's admin-priced cost**;
- MCP: `mcp.method.name`, `mcp.target`, `mcp.resource.type`,
  `mcp.resource.uri`, `gen_ai.tool.name` (the tool for `tools/call`),
  `gen_ai.prompt.name`, `mcp.session.id`, `mcp.error.code`,
  `mcp.error.message`;
- A2A: `a2a.method`, `a2a.response.outcome`, `a2a.response.error_code`,
  `a2a.result.kind`, `a2a.task.state`, `a2a.context.id`. There is no `a2a`
  CEL variable (none in `schema/cel.json`), so A2A fields come only from these
  built-in attributes.

**Adding attributes with CEL.** `attributes` (policy) or `fields.add`
(deprecated form) map a name to a CEL expression evaluated at the end of the
request against the full context (`CelLoggingExecutor`, `log.rs:581-830`)
**[code]**. Fields available (`schema/cel.json` at v1.8.1) **[docs]**:
`request.*` (method, path, headers, body/bodyPrefix if buffered, startTime,
endTime, `request.agent.session`), `response.*` (code, headers, body),
`proxy.error.*`, `source.address`/`port`/`rawAddress`, `jwt.*`, `apiKey.*`,
`llm.*` (requestModel, originalModel, responseModel, provider, inputTokens,
cachedInputTokens, cacheCreationInputTokens, outputTokens, reasoningTokens,
**`serviceTier`**, timeToFirstToken, `llm.cost.*` incl.
`cacheWriteDetails.1h`, **`llm.costRates.*`** = effective catalog rates after
tier selection, **`llm.model.*`** incl. `status` (`deprecated`), `limits`),
`mcp.*` (methodName, sessionId, `mcp.tool.name`, `mcp.tool.target`,
`mcp.tool.error`, `mcp.tool.result`, params/result), `backend.name/type`,
**`extauthz.*`** (the hook's metadata), **`extproc.*`** (ext_proc dynamic
metadata), **`metadata.*`** (transformation metadata, e.g. Sekisho's
`metadata.sekisho_env`), `upstreamCalls`.

**Logs and metrics over OTLP.**

- Access logs: yes. `frontendPolicies.accessLog.otlp` (`OtlpLoggingConfig`:
  target, `policies`, `filter`, `fields`, `protocol`, `path`) exports one OTLP
  log record per request through `SdkLoggerProvider::with_batch_exporter`
  (`log.rs:2690-2760`, emit at `log.rs:2337-2355`) **[code]**. **OTLP access
  logs are not sampled** (only the CEL `filter`), unlike spans. Same batch
  queue limits and drop-when-full **[SDK docs]**; the gRPC log exporter is
  again agentgateway's own, single attempt **[code]**.
- Metrics: no OTLP metrics exporter in v1.8.1 (no `MetricExporter` in
  `crates/agentgateway/src`) **[code]**; metrics are Prometheus on `statsAddr`
  (`gen_ai_*` histograms and counters with cost and token usage, labelled by
  provider and model; `metrics.fields.add` adds unbounded CEL labels).
- New in v1.8 and easy to miss: a **request log database**
  (`config.database` / `config.logging.database`, Postgres or SQLite; table
  `request_logs` with `gen_ai_*`, tokens, cost, `agentgateway_user`,
  `agentgateway_group`, `user_agent_name`, `attributes_json` JSONB, optional
  prompt/completion payload table; `config.standardAttributes.user|group|session`
  CEL) (`telemetry/log_store*.rs`, migrations `0001`–`0003`) **[code]**. Writes
  go through an **unbounded** channel to a worker that batches up to 16,384
  rows; **a failed batch is logged and dropped** (`flush_log_store_batch`)
  **[code]**. Not recommended for Sekisho (see A3).

### A2. What `extAuthz` and `ext_proc` can hand the gateway

- **`extAuthz` (HTTP mode, as Sekisho uses it):** `includeRequestHeaders`
  names what the hook receives; unset means only `Authorization` for HTTP
  (all headers for gRPC) (`http/ext_authz.rs:196-199`, 400-428) **[code]**.
  `protocol.http.addRequestHeaders` sets hook-request headers from CEL,
  overwriting client copies (Sekisho uses it for `x-sekisho-env` and
  `x-sekisho-model`). `protocol.http.metadata` turns the hook's **response
  headers** into `extauthz.<name>`, readable by every later policy, the
  rate-limit descriptors, the access log and span attributes (Sekisho uses
  `extauthz.key`, `extauthz.person`; MCP adds `subject`, `mcp`, `tools`,
  `instructions`; A2A adds `caller`). `includeResponseHeaders` copies hook
  answer headers into the upstream request. Body: `includeRequestBody`
  (`maxRequestBytes`, default 8,192; `allowPartialMessage`; over the limit
  without partial is **413**; partial sends the body cut, size `-1`, and in
  HTTP mode the header `x-envoy-auth-partial-body`) (ext_authz.rs:66-90,
  282-313, 802) **[code]**.
- **`ext_proc`:** receives **all** request headers (no filter in
  `ext_proc/headers.rs` `req_to_header_map`) **[code]**, so Sekisho's stream
  hook already sees `user-agent`, `x-sekisho-tool` and session headers on
  every route (the route transformation that removes `x-sekisho-tool` runs
  after `ext_proc`, `httpproxy.rs:345-360`). Its answer's `dynamic_metadata`
  is `extproc.<key>` in CEL (Sekisho sets `extproc.sekisho_request`, the
  tally ID, `sekisho-hooks/src/extproc.rs:398, 420`).
- **Limits.** Descriptor entries of `remoteRateLimit` are evaluated when the
  request starts, each `cost` at its end; an entry that fails to evaluate
  drops the whole descriptor silently (skill table, proven). So anything known
  only at the end (service tier, effective rates, 1-hour cache writes,
  response model) can reach the charger only as an **integer `cost`**
  expression, e.g. `int(llm.costRates.input * 1000000.0)` or
  `llm.serviceTier == "priority" ? 1 : 0` **[exp]** (not tried; the shape is
  the one Sekisho already uses for `llm.cost.total`). Header values from the
  hook are strings; keep them short (`extauthz.*` reaches every log line if
  added there). `extauthz.*` does not cross the loopback hop of D309 (skill).
- So a span or access-log line can carry Sekisho's attributes by adding CEL
  fields: user `extauthz.person`, key `extauthz.key`, environment
  `metadata.sekisho_env`, model `llm.requestModel`, request ID
  `extproc.sekisho_request` (**the join key with the charger**), MCP server
  `mcp.tool.target`/`mcp.target`, tool `mcp.tool.name`, coding tool (a new
  `extauthz.tool` from a hook response header), session
  `request.agent.session`. **Cost cannot be Sekisho's** there: the gateway
  never learns admin prices.

### A3. Access log fields; spans vs logs vs Sekisho's own hooks

The JSON access log (`config.logging.format: json`, or the `otel` preset) has
the same built-in key/value list as the span (A1), plus `accessLog.add`
CEL fields (so it can carry `extauthz.*`, `extproc.*`, `metadata.*` too)
**[code]**. Stdout goes through a non-blocking writer that is **lossy by
default**: 128,000 buffered lines, then lines are dropped
(`crates/core/src/telemetry/nonblocking.rs`, `NonBlockingBuilder::default`)
**[code]**.

Trade-offs as the source of audit records:

| | OTLP spans | OTLP access logs | agentgateway's request-log DB | Sekisho's hooks writing PostgreSQL |
|---|---|---|---|---|
| Coverage | sampled; default off; client can opt out with `-00` unless `parentNotSampled` | every request passing `filter` | every request passing `filter` | every request that reaches a hook (all model, MCP and A2A requests reach `extAuthz` first) |
| Drops | queue full drops; failed export dropped | same | failed batch dropped; unbounded memory | none if written in the request's transaction or retried (Sekisho already retries charges) |
| When | at request end + up to 5 s batch delay | same | batch | at decision time (refusal/admit) and at charge/stream end |
| Duplicates | MCP's two-gateway hop (D309) gives two spans per call (public and inner route); fan-out (`tools/list`) gives child spans; retries | same | same | one writer per event by construction (admit once, D106; charge once, plan 1c) |
| Ordering | per batch, not global | same | batch | commit order |
| Size | ~60 attributes per span, KB each | similar | JSONB row | only the columns Sekisho needs |
| Trust | anyone who reaches the receiver can send spans unless authenticated (headers on the policy) | same | gateway needs DB credentials | Sekisho's own process |
| Sekisho's cost, refusal reasons, account events, agent tool calls (D106), Sekisho-made client calls | no | no | no | yes |

**Recommendation: Sekisho's hooks record the events directly**, as the audit's
system of record, in PostgreSQL:

- refusals and admissions in `extAuthz` (it already holds the decision,
  `authz.rs:179-195`), the agent call once in `admit` (a2a.rs:130, the log line at 199),
- the model call when the charger settles it (`ratelimit.rs` `handle`,
  `charge_unreported`), which has payer, environment, model, the four counts,
  Sekisho's cost, and the tally's status (`tally.rs:61-64`),
- the MCP call in the stream guard (`mcp_guard.rs` `response_headers`/
  `response_body`), which alone sees the server's real 401/403 behind the
  client's 200 (D262, D309),
- account and admin events where the store or API makes them.

Use OTLP **only for what only the gateway knows**, as optional enrichment
joined on `extproc.sekisho_request`: the gateway's own failures that no hook
sees a response for (unreachable provider, timeout, upstream TLS error;
`tally.status` stays `None`), exact duration and time to first token, the
response model, finish reasons, retry attempts. Prefer **OTLP access logs over
spans** for that (no sampling, no client opt-out); if spans, set
`randomSampling: true` and `parentNotSampled: true`.

What is lost either way:

- Hooks only: the gateway-generated status for requests the gateway ended
  itself (recorded as "no answer" with the duration the hook saw), gateway
  latency figures (hook-side timings are within a millisecond or two but not
  the gateway's), the response model and finish reasons. All are reporting
  niceties, not audit facts.
- OTLP only: completeness (sampling, opt-out, drops, no retry, queue lost on
  restart), Sekisho's price (catalog cost only), refusal reasons (only the
  status), agent calls Sekisho's own client makes (no gateway route sees them,
  D106), account and admin events, the true MCP status (public route logs the
  rewritten 200), plus de-duplication of the D309 hop. And the receiver is a
  new ingress that must authenticate the gateway.

Design 9.11's first bullet says agentgateway exports traces to Sekisho's OTLP
receiver and the plans index row lists an "OTLP receiver". Making the hooks
the source and OTLP optional (or dropping the receiver from release 1, and
letting admins point the gateway at their own collector) changes that text:
record it as a decision (rule 5; the owner's or our call per rule 6).

Not recommended: agentgateway's request-log database. It would give the
gateway a PostgreSQL credential, runs agentgateway's own migrations in that
database, drops failed batches, and has no Sekisho price or reason.

### A4. The hard-cap spike (D284, D285)

**Read from code (v1.8.1), no experiment needed for the order:**
`apply_request_policies` (`httpproxy.rs:235-370`) runs CORS → OIDC → JWT →
basic auth → API key → agentgateway's own `budget` → **`ext_authz`** →
`authorization` → (selects local and remote rate limit) → `buffer` →
**`ext_proc` request phase** → `transformation` → CSRF. Then in
`make_backend_call` the LLM request is parsed and **tokenized**
(`process_llm_request`, `httpproxy.rs:2470+`), and only then
`apply_llm_request_policies` (`httpproxy.rs:613-680`) sends the
**request-side rate-limit call** with `llm_req.input_tokens` (the `tokenize`
count, `ai.tokenize: true` in Sekisho's providers, `render/mod.rs:323`), before
the upstream call. So: extAuthz (hold by bound) → rate-limit start (narrow to
the token count) → provider. The design names v1.8.0; the pin is v1.8.1.

**Linking hold to charge:** extAuthz runs before `ext_proc` assigns the tally
ID, so the hold needs its own ID: the hook answers `x-sekisho-hold`, the
policy maps it to `extauthz.hold`, and a descriptor entry carries it (entries
are evaluated at the start, when `extauthz.*` is set). The rate-limit service
already answers at once and records on a task (`ratelimit.rs:112-125`), so
narrowing adds no latency.

**Requests without `Content-Length`:** HTTP extAuthz gets the header only if
`includeRequestHeaders` names `content-length`; chunked HTTP/1.1 and HTTP/2
requests may have none. Options, simplest first:

1. **Bound by the model's context window** instead of the body: a prompt can't
   exceed `limits.input` or `limits.context` (catalog: 1,062 of 1,141 entries
   carry `limits`; `llm.model.limits` in CEL). worst case = min(bytes from
   `Content-Length`, context limit) × highest input rate + max output ×
   highest output rate. No body read. Models without limits (most
   OpenAI-compatible hosts) need an admin-set context limit, or option 2/3.
2. Refuse a hard-capped request without `Content-Length` (411) — only for
   hard caps, which are opt-in.
3. `includeRequestBody` with no partial (413 over the limit) — buffers whole
   prompts into the hook: the costly fallback the design already names.

**Experiment (smallest that answers all three), one e2e test in WSL2:**
a hard-capped budget on a mock provider; (a) a normal request: assert the hook
saw `content-length`, the rate-limit start carried the same hold ID and the
token count, and the mock received the request after both (timestamps from the
hook's log and the mock); (b) the same body sent chunked
(`Transfer-Encoding: chunked`, no length) and over HTTP/2 prior knowledge (curl
here has no HTTP/2: run in WSL2): record what the hook got and that the
tokenize count still arrives; (c) the existing
`hooks_add_under_5ms_median` loop (200 requests) with and without the hard cap.
The hold is one more PostgreSQL write in the request path (a `SELECT … FOR
UPDATE` on the spend rows plus an insert); expect well under a millisecond in
Docker, but measure: the median target is 5 ms and the suite already sits near
it under load (CLAUDE.local.md flaky list).

### A5. The catalog (v1.7.0 → v1.8.1)

Measured with the files from `git show <tag>:catalog/model-catalog.json`;
Sekisho's copy (`crates/sekisho-core/catalog/agentgateway-v1.8.1.model-catalog.json`)
is byte-identical to v1.8.1's.

- Size: 20 → 23 providers; 920 → 1,141 model entries; 857 → 1,035 priced
  (input and output rates).
- Dropped: **129** entries gone; **133** (provider, model) pairs priced in
  v1.7.0 and not in v1.8.1 (129 gone plus 4 still listed without prices:
  `gpt-image-2` under `openai` and `azure`, two Azure image variants). By
  provider: deepinfra 23, huggingface 22, togetherai 18, openai 11, copilot 11,
  azure 11, mistral 10, aws.bedrock 8, gcp.vertex_ai 8, gcp.gemini 7,
  fireworks 3, xai 1. CLAUDE.local.md and the skill say 137; the count depends
  on what is counted (by entry, by priced pair, or by name across providers):
  the plan should state its method and regenerate the list with a script.
  Re-priced: 111 pairs whose `rates` changed.
- 52 entries are tag-only stubs (`{"tags": ["runtime"]}`, all Bedrock): no
  name, no rates.
- **Deprecated:** `status: "deprecated"` on the model entry (157 in v1.8.1,
  165 in v1.7.0); also `beta` (31), `alpha` (1); absent = GA. Exposed at
  request time as `llm.model.status`.
- **Tiers:** `tiers: [{contextOver?, serviceTier?, rates}]` on 326 models
  (223 tier rows with `contextOver`, 501 with `serviceTier`; a row may have
  both). `serviceTier` values: `standard`, `flex`, `priority`, `reserved`,
  `ultrafast`, `fast`. Selection (`llm/catalog/model.rs:681-693`) **[code]**:
  the last context tier with `context_tokens > contextOver`, then the last
  service-tier row for the reported tier whose `contextOver` passes; the
  service tier's rates **overlay** the context tier's part by part, and parts
  a tier omits keep the base (or context) rate. Context tokens are the input
  plus cache reads and writes (`provisional_usage.context_tokens()`, "sum is
  stable"). The reported tier is normalised per provider
  (`llm/catalog/mod.rs:46-70`; unknown → standard).
- **Cache prices:** in `rates` as `cacheRead` (666 models), `cacheWrite`
  (262), `cacheWriteDetails: {"1h": …}` (179; `12h` also exists in the cost
  type); tiers repeat the same shape. Other rate keys: `inputAudio`,
  `outputAudio`, `perAudioMinute`, `reasoning`.
- Other fields: `limits.{context,input,output}` (output limit for the hard
  cap's default), `modalities`, `capabilities`, `reasoning`, `tags`,
  `endpoints`, `released`.
- Sekisho's parser (`sekisho-core/src/catalog.rs:22-45`) keeps only base
  `input`, `output`, `cacheRead`, `cacheWrite`; it drops `tiers`,
  `cacheWriteDetails`, `status` and `limits`. D285/D286, the deprecation
  warning and the hard cap's output limit all need it to keep them.
- **How admin prices can fall back (for the plan):** per part, admin price ×
  (catalog tier rate ÷ catalog base rate) for that part, the tier chosen as
  agentgateway chooses it; a part the tier omits keeps the admin's price
  (D285). At charge time the ratio can come from the request itself rather
  than Sekisho's copy, via integer cost descriptors on `llm.costRates.*`
  and `llm.serviceTier` **[exp]**; the copy is still needed for estimates of
  streams that end early (D286).

---

## Part B. The codebase as built (`c6b8aad`)

Paths are under `C:\Users\arind\Projects\sekisho\crates\`.

### Audit-like events today (`tracing` target `audit`)

All are log lines only; nothing is stored. Plan 6 turns each into an audit
row (and keeps the log line).

| Where | Event | Plan 6 |
|---|---|---|
| `sekisho-hooks/src/authz.rs:194` | `debug!` "request refused" with path and status, no reason, no who | M3: store each refusal with the reason, person/key when known, tool, address, UA |
| `sekisho-hooks/src/authz.rs:202-225` | `agent_key.used` (agent, key, creator, env) | becomes part of the model/MCP/A2A record (agent + key creator) |
| `sekisho-hooks/src/authz.rs:255-266` | `delegated_token.used` | record; refusals (`delegation_refused`) too (M3) |
| `sekisho-hooks/src/authz.rs:510, 521` | `key_limits.refused` (warn) | refusal record |
| `sekisho-hooks/src/authz.rs:798` | budget check failed (warn) | refusal record (`unavailable`) |
| `sekisho-hooks/src/a2a.rs:130, 199` | `a2a.call` in `admit` (caller, kind, key, env, agent) | the one agent-call record (D106); status added at the end (A2A guard, or `sekisho-mcp/src/tools.rs:964` for Sekisho's own client) |
| `sekisho-auth/src/exchange.rs:250` | `delegated_token.issued` | record; refused exchanges too (M3) |
| `sekisho-mcp/src/probe.rs:94` | `tool_probe.failed` | record |
| `sekisho-mcp/src/refusals.rs:351-358` | `warn_beyond`: a server asked for scopes beyond the cap (D179) | the step-up record the row asks for |
| `sekisho-server/src/api/agents.rs:214, 402, 519, 662, 688` | agent changed, linked, access changed, budget made/deleted | admin-change records with before/after |
| `sekisho-server/src/api/agent_keys.rs:164`, `groups.rs:118` | agent key changed, agent groups changed | same |
| `sekisho-store/src/agent_keys.rs:226, 310, 319, 342` | `agent_key.created`/`rotated`/`revoked` | same |
| `sekisho-store/src/key_limits.rs:226, 381` | `key_limits.refused` | refusal records |
| `sekisho-store/src/tool_grants.rs:620, 629, 779, 910, 964, 1001, 1147` | `tool.first_seen_read_only`, `tool_grant.stale/requested/approved/refused/revoked` | records |

The remaining log-only spend lines in `sekisho-hooks/src/ratelimit.rs`
(`estimate` info at 418, "no price" warnings at 380, 414, "spend not
recorded" warnings at 288-333, retries at 482) become fields of the model-call record (estimated, unpriced).

### Account events (D274, D275), where they happen

- Approving or denying an MCP client: `sekisho-auth/src/consent.rs:391` (`deny`),
  `:408` (`approve`), store `sekisho-store/src/consents.rs:113`
  (`approve_consent`). Record outcome, client name/ID, registration kind,
  redirect.
- Registration: `sekisho-auth/src/registration.rs:152` is today the **only**
  caller of `client_address` (D277).
- Connecting: `sekisho-mcp/src/flow.rs`, store `mcp/connections.rs:385`
  (`save_connection`). Disconnecting by the person:
  `sekisho-mcp/src/connections.rs:79` → store `mcp/connections.rs:510`.
  **Ended by Sekisho:** store `mcp/connections.rs:126` `retire`, called from
  `forget_users` (159, offboarding), `forget_entries_of_source` (180),
  `prune` (231, no environment can use it) and
  `mcp/servers.rs:488` (admin client removed). `retire` deletes rows in bulk
  with no reason: plan 6 passes a reason in and writes one disconnection
  record per row in the same transaction.
- Keys that can use connected accounts: `sekisho-store/src/keys.rs:226, 239`
  (`create_key`, `create_key_with`, `personal_connections`).

### Server log setup

`sekisho-server/src/main.rs:850-852`: `tracing_subscriber::fmt().with_max_level(INFO)`,
fixed, plain text. M3 makes the level a setting: needs `tracing-subscriber`'s
`env-filter` (or a `reload` layer to change it at run time from the stored
setting); its `json` feature for JSON logs if wanted. Both are features of
the locked 0.3.23, not new crates.

### Sessions (M4)

`sekisho-store/src/sessions.rs:27` `SESSION_IDLE = 30 days`; `rotate`
(114-130) moves `idle_expires_at` on every refresh, so a session never ends.
`created_at` exists (46). Plan 6 adds an absolute limit (e.g. `created_at +
N`, checked in `rotate` and by the hooks' session check) and an
`absolute_expires_at` column or a computed check. Note `purge_sign_in_records`
(208-233) deletes sessions 7 days after they end: audit rows must not
reference `sessions` by foreign key.

### Spend, prices and the rate-limit service

- Tables: `budgets` and `spend` (`sekisho-store/migrations/0001_init.sql:67-97`);
  `spend` holds **only totals per budget and window**: there is no per-request
  charge record today, so the cache-rebuild report, spend by tool/model and
  the FOCUS export all need a new per-request table.
- `sekisho-store/src/budgets.rs:259` `applicable_budgets`, `:315` `charge`
  (one upsert per budget, retried; a lost answer can double count), `:368`
  `status`. Plan 6: model-scoped budgets (D307), hard caps and holds (D284),
  display-currency conversion where checked and shown.
- `sekisho-hooks/src/ratelimit.rs`: `handle` (173), `record_start` (229),
  `charge_unreported` (250), `report` (281, descriptor entries), `reported_cost`
  (360), `estimate` (390), `charge_budgets` (428). This is where the
  model-call record is written: payer, env, model, request ID, the four
  counts (`Usage`, `sekisho-core/src/pricing.rs:72`), cost, estimated or
  reported, catalog or admin price.
- Cache counts: `Measure::{Input, CacheRead, CacheWrite, Output, Catalog, Prompt}`
  (`pricing.rs:126-170`), from the descriptors `llm.inputTokens`,
  `llm.cachedInputTokens`, `llm.cacheCreationInputTokens`, `llm.outputTokens`
  (`sekisho-gateway/src/render/mod.rs:228-269`). Input includes cache tokens;
  Sekisho subtracts. No 1-hour-write count: add one (e.g. a cost descriptor on
  `llm.cost.cacheWriteDetails["1h"]`) to tell 1-hour from 5-minute caches.
- Prices: `pricing.rs:53` `ModelPrices`, `:62` `Rates`, `:82` `rates()` (cache
  defaults), `:103` `cost()`; `CacheDefaults::for_model` (26) is where D328's
  Gemini 4 ratios go. `sekisho-core/src/catalog.rs` (see A5).
- Unpriced models: `sekisho-store/src/models.rs:161-180` checks only
  OpenAI-compatible providers; `providers.rs:924-975` likewise. Plan 6 extends
  the check to built-in kinds (`catalog::knows`).
- Stream tallies: `sekisho-hooks/src/tally.rs:44` `STALLED = 1 h` (the hold
  expiry D284 reuses), `:61-64` `Tally.status`, `:226` `set_status`.

### The hooks' config (`sekisho-gateway/src/render/`)

- Model routes: `mod.rs:172-222`. `includeRequestHeaders` is
  `["authorization", "origin"]` (192): **no `x-sekisho-tool`, `user-agent`,
  session headers or `content-length` reach `extAuthz` today**, and no server
  code reads them (grep finds no use of `TOOL_HEADER` or `user-agent` in
  `sekisho-hooks`, `sekisho-server`, `sekisho-store`). Plan 6 adds them (D227)
  and maps the parsed tool/version/session back as `extauthz.*` metadata for
  the descriptors (or reads them in `ext_proc`, which sees all headers).
- MCP public route: `mcp.rs:154-183` (headers: authorization,
  mcp-session-id, mcp-protocol-version, origin, mcp-method, mcp-name).
- A2A: `a2a.rs:90-111` (authorization, origin).
- The client's address on gateway routes: the hooks see agentgateway, not
  the client. Add `addRequestHeaders` `x-sekisho-peer: source.address` and
  pass `x-forwarded-for` in `includeRequestHeaders`, then run
  `sekisho-core/src/client_address.rs:15` with `SEKISHO_TRUSTED_PROXIES`
  (`sekisho-server/src/config.rs:361`, `app.rs:62-64`) in the hook.

### Outbound HTTP for webhooks

`sekisho-outbound/src/lib.rs:130` `Outbound::send(method, url, allow_private,
headers, body, limit)`: checked addresses only, no redirects, no proxy, 30 s,
read limit (`TIMEOUT` line 29). Webhook delivery should use it, with an admin
switch for private-network URLs as catalog sources have. HMAC-SHA256 exists:
`sekisho-core/src/mac.rs:6` `hmac_sha256` (RFC 4231 tested), used by
`session_binding.rs` and the CLI lock.

### Migrations and store patterns

- Last migration `0025_tool_probes_and_grants.sql`; plan 6 starts at `0026`.
  Newer migrations use lowercase SQL and `uuidv7()` defaults
  (`0017_mcp_connections.sql:28`), which suit time-ordered audit rows.
- Change notification: `sekisho-store/src/notify.rs:18-42` `ChangeKind`
  (`notify(&mut tx, kind)` inside the transaction). Audit writes need no
  notification; budgets and settings do.
- Retention: background loops are `tokio::time::interval` in
  `sekisho-server/src/app.rs:333-420` (`purge_sign_in_records` at 400). An
  audit retention sweep fits there; monthly range partitions on PostgreSQL 19
  make retention a partition drop (no crate).
- History today: `catalog_quarantines` (`0009_catalogs.sql:112-122`: who,
  when, reason, lifted by/when) is the source for quarantine audit and
  alerts (D177).

### API conventions (`docs/api.md`)

Conventions 44-58 (snake_case JSON, unknown fields refused, money as decimal
USD strings with up to six places, RFC 3339 UTC, UUIDs), errors 60-79, routes
81-146. **No route is paginated today**: plan 6 introduces the first cursor
pagination (audit and spend listings), so it defines the convention (a
`uuidv7` or `(time, id)` cursor; `limit` with a maximum) and documents it in
"Conventions". Money in the display currency is new too: answers need both
the USD amount and the display amount, or a stated rule.

### Settings

`install_settings` (`0006_sign_in_state.sql:7`: name, bytea, updated_at) with
JSON values; pattern in `sekisho-store/src/oauth_clients.rs:80-110`
(`mcp_settings`/`set_mcp_settings`) and API `sekisho-server/src/api/mcp_settings.rs`
(`GET`, `PUT /api/v1/mcp-settings`). Plan 6's settings (log level, retention,
display currency and rate, webhook URLs and secret, cache-lifetime rules) fit
the same shape; the webhook secret should be sealed like other secrets
(SecretBox), not plain JSON.

---

## Part C. Crates

| Need | In `Cargo.lock` | New? | Version to use (pin-versions.sh, 2026-12-21) |
|---|---|---|---|
| OTLP receiver types | `tonic` 0.14.6, `prost` 0.14.4, `prost-types`, `tonic-prost`, `protox` 0.10.0 (build) | **No crate**: vendor the OTLP `.proto` files (collector/trace/v1, trace/v1, collector/logs/v1, logs/v1, common/v1, resource/v1; Apache-2.0) into `sekisho-proto` and build them with `protox` + `tonic-prost-build`, as the Envoy protos are. Only if the receiver is kept (A3) | (`opentelemetry-proto` 0.33.1, 2026-10-09, is eligible but pulls the `opentelemetry` crates; not needed) |
| HMAC-SHA256 for webhooks | `sha2` 0.11.1; Sekisho's own `sekisho_core::mac::hmac_sha256`; `hmac` 0.12.1/0.13.0 only indirect | No | — |
| CSV export (and FOCUS as CSV) | absent | Optional: CSV is simple to write by hand with RFC 4180 quoting; `csv` if preferred | `csv` 1.4.0 (2025-10-17) |
| Currency maths | `MicroUsd(i64)` (`sekisho-core/src/money.rs`) | No: integer micro-units and a rate held as an integer ratio (e.g. rate × 10⁹) with stated rounding (half-even or half-up, settled in plan 6) | (`rust_decimal` 1.43.0, 2026-09-02, eligible, not needed; agentgateway itself prices with `Decimal`) |
| Intervals (retention, webhook retries, alert checks) | `tokio` time | No: `tokio::time::interval` and backoff by hand, as today | (`croner` 5.0.1 only if cron expressions were wanted) |
| Gzip for export | absent | No (stream plain; let the proxy compress) | (`flate2` 1.1.11) |
| Log level as a setting, JSON logs | `tracing-subscriber` 0.3.23 | No: enable its `env-filter`/`json` features (check the extra indirect crates they lock with `pin-versions.sh --lock --since HEAD`) | 0.3.23 (0.3.24 is newer than 14 days) |

Plan 6 needs **no new direct dependency** if the OTLP protos are vendored and
CSV is written by hand.
