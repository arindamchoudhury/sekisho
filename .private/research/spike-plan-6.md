# Spike for plan 6, task 2: request IDs, the hook's headers and the trace channel

Date: 2026-12-21. Pinned gateway `ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-2@sha256:60c48ac6…1de5`
(v1.8.1 plus our fixes). All runs in WSL2 (`Ubuntu`), Docker Compose profile `spike`.

Test: `crates/sekisho-e2e/tests/spike_plan6.rs` (`spike_request_ids`, `spike_hook_headers`,
`spike_trace_channel`, all `#[ignore]`; run with
`cargo test -p sekisho-e2e --test spike_plan6 -- --ignored --test-threads=1`; 3 of 3 pass, about 50 s).
Mock: `crates/sekisho-testkit` gained an OTLP sink (gRPC `:4317`, HTTP `POST :8000/v1/traces`,
`GET`/`DELETE /_otlp/received`) and a RateLimitService stand-in that records descriptors under `rls`.

The stand-in hooks are scripted (`/_script/ext-authz`, `/_script/ext-proc`): extAuthz answers 200 with
`x-sekisho-person` / `x-sekisho-key` / `x-sekisho-tool` (or `subject` for MCP); the ext_proc guard sets
dynamic metadata `sekisho_request = req-{n}` in the request-headers phase. The config is hand-assembled
from production shapes (`render/mod.rs`, `mcp.rs`, `a2a.rs`): custom OpenAI-compatible provider at
`http://spike-mock:8000/v1`, MCP targets `/mcp/open` and `/mcp/locked/auth-calls` with
`mcpAuthorization` rule `"true"`, A2A agent at `spike-mock:8000/a2a/x`, no `modelCatalog`.

## Answers in brief

1. **Request ID** (`extproc.sekisho_request`): present exactly on routes that run an ext_proc guard.
   See the table. Both MCP hops are one trace, but only the public hop has the guard and the ID.
2. **Headers**: extAuthz receives all six requested headers on every route kind. `x-sekisho-peer`
   added from `source.address` replaces the client's copy **for the hook only**; the forged copy is
   not removed from the request that goes on. An absent header drops a descriptor (D228 holds);
   `default(…, "")` and the `in` form give a default.
3. **Trace channel**: `backendAuth.key` reaches the channel (`authorization: Bearer <key>`) on both
   gRPC and HTTP. No STOP condition. One request span per request, also for `traceparent …-00`, with
   `sekisho.request_id`; hooks get the span's trace ID.

## Q1: request IDs

Guard gives each request `req-{n}`. Observed on the five routes:

