---
name: working-with-agentgateway
description: Use when writing, validating or debugging agentgateway configuration for Sekisho, implementing Sekisho's agentgateway hooks (extAuthz, ext_proc, remote rate limit, ext_mcp, credential provider, token exchange), or checking whether to bump the pinned agentgateway version
---

# Working with agentgateway

## Overview

Sekisho writes agentgateway's config and answers its hooks. It runs a fork with
a few fixes (D310); everything of Sekisho's own stays outside the gateway. Facts below were proven against **v1.7.0** in a spike (write-up in the
maintainers' private notes, `.private/research/spike-agentgateway.md`) and in
plan 1's end-to-end tests (`crates/sekisho-e2e`), and hold on **v1.8.1** (the
same suites pass) unless a row says otherwise; the table stands on its own.
Anything else must be checked against the source at the pinned tag: a shallow
clone (`git clone --depth 1 --branch v1.8.1`) is enough.

## Pinned version and bumping

- The pin is `ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-4`
  (image index `sha256:fcf7a815…e404`): v1.8.1 (git `b22a72a0`, taken before
  it was 14 days old for v1.8.0's MCP session fixes, D246, D288) plus the
  fixes on [`sekisho/v1.8.1`](https://github.com/arindamchoudhury/agentgateway/tree/sekisho/v1.8.1) (D310): the config watch (upstream
  PR 4429), an MCP server's own address in `Host`, an MCP target read whole from one config
  (`3d250d1b`), upstream #4670 (`bb98295b`): the hybrid X25519MLKEM768 key exchange is offered first on every TLS backend (D331),
  upstream #4912 (`a67194a5`): serde_json 1.0.157, which closes RUSTSEC-2026-0650, with jsonwebtoken 12, and a 400 for a
  model request that holds serde_json's reserved key (`3bb4f713`, D392).
- **To publish a build:** commit on the branch, push it, then push a tag
  `sekisho-v<release>-<n>`; its workflow builds and pushes the image. Never
  push a `v*.*.*` tag to the fork: it starts upstream's release workflow. On
  a new upstream release, make `sekisho/v<release>` from its tag and
  cherry-pick only the fixes it lacks. List newer releases with `gh release list -R agentgateway/agentgateway`
  and compare with `gh api repos/agentgateway/agentgateway/compare/v1.8.1...<tag>`.
- **v1.9.0** came out on 2026-12-30, so the 14-day rule allows it from
  2027-01-13; nobody has decided to move to it. Read in its source: it has
  #4670 and #4912, so those two cherry-picks would go. It still lacks the
  config watch fix (#4427 and PR 4429 are open), and it locks `http` 1.6.0
  with `SerAsHeaderValue` unchanged (below). The fork's other commits aren't
  in it; whether it fixes the same things another way wasn't checked.
- The DNS fix for #2810 (PRs #4302 and #4304) is in every release from
  v1.8.0; Sekisho sets `config.dns.maxTtl: 5s`.
- Run agentgateway with `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE=true`: from
  v1.8.0 Bedrock Runtime chat uses the native OpenAI and Anthropic APIs by
  default (#4300), which need other IAM permissions and change which client
  APIs reach which model. Sekisho's `reaches` assumes Converse (D250).
- Before a bump, read the release notes and the config schema diff for
  anything Sekisho uses that is removed, deprecated or moved to a commercial
  edition. agentgateway has a closed enterprise edition, so a feature can
  leave the open-source one.
- After a bump:
  - replace `crates/sekisho-core/catalog/agentgateway-<tag>.model-catalog.json`
    with the new tag's `catalog/model-catalog.json`, and
    `crates/sekisho-gateway/schema/agentgateway-<tag>.config.schema.json`
    with its `schema/config.json`, byte for byte (Git's blobs, LF: compare
    `git hash-object` with `git rev-parse <tag>:<path>`), renamed for the
    tag, and update the `include_*!` paths and the size test in
    `crates/sekisho-core/src/catalog.rs`;
  - list the models the new catalog drops (v1.8.1 dropped 137 of v1.7.0's
    and re-priced about 125): a model without Sekisho prices that leaves
    the catalog is charged nothing until it gets prices;
  - check `crates/sekisho-hooks/src/tokens.rs` (the Claude factors and
    `claude_version`) against the tag's `crates/llm/src/tokenizer.rs`;
  - check `sekisho_core::formats`: `reaches` (which client API reaches
    which provider kind) against `CHAT_TRANSLATIONS` and
    `supported_chat_formats` in `crates/agentgateway/src/llm/mod.rs`, and
    `is_claude` against `is_anthropic_model` in `crates/llm/src/bedrock.rs`
    and `crates/llm/src/azure.rs`;
  - check `sekisho_core::presets` against `ProviderPreset` in
    `crates/llm/src/custom.rs`;
  - if the tag locks `http` 1.6 or later, check that a fixed header with more
    than ASCII in its value still loads: `SerAsHeaderValue` in
    `crates/core/src/serdes.rs` parses it, which 1.6 refuses, and then the
    whole config is refused. Patch it to `from_bytes`, or refuse such values
    in the catalog;
  - check whether the config file watch still misses a replacement during
    a reload (`watch_files_with_options` in `util.rs`,
    `watch_config_file` in `state_manager.rs`; reported as
    [agentgateway/agentgateway#4427](https://github.com/agentgateway/agentgateway/issues/4427));
    until a release fixes it, cherry-pick the fork's fix (upstream PR
    4429): the gateway agent writes each version once (D311), so without
    the fix a gateway can keep an older config after a burst of changes;
  - re-run the hybrid key exchange test (`the_gateway_offers_the_hybrid_key_exchange_first`
    in the `hosts` suite, D344): it shows the gateway offers X25519MLKEM768
    first with a key share. Drop the fork's cherry-pick of #4670 at the
    first release that carries it (check with `git merge-base --is-ancestor
    bb98295b <tag>` in the agentgateway clone);
  - drop the cherry-pick of #4912 at the first release that carries it
    (`a67194a5`, checked the same way). Keep the reserved-key check
    (`has_reserved_key`, D392) until upstream has a fix of its own: its test
    `model_routes_refuse_a_reserved_key` says when it can go;
  - check that `REQUEST_FIELDS` (`crates/sekisho-gateway/src/render/mod.rs`,
    D393) still gives the hook every field: a failure refuses all model calls,
    and a tool it misses goes unchecked. The `hosts` suite's
    `a_request_cannot_name_another_model_past_sekisho` runs most of it and its
    limits. Look for
    new places where a provider's API takes a model or defines a tool;
  - check the gateway's own error texts, which Sekisho matches exactly to
    tell them from a server's (D374): the constants `STREAM_FAILED`,
    `NO_DIRECT_REQUESTS`, `SEND_FAILED`, `NO_TOKEN` and `NO_SESSION` in
    `crates/sekisho-hooks/src/mcp_guard.rs`, against `mcp/handler.rs`,
    `mcp/mod.rs` and `proxy/mod.rs` in `crates/agentgateway/src/`. Two of
    them match only while `AGENTGATEWAY_UNSAFE_EXPOSE_ERROR_DETAILS` is off;
  - re-validate every config and re-run every e2e suite, once
    (`gh workflow run ci.yml -f suites=all`, which gives `scale` the fresh
    stack it needs).

## Validate a config

Run `bash .claude/skills/working-with-agentgateway/validate.sh <config.yaml> [tag]`.
It prints `VALID` or the schema errors. Once per new config shape, break one
field on purpose to prove the check bites.

## Proven behaviour (v1.7.0, and v1.8.1 where the e2e suites run)

| Area | Behaviour |
|---|---|
| DNS (v1.8.1) | `config.dns.maxTtl` caps how long a resolved upstream address is kept, whatever its TTL; Sekisho writes `5s`. `config` is read only at startup (`modelCatalog` also on reload), so the gateway agent's first write must come before agentgateway starts. Without it, v1.8.1 kept a restarted upstream's old address (Docker's TTL is 600 s) and answered 503: e2e `the_gateway_follows_an_upstream_that_moved` |
| Config file | Reloads about 25 ms after a write for a small config; at 1,500 environments (a 1.5 MB file) a load takes about 0.6 s, and the file watch waits 250 ms for writes to settle. A reload never ends running streams, even when it removes the stream's own route |
| Config file watch | In the releases, when the file is replaced (an atomic write and rename), the watch stops, the config reloads, and only then is the file watched again (`util.rs` `watch_files_with_options`, `state_manager.rs` `watch_config_file`; still so at v1.8.1). A replacement during the reload is never loaded: the gateway keeps the older config until the next write. Common after a burst of changes to a large config. Reported as agentgateway/agentgateway#4427. The fork watches again before it reloads (upstream PR 4429), so such a replacement is loaded next, and the gateway agent writes each version once (D311; D162's second write after 2 s is gone): e2e `scale` ends a burst on the newest config without it |
| One `llm:` block | Serves every environment's model routes at `pathPrefix: /env`: `llm.providers` once each, with the credential in `defaults.auth`; `llm.models` one entry per environment and model, `matches` on the `x-sekisho-env` header the transformation sets from the path, and `requestHeaders.remove` of it. Policies on the block apply to every entry. A model the router has no entry for (another environment's, or unknown) gets the router's OpenAI-shaped 404; Sekisho's `extAuthz` answers first, since the router resolves only at the backend call, after the route policies |
| `extAuthz` and the body | `llmRequest` is the parsed body in `addRequestHeaders`, fields the gateway doesn't know included, and those go to the provider as they are, `Model` beside `model` too. `filter`, `filterKeys`, `matches`, `toJson` and `base64Encode` work on it. When the expression fails, the header is left out and nothing says so, so the hook must refuse without it (D393). `addRequestHeaders` is evaluated before the hook answers, so for any caller, and no timeout stops it. `filter`, `map`, `filterKeys` and `list + list` copy the list for each item they keep (16,000 items: 3.8 s), so cap the length first; `exists` and `size` are cheap. The gateway decodes and parses the body, up to 32 MiB, before any route policy |
| `extAuthz` and the model | `llm.requestModel` is already set when `extAuthz` runs (from the body, or the path for Gemini), so `addRequestHeaders` can send it to the hook. `extAuthz` runs before the route's `authorization` rule, and receives the client's method, path and query |
| Provider `baseUrl` | Refused when the whole file loads if it has user info, a query or a fragment (`apply_base_url`), which holds back every environment's config |
| Gemini key | On the native endpoints, a key that starts with `AIza` or `AQ.` moves from `Authorization: Bearer` to `x-goog-api-key`; any other value stays a bearer token (an OAuth token). Gemini's OpenAI-compatible endpoint always gets a bearer token |
| Cache tokens | `llm.inputTokens` counts every input token, cache reads included, whichever API the provider reports in (Chat Completions, Messages, Responses; passed through or translated), so Sekisho subtracts the cache counts for the uncached part. Cache writes weren't tested |
| `extAuthz` (HTTP) | Receives the original path. Its denial bodies reach the client. Runs per request only, so it does not stop a running stream. `protocol.http.addRequestHeaders` adds headers to the hook request from the config, overwriting any client copy; `protocol.http.metadata` exposes the hook's answer to later policies as `extauthz.*`. `includeRequestHeaders` copies only the first line of a repeated header (gRPC `extAuthz` joins them): for every `X-Forwarded-For` line, on any route, use `addRequestHeaders` with `request.headers.join()["x-forwarded-for"]`. Without `join()` a repeated header is a list and the hook gets none. If the header is absent or a line isn't UTF-8, the expression fails and the hook gets none, even if `includeRequestHeaders` names it |
| `ext_proc` (`fullDuplexStreamed`) | The processor must echo each chunk as a `streamed_response`. An `ImmediateResponse` mid-stream ends the stream: the client keeps its 200, gets no `[DONE]`, and the upstream connection closes |
| `ext_proc` metadata and order | `dynamic_metadata` in the answer to the request headers is `extproc.<key>` in CEL, so later policies (rate-limit descriptors) can read it. Route-level `ext_proc` runs before the LLM descriptors are built. It sees the answer already translated into the client's format (an Anthropic stream for a Bedrock backend on the Anthropic route), and decompressed: a buffered answer is compressed again after all response policies (`encode_deferred_response`; read in the source). After the client hangs up, v1.7.0 kept reading the provider, so the processor saw the rest of the answer; from v1.8.0 agentgateway stops the provider's stream too (#4174, #4285), for Bedrock as well, so the processor sees only what was relayed and the provider's usage never arrives (e2e `a_cut_off_stream_is_charged_an_estimate`, `a_cut_off_bedrock_stream_is_charged_an_estimate`) |
| `remoteRateLimit` | With `type: tokens` it is called twice per request: before, with every cost 0, and again when the provider's usage arrives. Descriptor entries are evaluated when the request starts, each `cost` when it ends; a cost that can't be evaluated leaves its descriptor out. A descriptor without a `cost` is sent on the first call with the `tokenize` prompt count. For a buffered (non-streaming) answer the second call is always sent, with the status, whether or not there is usage (an answer without `usage` has no output count, or 0 where agentgateway translated it or the host counted only the prompt). For a stream it is sent only when the provider's usage arrives: a stream that ends before it (the client hung up, or `ext_proc` cut it) sends none, because the access log takes the request's LLM record first (`DropOnLog`, then `AmendOnDrop` finds it empty), so Sekisho estimates those itself. Its 429 has an empty body, so Sekisho refuses in `extAuthz`. Descriptor entries are evaluated after `backendAuth`, so `Authorization` holds the provider key there: use `extauthz.*` |
| `ai.tokenize` | Counts each prompt before sending it, with `o200k_base`, scaled for Claude (×1.3, ×1.6 from Claude 4.7). `llm.inputTokens` is then the provider's count when it reports one, else this count |
| Anthropic stream usage | For an Anthropic stream passed through, the output count comes from `message_start` and is replaced by `message_delta`'s. A stream that ends without `message_delta` (the provider failed mid-answer) is still reported, with `message_start`'s count (usually 1), so Sekisho treats such a report as stale and charges the prompt plus the answer the client got |
| Native USD budgets | Only on API keys (`apiKey.keys[].budgets`), not for signed-in users |
| Route `ai` backend | One provider or a load-balanced group, so it can't choose a provider by model. The top-level `llm:` block exists only once per config |
| `ai.routes` | Without it, every request is handled as an OpenAI chat completion: an Anthropic `/v1/messages` call is translated and answered in OpenAI format. It maps path suffixes to route types (`/v1/messages: messages`, `:generateContent: generateContent`, …); unmatched paths are still chat completions |
| `hostOverride` | For built-in providers (OpenAI, Anthropic, Gemini) without `pathPrefix`, the client's own path goes upstream, so a client can reach any provider endpoint with the provider key. Set `pathPrefix` (`/v1`, or `/` for Gemini). Custom providers always choose their own path. With `hostOverride`, built-in providers skip their default TLS |
| Methods and paths | The client's method goes upstream unchanged (a GET reaches the provider), so match `method: POST`. Routes match the raw path: no percent-decoding or dot-segment resolution (read in the source; encoded probes were refused end to end) |
| `SESSION_KEY` | Must be set, or agentgateway tries to write a generated key into its config file |
| Docker DNS | v1.7.0 kept a restarted upstream's old IP (503) until agentgateway restarted (#2810); v1.8.1 re-resolves after `dns.maxTtl` (above) |
| `backendAuth.jwtSign` | Fixed claims only. Per-user tokens need token exchange to Sekisho |
| Session tokens and `jwtAuth` | Sekisho's session tokens (ES384 JWTs) are checked by its `extAuthz` hook, against the keys it publishes, with the session and the person read live; `jwtAuth` stays off on model routes. In v1.7.0 `jwtAuth`'s `optional` mode refuses a `sek_` key sent in the same header, `permissive` adds no check, and by default it removes the token from the request, so the stream hook couldn't read it. Measured end to end in one run: hooks with a session token add about what they add with a key (medians 8.2 ms without hooks and 11.1 ms with a session token; 8.0 ms and 10.6 ms with a key) |
| `transformations.request.set` order | Entries are evaluated in key order, and a later one sees the earlier ones' effects. `x-sekisho-env` (read from `request.path`) must come before the `:path` rewrite: with the keys sorted (`:path` first) every model call answered 404 "Model not found". A renderer that builds the map with `serde_json` must enable `preserve_order`, else the keys are sorted and `:path` runs first |
| Rate-limit descriptor entries | An entry whose expression fails (an absent header, `request.headers["x"]` for a removed header, an unmapped `extauthz.x`) drops its whole descriptor silently, so the charge is lost. Forms that give a value: `default(request.headers.join()["x"], "")`, `default(extauthz.tool, "unknown")`. Never `request.headers["x"]` alone for a client's header: sent twice it is a list, which `default` keeps, so the client drops its own charge (read from the source, not tested). A header removed by the route's transformation is gone by then: read the hook's answer through `extauthz.*` instead |
| Tracing channel | `frontendPolicies.tracing` with `host`, `protocol` (`grpc` or `http`; tested with `path: /v1/traces` on both), `policies.backendAuth.key` (sent as `authorization: Bearer <key>` on both), `randomSampling: true`, `parentNotSampled: true` (a request with `traceparent …-00` is still traced; hooks then see `-01`) and `attributes` (CEL: `extproc.*` and `extauthz.*` work) gives one request span per request. Hooks' `traceparent` carries the span's trace ID; a new span ID. The exporter sends uncompressed protobuf and batches for about 5 s. Child spans that end before the request span flush with it (`ExtAuthz`, `Llm`, `Http`, `Mcp`); `ExtProc` and the end-of-request `RateLimit` spans are mostly missing (one run exported the guard's span for about 1 request in 6). Unrouted requests also get a span (`unknown`, no route). An unknown field under `tracing` fails `validate.sh` |
| Overhead | Hooks add about 1.3 ms per request; with `ai.tokenize` on, hooks and prompt counting together add about 2.5–3 ms (medians 8.7–12.0 ms without, 11.4–15.0 ms with, over four runs in Docker Desktop) |

## Proven MCP behaviour (v1.8.1)

Run against mock servers and stand-in hooks, on both MCP protocols
(2025-11-25 and 2026-07-28).

| Area | Behaviour |
|---|---|
| Upstream refusals | A server's 401 or 403, and a failed token exchange, are the gateway's own errors: `ext_proc` sees no response phase and can't replace them, and the server's `WWW-Authenticate` reaches the client. Route `transformations.response` and `responseHeaderModifier` do run on them, and can rewrite status, headers and body (`request.body` is readable there; `mcp.tool.target` is empty). A target-level response transformation adds nothing to the client's answer |
| Seeing upstream refusals | Put the MCP backend on a second gateway bound to `127.0.0.1` (`gateways.<name>.bindAddress`) and proxy to it from the public route: `ext_proc` on the public route then sees the refusal, with its `WWW-Authenticate`, as an upstream answer and can replace it. `extauthz.*` doesn't cross the hop, so the public route sets request headers from it (overwriting any client copy) and each target removes them. Adds about 0.3 ms |
| Failed exchange | Exchange 400 gives the client 400, 401 gives 500, 503 gives 502, all `text/plain`. `invalid_target` sends nothing upstream. Exchange adds about 0.25 ms with `cache.maxEntries: 0`; `clientAuth.method` is required |
| Fan-out and `condition` | A down or refusing target is left out of lists. A target whose `condition` is false gets no request; calling it fails (500 on 2025-11-25, 400 on 2026-07-28) |
| Sessions | Work across gateways sharing `SESSION_KEY`. A changed target set answers 404 "session not found" (the old session works again if the set returns); adding another route keeps them |
| Mixed protocols | A server speaking only 2026-07-28 can't be reached from a 2025-11-25 session. A 2026 client falls back when any target is older |
| Client capabilities | On 2025-11-25 the gateway initializes upstream with `capabilities: {}`; a server's elicitation still arrives as an SSE request |
| `ext_proc` with MCP | With a buffered request body, replacing it needs `content-length` removed in the request-headers phase, else 500. It sees elicitations in the response body and can replace them. Keep-alive comments pass through it, so it can end an idle stream |
| Body limit | `extAuthz.includeRequestBody.maxRequestBytes` (2 MiB here) refuses a larger body with 413; a route `buffer` policy doesn't raise it |
| `mcpGuardrails` expression | `mcp.result.merge({...})` on `initialize` and `server/discover` replaces `instructions` with a value from `extauthz.*` (64 KiB tested). A failing expression answers JSON-RPC -32603 |
| `directResponse` | Its `headers.content-type` isn't sent; set it with `responseHeaderModifier`. `extAuthz` runs before it |
| `mcpAuthorization` | Rules hide and refuse tools, prompts, resources and tasks; refused calls never reach the server |
| Fail closed | With `failureMode: deny` and `failClosed`, stopped hooks give 403 or 500 on MCP routes while a fail-open `llm:` block keeps serving |
| Request IDs on MCP | `extproc.sekisho_request` exists only on a route that runs an `ext_proc` guard that sets it. On the two-hop MCP layout that is the public hop only (it also sees the server's real status, e.g. 401); the inner hop has no ID. Both hops are one trace: the inner span has the public span's trace ID and the public hop's outbound `Http` span as parent, and is named after the MCP method. A route that answers with `directResponse` (the A2A card) has no guard and so no ID |
| A null header value | In a request transformation's `set`, an expression that gives `null` removes the header, a client's copy included, and logs nothing; one that fails removes it too but logs an error. So `default(response.headers["x"], null)` in `extAuthz` metadata suits a header the hook may leave out |
| Errors of its own | Not marked as the gateway's. A server's non-2xx is passed on with its status and body; a server that is down is 500 with -32603 `failed to send message`; a stream that breaks ends its 200 with -32603 `upstream stream failed`; no token is `text/plain` 400, 500 or 502 |
| Headers to `extAuthz` on MCP and A2A | `includeRequestHeaders` delivers `user-agent`, `x-claude-code-session-id`, `session-id`, `x-forwarded-for`, `traceparent` and custom headers as on the model route. `addRequestHeaders` `x-sekisho-peer: source.address` gives the connection IP (no port) and overwrites a client's copy for the hook only: the client's copy still goes upstream and into descriptors unless the route's `transformations.request.remove` names it |

## Answers to the design's MCP risks (plan 5, task 17)

Proved end to end against mock servers and agents, in WSL2, with the eight
coding tools at the pins of `e2e/tools.Dockerfile`. None used a real
third-party server (`docs/mcp.md` has the by-hand GitHub check).

| Risk | Answer |
|---|---|
| 1. Per-user MCP tokens | `extAuthz` hands each target the person's subject token; the exchange gives each person's own token, with no cache (D255). Two people through two tools each reach a server as themselves; an MCP token opens only its own endpoint (not the API, a model, an agent, a card, another endpoint or another exchange); no server got a Sekisho token. A gateway on an old config refuses a moved server's call before any token is asked for (agentgateway answers 404 `session not found` first) and sends neither address a token |
| 3. Tools signing in | `extAuthz` signs clients in, not `mcpAuthentication` (D251). Pre-registered: Qwen Code, OpenCode, Kilo CLI, Pi, Copilot CLI `--global`. A metadata document: Claude Code, Codex, Copilot CLI in a project. Dynamic registration: Gemini CLI, whatever its settings say. `iss` is checked by Claude Code, Codex, Copilot CLI, Gemini CLI and Pi, not by OpenCode, Kilo CLI or Qwen Code. None of the eight asks for more access after a 403 `insufficient_scope`, so Sekisho keeps a server's 403 from the tool (D262 stands) |
| 10. Sessions across gateways | A second agentgateway with the same `SESSION_KEY` and config serves a session opened through the first, also after the first restarts |
| 11. The `/env/` catch-all | A known and an unknown environment answer alike over GET, POST, DELETE and OPTIONS on the endpoint, its metadata, an agent and its card, with five kinds of credential and a foreign `Origin`: 160 pairs, no difference in status, headers or body, and medians of about 1.1 ms each. The test found one real difference, a session's `no_access` against `wrong_environment`, fixed in `sekisho-hooks` |
| 12. Both protocol generations | A client stays on 2026-07-28 only when every server it reaches speaks it; with any old server it gets `-32601` and falls back, and sign-in, allow-lists, a person's own token and revocation work on both. From a 2025-11-25 session a server that speaks only 2026-07-28 is left out of the list, and a call to it gets 404 "Session not found" (the gateway sends the call on with the person's token, and the server refuses it). None of the eight speaks only the new protocol: Codex and Gemini CLI use 2025-06-18, the other six 2025-11-25 |
| 14. MCP tasks | The task ID is the conversation ID, shown by the gateway as `sekisho+<id>`, and each poll reaches Sekisho; cancelling reaches the agent; a client without the extension gets the plain call. Checked by hand by the user with Claude Code 2.1.341's terminal app (2026-12-10): a six-minute call went to the background after about 10 s and its answer arrived |

Measured on one machine in Docker Desktop (release image, medians of 200 `echo`
calls): straight to a server 1.7 ms, through the endpoint 5.0 ms (two gateway
passes and the hooks), to a signed-in server 10.7 ms (exchange, the person's
token added, the mock's token check; not split further). 1,000 idle MCP streams,
each with a keep-alive through `ext_proc` every second, took about 31% of a core
in agentgateway and 24% in Sekisho, and about 450 MiB more memory in
agentgateway, with no stream cut by a reload.

## Where to look upstream (at the pinned tag)

- Schemas: `schema/config.json`, `schema/cel.json` (CEL fields such as
  `llm.cost.total`, `jwt.*`, `mcp.tool.name`).
- Protos, all self-contained: `crates/protos/proto/{rls,ext_proc,shared_envoy,ext_mcp,credprovider,resource,xds}.proto`.
- Examples: `examples/` (`llm-keyed-rate-limit`, `mcp-authorization`,
  `traffic-token-exchange`, `traffic-jwt-sign`).
- LLM request handling: `crates/agentgateway/src/llm/mod.rs`
  (`set_default_path`, `default_connector_policies`, per-provider auth
  headers) and `crates/agentgateway/src/proxy/httpproxy.rs`
  (`resolve_llm_route_type`, the order of route, backend and LLM policies).
  Route matching: `crates/agentgateway/src/http/route.rs`.
- xDS: `config.xdsAddress` and `config.xdsAuthToken`. Not used in release 1.

## Common mistakes

- `localhost` on Windows: use `127.0.0.1`.
- Bind-mounting the config from a Windows folder: reloads never fire. Use a
  Docker volume.
- A plain `BodyResponse` in `fullDuplexStreamed` mode: the chunks are dropped.
- A Python `http.server` mock without `disable_nagle_algorithm = True`: you get
  a fake 40 ms latency.
- Assuming a config shape from memory: validate it.
- An `ai` backend without `ai.routes`: Anthropic and Gemini requests are
  parsed as OpenAI ones.
- A built-in provider with `hostOverride` and no `pathPrefix`: the client
  chooses the upstream path.
- Checking only status codes in an e2e test: record what reached the mock
  provider (method, path, headers) and assert on that.
