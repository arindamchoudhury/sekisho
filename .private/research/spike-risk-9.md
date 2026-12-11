# Spike: risk 9, choosing a provider by model within an environment

**Date:** 2026-11-13. **agentgateway:** v1.7.0 (`cr.agentgateway.dev/agentgateway:v1.7.0`,
git `26f5aeb`), Docker Desktop on Windows. **Sekisho:** the `sekisho-e2e:dev`
image built 2026-11-12 for `7f4b4d1` (before plan 2), so its real hooks:
`extAuthz`, the rate-limit service that records spend, and the `ext_proc`
stream hook.

Design risk 9 (section 12) asks whether agentgateway's top-level `llm:`
block, which picks a provider per model, can be scoped to environments. If it
can, the one-provider-per-API-format limit (design 9.3) can be lifted before
release 2. The user asked for this spike on 2026-11-13, because release 1
should also serve open-weight models rented from hosts such as Scaleway,
beside Claude and GPT in the same environment
(`.private/research/open-weight-providers.md`).

This was a throwaway spike. Its scripts and configs stayed in the session
scratchpad; only the findings are kept.

## Set-up

- The e2e stack from `e2e/docker-compose.yml`, started with `--no-build`.
- Through Sekisho's admin API: an `anthropic` provider and an
  `openai_compatible` provider standing in for Scaleway, both pointing at the
  mock model; models `claude-mock` ($3/$15) and `qwen-mock` ($1/$2);
  environment `env-a` with both models, `env-b` with `qwen-mock`; a key and a
  monthly budget for each.
- Sekisho rendered its usual per-environment routes. The gateway agent was
  then stopped, and the config was replaced by hand with one `llm:` block
  carrying the same hooks.

## The shape that worked

```yaml
gateways:
  default: {port: 3000}
llm:
  pathPrefix: /env
  policies:
    # Runs before the rewrite, on the client's own path.
    authorization:
      rules:
      - require: request.method == 'POST' && request.path.matches('^/env/[a-z0-9-]+/(anthropic/v1/messages(/count_tokens)?|openai/v1/(chat/completions|responses))$')
    extAuthz:            # as rendered today, but the environment comes from the path
      protocol: {http: {addRequestHeaders: {x-sekisho-env: 'request.path.split("/")[2]'}, ...}}
    remoteRateLimit:     # as rendered today, but entry env = metadata.sekisho_env
    extProc:             # as rendered today
    transformations:
      request:
        set:
          x-sekisho-env: 'request.path.split("/")[2]'
          ":path": 'request.pathAndQuery.regexReplace("^/env/[a-z0-9-]+/(anthropic|openai|gemini)/", "/env/")'
        remove: [x-api-key, api-key, x-goog-api-key]
        metadata: {sekisho_env: 'request.path.split("/")[2]'}
  models:                # one entry per environment and model
  - id: env-a.claude-mock
    name: claude-mock
    provider: anthropic
    params: {baseUrl: http://mock-model:8000/v1, tokenize: true}
    auth: {key: <provider key>}
    matches: [{headers: [{name: x-sekisho-env, value: {exact: env-a}}]}]
    requestHeaders: {remove: [x-sekisho-env]}
  - id: env-a.qwen-mock
    name: qwen-mock
    provider: {custom: {providerOverride: scaleway, formats: [{type: completions}]}}
    params: {baseUrl: http://mock-model:8000/v1, tokenize: true}
    ...                  # same matches and header removal
```

Why it works, from agentgateway's source (`proxy/httpproxy.rs`,
`apply_request_policies`): a route's policies run in the order `extAuthz`,
`authorization`, rate limit, `ext_proc`, then `transformations`, URL rewrite
and the backend. The model router (`llm/model_router.rs`) then strips
`pathPrefix`, accepts only the exact standard endpoint paths, and picks the
first model entry whose name and header matches fit. So Sekisho's hooks see
the client's path, the allow-list refuses everything else before the rewrite,
and the router sees a standard path plus the environment header.

## Results