| Route | ID present | Same as other hop | Sees the server's real status |
|---|---|---|---|
| Model `internal/llm:request` | yes: span attribute and every charge descriptor (those that name the environment) of both RLS calls (start call, hits 0, prompt 8; end call with costs); asserted | n/a | n/a (guard sees the provider's 200) |
| MCP public `default/mcp-<env>` | yes, on 5 of 5 requests (the stand-in numbers each guard stream, so this shows one guard stream per request, not that the gateway makes IDs) | the inner hop has none | **yes**: its ext_proc response-headers phase shows `:status` 401 for the server's refused `tools/call`; the span status is 401 |
| MCP inner `default/mcp-<env>-inner` (D309) | **no** (no ext_proc on that route) | no | no guard there; its span status also shows 401 |
| A2A call `default/a2a.<env>.<agent>` | yes | n/a | n/a |
| A2A card `default/a2a.<env>.<agent>.card` | **no** (`directResponse`, no ext_proc) | n/a | n/a |

Further facts:

- Readable in span attributes (`attributes: {sekisho.request_id: extproc.sekisho_request}`) and in
  rate-limit descriptors (`default(extproc.sekisho_request, "")`).
- The two MCP hops are ONE trace: the inner span has the public span's trace ID; its parent is the
  public hop's outbound `Http` child span, whose parent is the public request span. Inner span names
  are the MCP method (`tools/call`), not `POST /env/...`; inner spans carry no `sekisho.request_id`.
- What extAuthz answers (`metadata`) is a span attribute too (`extauthz.person`, `extauthz.subject`),
  present on model, A2A call, A2A card and MCP public spans, absent on the inner span. So an ID made
  by extAuthz would reach even the card route's span.
- Request span attributes: `route`, `listener`, `http.response.status_code` (number),
  `http.request.method`, `url.path`, `client.address`. Child spans carry
  `agentgateway.outbound.kind`/`subtype` (ExtAuthz, ExtProc, RateLimit, Llm, Http, Mcp) and
  `http.status`. Root span names: `POST /env/v1/chat/completions` (the rewritten path) for the model,
  `POST /env/spike/mcp`, `POST /env/spike/a2a/x`. Unrouted requests (a readiness `GET /`) get a span
  named `unknown` with no route.
- Code reading: `crates/sekisho-hooks/src/extproc.rs` sets `sekisho_request` only on the model route
  (the MCP and A2A branches `continue` before the tally). Today's real hooks give MCP and A2A calls
  no ID.

## Q2: headers to extAuthz

Strings that passed `validate.sh` (model route; MCP public and A2A routes use the same
`includeRequestHeaders` additions, `addRequestHeaders` `x-sekisho-peer` and, on MCP, the headers
production already sends):

```
extAuthz.protocol.http.addRequestHeaders:
  "x-sekisho-env":   request.path.split("/")[2]      (must stay before ":path" in transformations.request.set, see below)
  "x-sekisho-model": llm.requestModel
  "x-sekisho-peer":  source.address
extAuthz.protocol.http.metadata:
  key: response.headers["x-sekisho-key"], person: response.headers["x-sekisho-person"],
  tool: response.headers["x-sekisho-tool"]
extAuthz.includeRequestHeaders:
  ["authorization","origin","user-agent","x-sekisho-tool","x-claude-code-session-id",
   "session-id","x-forwarded-for","traceparent"]
```

Results:

- The hook receives `user-agent`, `x-sekisho-tool`, `x-claude-code-session-id`, `session-id`,
  `x-forwarded-for` and `traceparent` on the model, MCP public and A2A routes.
- `x-sekisho-peer` from `source.address` is the connection's IP with no port.
- **A client's own `x-sekisho-peer` is overwritten for the hook, but not removed from the request
  that goes on**: ext_proc, the provider, the MCP server and the A2A agent all received
  `x-sekisho-peer: forged`, and `request.headers["x-sekisho-peer"]` in descriptors sees `forged`.
  The route's `transformations.request.remove` lists must name it (they now name authorization,
  x-api-key, api-key, x-goog-api-key, x-sekisho-model and x-sekisho-tool on the model route; the MCP
  and A2A lists don't name it).
- `x-sekisho-tool` is removed before upstream on all three by the existing lists; `user-agent`,
  the session IDs, `x-forwarded-for` and `traceparent` still reach the upstream.
- Without tracing the hook still gets the client's `traceparent`: its trace ID with a new span ID.
  **Corrected 2026-12-25:** the gateway does not generate one when the client sent none. On the MCP
  route (v1.8.1-2, both protocols) none reached `extAuthz`, the guard or the server in 4 of 4 calls,
  and a malformed one passed through unchanged. With tracing on, every call had one valid trace ID,
  the client's or the gateway's. The model and A2A routes weren't measured again.

Descriptor entries (remoteRateLimit; the 18 `PROBES` in the test):

| Form | Result when the header or answer is absent |
|---|---|
| `request.headers["user-agent"]` (and any header) | the **whole descriptor is dropped** (D228 holds; no error) |
| `request.headers["x-sekisho-tool"]` | dropped always: the transformation removes it before descriptors are built; use the hook's answer |
| `extauthz.tool` (via `metadata: tool: response.headers["x-sekisho-tool"]`) | present when the hook answered it; dropped otherwise |
| `extauthz.nothing` (not mapped) | dropped |
| `default(request.headers["x-spike-absent"], "")` | sent with an empty value |
| `default(request.headers["x-spike-absent"], "unknown")` | sent with `unknown` |
| `"x-spike-absent" in request.headers ? request.headers["x-spike-absent"] : ""` | sent with an empty value |
| `default(extauthz.tool, "unknown")` | works; the safe form for the tool |
| `default(extauthz.nothing, "")` | sent with an empty value |
| `default(request.headers["x-forwarded-for"], source.address)` | the client address |
| `source.address` | the connection IP |
| `request.headers["traceparent"]` | with tracing on, the request span's traceparent (gateway-generated when none); with it off, only what the client sent (corrected 2026-12-25), so it needs a default |

So each new descriptor entry (`tool`, `tool_version`, `session`, `user_agent`) needs a default or it
silently drops the charge. `default(<expr>, "")` is the form to render.

### Gotcha: `transformations.request.set` is evaluated in key order

Seen while building the spike, not asserted as a separate test: with `:path` ahead of `x-sekisho-env`
in the map (serde_json without `preserve_order` sorts keys alphabetically, `:path` first) every
model call answered 404 "Model not found"; bisecting the config cleared tracing, probes, routes,
ext_proc, the rate-limit call and the peer header, and `preserve_order` fixed it. So the working
order is `x-sekisho-env` (from `request.path.split("/")[2]`) before `:path` (the rewrite). The e2e
crate's serde_json now enables `preserve_order`, as `sekisho-gateway` does, and every model call of
the spike depends on it.

## Q3: the trace channel

Config (top-level `frontendPolicies.tracing`):

```
{"host":"spike-mock:4317","protocol":"grpc","path":"/v1/traces",
 "policies":{"backendAuth":{"key":"<made-up test key>"}},
 "randomSampling":true,"parentNotSampled":true,
 "attributes":{"sekisho.request_id":"extproc.sekisho_request",
               "sekisho.authz_person":"extauthz.person","sekisho.authz_subject":"extauthz.subject"}}
```

For HTTP: `host` `spike-mock:8000`, `protocol` `http`, `path` `/v1/traces`. The test sets `path`
for both protocols; whether HTTP works without it, and what gRPC does with it, was not tested.

- `backendAuth.key` reaches the channel: gRPC headers `te`, `content-type: application/grpc`,
  `authorization: Bearer <key>`; HTTP `content-type: application/x-protobuf`,
  `user-agent: OTel-OTLP-Exporter-Rust/0.33.1`, `authorization: Bearer <key>`. The exporter sent
  uncompressed protobuf on both (asserted: no `content-encoding` or `grpc-encoding` header).
- One request span per request, with `sekisho.request_id` on every model and MCP-public request span.
  With a client `traceparent …-00` the request is traced anyway (`parentNotSampled: true`) and the
  hooks then get `-01`. The span's parent is the client's span ID when a traceparent was sent;
  otherwise a trace of its own with an empty parent.
- Hooks (extAuthz and ext_proc) get a traceparent whose trace ID equals the request span's trace ID
  (span ID differs, flag `-01`).
- Child spans that end before the request span (ExtAuthz, the call out: `Llm`, `Http`, `Mcp`) are
  flushed beside it. **ExtProc and the end-of-request RateLimit spans are mostly missing** (ExtProc
  exported for about 1 request in 6): a race at the end of the request. Don't count on them.
- Export batching takes about 5 s, so a reader should wait before it joins.

## validate.sh

Schema `crates/sekisho-gateway/schema/agentgateway-v1.8.1.config.schema.json`, seeded as
`/tmp/sekisho-agw-schema/config-v1.8.1.schema.json`, with `SEKISHO_PY=python3` (the shell can't
reach GitHub). The four configs the test writes (`ids`, `headers`, `grpc`, `http`; kept at
`<tempdir>/spike-plan6-<name>.json`) all print `VALID`. A copy with an unknown field added under
`frontendPolicies.tracing` fails with `ERROR at frontendPolicies/tracing …`, so the check bites.

## For the later tasks

- Task 4: add `x-sekisho-peer` to the transformation `remove` lists on the model, MCP public and
  A2A call routes (and the card route if it keeps a transformation); the include and add strings
  above are the ones to render.
- Task 6: every descriptor entry needs a default; `tool` comes from the hook's metadata mapping.
- Task 7: the real guard sets the ID on the model route only; MCP's public hop and the A2A call
  route have a guard, but the real one doesn't set the ID; the card route and the inner MCP hop
  have no guard. The server's real status is seen only by the public hop's guard.
- Task 16: join MCP traces by the public span or by trace ID; inner spans carry no ID; don't rely on
  ExtProc or end-of-request RateLimit child spans; gzip isn't what the exporter sends by default.