| # | Question | Result |
|---|---|---|
| 1 | Can each environment choose its own provider per model? | **Yes.** `qwen-mock` in `env-a` and in `env-b` reached the same host with each environment's own provider key. Model entries are matched on the `x-sekisho-env` header the transformation sets from the path, overwriting any client copy |
| 2 | Can Claude Code reach an OpenAI-only host in the same environment as Claude? | **Yes.** An Anthropic Messages request for `qwen-mock` was translated to Chat Completions (`Authorization: Bearer` with the host's key) and the answer back to Anthropic format, plain and streamed (`message_start` to `message_stop`). `claude-mock` in the same environment went to the Anthropic provider (`x-api-key` with its key) |
| 3 | Codex's Responses API against an OpenAI-only host? | **Yes**, plain and streamed, translated to Chat Completions |
| 4 | Do environments stay apart? | **Yes.** A key for another environment: 403 from Sekisho's hook (`wrong_environment`). A model outside the environment: 404 `model_not_found`, also with a spoofed `x-sekisho-env: env-a` header. Unknown environment: 403. No token: 401 |
| 5 | Do only model endpoints reach providers? | **Yes.** Twelve crafted requests (`/v1/files`, `GET` and `POST /v1/models`, embeddings, message batches, `..` segments, `%2F`, doubled and trailing slashes, a Gemini path on the OpenAI route) got 403 from the allow-list. Only the legitimate request reached the mock. Claude Code's `?beta=true` query passes |
| 6 | Is spend charged right? | **Yes, once the environment is carried in metadata.** Six request shapes in `env-a` were charged exactly ($0.010114: Claude plain and streamed, the translated Anthropic stream, the OpenAI stream, Responses plain and streamed), and `env-b` exactly ($0.002012). See problem 1 |
| 7 | Does revoking a key cut a running stream? | **Yes.** Both a Claude stream and a translated stream ended 0.5 s after the revoke (no `message_stop`). Sekisho then charged estimates for both ($0.003389 together), as plan 1c does |
| 8 | Does a config reload keep running streams? | **Yes.** A translated 8-chunk stream finished whole while a model entry was added |
| 9 | Claude Code's `count_tokens`? | For the OpenAI-only host, agentgateway answered itself (`{"input_tokens":8}`). For the Anthropic host it passed the call through with the provider key (the mock has no such endpoint, so it answered 502) |
| 10 | Latency? | **No difference beyond noise.** Medians over two rounds of 50 requests: 14.1 and 21.2 ms with the `llm:` block, 17.2 and 14.8 ms with today's per-environment routes (Docker Desktop, real hooks) |
| 11 | Can other `/env/<name>/…` routes coexist (plan 5's MCP and A2A)? | **Yes.** A normal route on `/env/env-a/mcp` won over the `llm:` block's `/env` prefix |

## Problems found

1. **A rate-limit descriptor whose entry can't be evaluated is dropped
   silently.** With the environment read from the `x-sekisho-env` header,
   nothing was charged ($0), with no error in either log: the model entry
   removes that header before agentgateway builds the descriptors, so the
   entry failed. Reading it from transformation metadata
   (`metadata.sekisho_env`) fixed it. The renderer must use only fields that
   still exist when the charge is built, and the e2e suite must keep
   asserting exact charges for every request shape.
2. **The router's "model not found" answer is OpenAI-shaped** even on the
   Anthropic route (`{"error":{"message":"Model not found",...}}`, 404).
   Today Sekisho refuses an unlisted model with an authorization rule. Claude
   Code shows the message either way; a plan can decide whether to refuse
   earlier, in `extAuthz`.

## Not tested

- The Gemini route: the mock has no Gemini endpoint. The router classifies
  `:generateContent` and `:streamGenerateContent` paths, and the rewrite
  keeps the query (`?alt=sse`).
- Bedrock and Azure providers as model entries, with each credential shape
  (AWS access keys, the gateway's cloud identity, Entra service principals).
  Model entries take `params.awsRegion`, the `azure*` parameters and `auth`.
- Scale: the router scans model entries in order for each request, and the
  config grows with environments times models.
- Admin prices when the provider reports a dated model name (plan 1c's
  rule), the `invalid` key state, budget refusal messages, and the bare
  latency route.

## What this means for the design

- **The one-provider-per-format limit can be lifted in release 1** with
  agentgateway v1.7.0. Whether to lift it, and what Sekisho's data model
  allows (for example, the same model name from different providers in
  different environments), is the owner's call.
- **The renderer would change shape:** one `llm:` block with an entry per
  environment and model, instead of a route per environment and format. The
  hooks stay the same, except that the environment comes from the path
  through CEL, not a literal per route. The client-facing URLs
  (`/env/<name>/anthropic`, `/openai`, `/gemini`) don't change, so neither
  does delivery (plan 4).
- **The format segment in the URL no longer picks a provider.** Any model in
  the environment is reachable from any client format agentgateway can
  translate to it: Messages and Responses to Chat Completions, and Chat
  Completions to Messages. Gemini requests go only to Gemini-format
  providers.
- **Environment names must stay `[a-z0-9-]+`**: the allow-list and the
  rewrite rely on it.
- Model routing between providers (failover, weights) is still release 2,
  but the same block carries it (`virtualModels`).
