# Plan 1d: Open-weight hosts, and providers chosen by model — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An environment lists models from any providers, so a team uses
Claude and an open-weight model rented from a host such as Scaleway side by
side. An OpenAI-compatible provider says which APIs its host speaks and
reaches every coding tool, passed through or translated. Admins pick known
hosts from presets.

**Architecture:**
- **One `llm:` block serves every environment's model routes**, in the shape
  risk 9's spike proved (`.private/research/spike-risk-9.md`). Each
  provider is written once, with its credential, in the block's
  providers list (`llm.providers`; D138). Each
  environment and model gets one entry in `llm.models`, which names its
  provider and matches an `x-sekisho-env` header. The client-facing URLs
  (`/env/<name>/anthropic|openai|gemini/…`) don't change.
- **Policies run in agentgateway's fixed order, on the client's own path:**
  1. `extAuthz`, told the environment (from the path) and the model
     (`llm.requestModel`);
  2. an authorization rule that admits only POST to the model endpoints,
     with no query but `beta=true` or `alt=sse`;
  3. the rate limit and `ext_proc`, unchanged, except that charges read
     the environment from request metadata;
  4. a transformation that sets the header and the metadata, rewrites the
     path to the standard endpoint and removes the client's credentials.
  The model router then picks the environment's entry.
- **Sekisho refuses the model, not the router.** The `extAuthz` hook knows
  each environment's models and which client APIs reach each one. A model
  the environment doesn't list gets Sekisho's 404, and a model the client's
  API can't reach gets a 400 that says why. The router's OpenAI-shaped 404
  stays only as a backstop.
- **Providers lose their route format.** One Bedrock or Azure provider
  serves every tool. Default cache prices follow the model (Claude keeps
  Anthropic's ratios), not the provider's route. An OpenAI-compatible
  provider has its host's APIs and a catalog key. A preset fills both in.

**Tech Stack:** as plans 1–2 (Rust 1.99.1, edition 2024, axum 0.8.9, tonic
0.14.6, sqlx 0.9.0, serde_json 1.0.154, serde_yaml_ng 0.10.0, jsonschema
0.60.1, testcontainers 0.28.0). No new dependencies. PostgreSQL 18.
agentgateway v1.7.0 (`26f5aeb`). Dex v2.46.1 in the e2e stack.

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`:
sections 8, 9.2 ("Default models"), 9.3 ("Bedrock and Azure providers",
"Each environment chooses a provider by model", "Open-weight models",
"Prices"), 9.4 ("How the model routes are built from plan 1d"), 11, risk 9,
and section 14's open-weight bullets (D109–D120, D135–D140). Research:
`.private/research/open-weight-providers.md` and
`.private/research/spike-risk-9.md`. Plans 1, 1b, 1c and 2 for every
interface this plan changes.

**Starting point:** `main` at `6510588` (plan 2 complete with its review
fixes), plus this plan's decisions in the docs audit.

**Out of scope:**
- environments' default models and labels as stored fields (plan 3, which
  uses this plan's `reaches_format`);
- writing each tool's model settings (plan 4), and the shape of Sekisho's
  refusals in each client's own error format (plan 4, with risk 5, if a
  tool shows Sekisho's JSON badly);
- one model ID from two hosts: model names stay the IDs providers know
  (D114, amended below); aliases come with release 2's model routing;
- model routing between providers: fallbacks and weights (release 2);
- refusing built-in-provider models the catalog can't price (plan 6);
- an OpenAI-compatible provider without a credential (Ollama and vLLM
  take any placeholder key);
- Azure Entra and managed-identity sign-in, and Claude on Foundry, end to
  end: they need real Azure accounts (plan 1b's manual check). This plan
  renders and schema-checks them only.

## What ACH and Obot do (rule 7)

Read on 2026-11-15, both clones fetched first: ACH `f3e9348` (v1.1.17), Obot
`7df51969c`.

| Question | ACH | Obot | Sekisho |
|---|---|---|---|
| A team's models across providers | Environment models are LiteLLM `model_name`s in an access group per environment (`ach-env-<env>`); LiteLLM routes each name to its deployment (`internal/litellm/accessgroups.go`, `api/ach/v1alpha1/environment_types.go`) | One gateway URL; names `provider/model`, bare IDs also accepted, and when several providers serve a bare ID the gateway picks one, preferring the model's maker (`docs/docs/llm-gateway/how-it-works.md`) | The environment lists Sekisho model names, which are unique, so nothing is picked silently. The URL keeps the environment |
| A model the caller may not use | LiteLLM's own 403, `team not allowed to access model`, OpenAI-shaped (`internal/forwarder/proxy/modelinfo_test.go`) | 403 for a model not granted, 404 for one that isn't available, in the request's API format (`docs/docs/llm-gateway/compatibility.md`) | Sekisho's 404 `model_not_found` in `extAuthz`, the same answer whether or not Sekisho has the model elsewhere. Both 403-vs-404 designs tell a caller which models exist; this one doesn't. Error shapes per client wait for plan 4 |
| A custom host's APIs | LiteLLM's provider list; nothing of ACH's own | A custom provider names one dialect (OpenAI, Anthropic, Gemini, Cohere) and the request types it serves (`custom_provider_config.allowed_requests`); with **Serves the OpenAI Responses API** off, Responses and Messages go through Chat Completions (`docs/docs/configuration/model-providers.md`) | The host's APIs, Chat Completions always plus Messages and Responses where served, each with an optional path (DeepSeek serves Messages at `/anthropic/v1/messages`). agentgateway passes through or translates |
| Base URLs | LiteLLM's | A base URL ending in `/v1` is saved without it, since the gateway adds `/v1` itself; changing it removes the provider's keys | Kept as the host documents it (`https://api.scaleway.ai/v1`), since agentgateway appends each endpoint to its path. Changing it needs the credential again (D69). User info, a query or a fragment is refused (D140) |
| Models without prices | LiteLLM's price list | Report tokens without spend and count toward no USD budget (`docs/docs/llm-gateway/audit.md`) | An OpenAI-compatible model needs prices unless agentgateway's catalog knows it under its host's catalog key, so a budget always bites |

## Global Constraints

- Everything in plans 1, 1b, 1c and 2 still applies, **except the one
  provider per API format per environment, which this plan lifts**:
  - agentgateway unmodified at v1.7.0, every rendered config validated
    against the vendored schema;
  - hooks fail closed;
  - PostgreSQL the only stateful dependency;
  - money in integer micro-USD, prices per 1,000,000 tokens;
  - each request charged exactly once;
  - **a Sekisho token (environment key, session JWT, refresh token) never
    reaches a provider**.
- **The rendered shape (D120, D137, D138; values fixed):**

  ```yaml
  config: {modelCatalog: [...]}          # as today, when any model has admin prices
  gateways:
    sekisho: {port: 3000}
  llm:
    gateways: sekisho
    pathPrefix: /env
    policies:
      extAuthz:
        host: <authz_http>
        protocol: {http: {
          addRequestHeaders:
            x-sekisho-env: 'request.path.split("/")[2]'
            x-sekisho-model: 'llm.requestModel'
          metadata: {key: 'response.headers["x-sekisho-key"]', person: 'response.headers["x-sekisho-person"]'}}}
        includeRequestHeaders: [authorization]
        failureMode: deny                # allow with fail_open_authz
      authorization:
        rules:
        - require: <MODEL_ROUTE_RULE>
      remoteRateLimit: <as today; the env entry is metadata.sekisho_env>
      extProc: <as today>
      transformations:
        request:
          set:
            x-sekisho-env: 'request.path.split("/")[2]'
            ":path": 'request.pathAndQuery.regexReplace("^/env/[a-z0-9-]+/(anthropic|openai|gemini)/", "/env/")'
          remove: [authorization, x-api-key, api-key, x-goog-api-key]
          metadata: {sekisho_env: 'request.path.split("/")[2]'}
    providers:                          # one per provider some environment uses, sorted by name
    - name: <provider name>
      provider: anthropic | openAI | gemini | bedrock | azure | {custom: {providerOverride, formats}}
      params: {baseUrl?, awsRegion?, azureResourceName?, azureResourceType?, azureProjectName?, tokenize: true}
      defaults: {auth: <as backendAuth today>}
    models:                             # one per environment and model: by environment name, then the environment's order
    - id: <env>/<model>
      name: <model>
      provider: {reference: <provider name>}
      matches: [{headers: [{name: x-sekisho-env, value: {exact: <env>}}]}]
      requestHeaders: {remove: [x-sekisho-env]}
  routes:                               # only with bare_route (the e2e latency test)
  - {gateways: sekisho, name: bare-openai, ...}
  ```

  `MODEL_ROUTE_RULE`, one CEL expression:

  ```
  request.method == 'POST'
    && request.path.matches('^/env/[a-z0-9-]{1,63}/(anthropic/v1/messages(/count_tokens)?|openai/v1/(chat/completions|responses)|gemini/v1(alpha|beta)?/models/[A-Za-z0-9._-]+:(generateContent|streamGenerateContent|countTokens))$')
    && request.pathAndQuery.matches('^[^?]*([?]beta=true|[?]alt=sse)?$')
  ```

  Each piece that the shape relies on is validated with
  `bash .claude/skills/working-with-agentgateway/validate.sh` once, and one
  field broken on purpose to prove the check bites.
- **Base URLs as rendered:** `scheme://host:port[path]`, never with user
  info, a query or a fragment, which agentgateway v1.7.0 refuses when it
  loads the file (`types/local.rs`, `apply_base_url`), holding back every
  environment's config. A built-in Anthropic or OpenAI provider's base URL
  without a path gets `/v1`; Gemini, Bedrock and Azure keep none, since
  their endpoint paths are absolute. No base URL: no `baseUrl`, so the
  provider's own host is used.
- **Which client API reaches which model (D135):** from agentgateway
  v1.7.0's `CHAT_TRANSLATIONS` and `supported_chat_formats`
  (`crates/agentgateway/src/llm/mod.rs`):

  | Client API | Reaches |
  |---|---|
  | Anthropic Messages (and `count_tokens`) | every provider kind |
  | OpenAI Chat Completions | every provider kind |
  | OpenAI Responses | every kind except Anthropic, and Claude on Azure (deployments starting with `claude`, which Foundry serves only through Messages); there is no Responses → Messages translation |
  | Gemini (`generateContent`, `streamGenerateContent`, `countTokens`) | Gemini providers only |

  A format's default model (plan 3) must be reached by every API of that
  format: Anthropic by Messages; Gemini by Gemini; and OpenAI by
  both Chat Completions and the Responses API, since Codex sends Responses (D136).
- **Sekisho's refusals of a model (D135):**

  | Case | Status | Body |
  |---|---|---|
  | The environment doesn't list the model, or the request names none | 404 | `{"error": "model_not_found", "message": "this environment has no model named <model>"}`, the same whether or not Sekisho has the model elsewhere |
  | The client's API can't reach the model | 400 | `{"error": "api_not_served", "message": "<model> can't be reached through the <API>; use <the APIs that reach it>"}` |
  | Not a model endpoint | 404 | `{"error": "not_found", "message": "not a model endpoint"}` |

  The checks run in this order: credential (401), key and environment
  (403), model (404 or 400), budget (429). An unauthenticated caller
  learns nothing about an environment's models.
- **Default cache prices (D115, D139):** when an admin sets only input and
  output prices, or the catalog has no cache price:
  - Anthropic providers, Claude on Bedrock (`anthropic.claude` in the model
    ID) and Claude on Azure (names starting with `claude`): read 0.1, write
    1.25 times the input price;
  - OpenAI providers and every other Bedrock and Azure model: read 0.5,
    write 1.0;
  - Gemini: read 0.25, write 1.0;
  - OpenAI-compatible: read and write at the input price.

  Matching ignores case, as agentgateway's `is_anthropic_model` does
  (`crates/llm/src/bedrock.rs:64`, `crates/llm/src/azure.rs:45`).
- **An OpenAI-compatible provider's host APIs (D113):** `chat_completions`
  always, plus `messages` and `responses` where the host serves them, each
  at most once, each with an optional path. A path is `/` followed by up to
  255 of `[A-Za-z0-9._~/-]`, with no empty, `.` or `..` segment. It is the
  whole upstream path, as in agentgateway's `formats[].path`. Rendered as
  `custom.formats`: `completions`, `messages`, `responses`. Editing the
  APIs or a path doesn't move the provider to another host, so it needs no
  credential.
- **Catalog keys:** the key agentgateway files a host's prices under. It is
  rendered as `providerOverride`, which is the provider's name when there
  is none, as today. It is `^[a-z0-9][a-z0-9._-]{0,63}$`. An
  OpenAI-compatible model needs input and output prices unless Sekisho's
  copy of the catalog has the model under its provider's catalog key
  (design 9.3).
- **Host presets (D112; values from agentgateway v1.7.0
  `crates/llm/src/custom.rs`, plus Scaleway from its own docs):**

  | id | Name | Base URL | APIs (path) | Catalog key |
  |---|---|---|---|---|
  | `baseten` | Baseten | `https://inference.baseten.co/v1` | chat, messages | `baseten` |
  | `cerebras` | Cerebras | `https://api.cerebras.ai/v1` | chat | `cerebras` |
  | `deepinfra` | DeepInfra | `https://api.deepinfra.com/v1/openai` | chat, messages (`/anthropic/v1/messages`) | `deepinfra` |
  | `deepseek` | DeepSeek | `https://api.deepseek.com/v1` | chat, messages (`/anthropic/v1/messages`), responses | `deepseek` |
  | `fireworks` | Fireworks | `https://api.fireworks.ai/inference/v1` | chat, messages, responses | `fireworks` |
  | `groq` | Groq | `https://api.groq.com/openai/v1` | chat, responses | `groq` |
  | `huggingface` | Hugging Face | `https://router.huggingface.co/v1` | chat, responses | `huggingface` |
  | `mistral` | Mistral | `https://api.mistral.ai/v1` | chat | `mistral` |
  | `ollama` | Ollama | none: the admin gives the server's URL | chat, responses | `ollama` |
  | `openrouter` | OpenRouter | `https://openrouter.ai/api/v1` | chat, messages, responses | `openrouter` |
  | `scaleway` | Scaleway | `https://api.scaleway.ai/v1` | chat | none |
  | `togetherai` | Together | `https://api.together.xyz/v1` | chat | `togetherai` |

  A preset fills in the kind (`openai_compatible`), base URL, APIs and
  catalog key, unless the request gives them. The fields stay editable.
  The list is re-checked whenever the agentgateway pin moves.
- **Claude on Azure:** a model whose name starts with `claude` (any case)
  on an Azure provider needs a Foundry endpoint and an Entra credential
  (a service principal or the gateway's cloud identity). This is checked
  when the model is added, and when the provider's credential or endpoint
  changes.
- **Model names (D114, amended):** unique across Sekisho, and the IDs
  providers know. `ModelName` keeps excluding `*`, which agentgateway's router
  treats as a wildcard.
- **Dependencies:** none new. If `Cargo.lock` changes anyway, run
  `bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
  before the commit and apply the pins it prints.
- **Hygiene:** LF line endings. Never `git add` anything under `.private/`,
  `.superpowers/` or `CLAUDE.local.md`; check
  `git status --short --ignored` before committing. Commit only the paths
  each task names.
- **Git:** work and commit directly on `main`, each commit after the user's
  yes; never push.
- **Bookkeeping after every task:**
  - tick its steps here;
  - append to `.superpowers/sdd/2026-11-15-plan-1d-open-weight-hosts/progress.md`;
  - keep the plans index row current;
  - add the commit to `CLAUDE.local.md`;
  - add an *As built* note wherever the code differs from this plan.
  - update `README.md` for anything the task lets people do or see, in
    the same task (the user's request, 2026-11-16).

  When the plan is done, an independent reviewer (fresh context, the most
  capable model) reviews its whole range (the user's standing request):
  the code, and `docs/` and the README for correctness and completeness
  against the code as built (the user's request, 2026-11-16).

## Review Focus

1. **A client sends its own `x-sekisho-env` or `x-sekisho-model`**, naming
   another environment or model. agentgateway overwrites both (the
   transformation's `set`, `extAuthz`'s `addRequestHeaders`), so a key for
   one environment never reaches another's models. Tests:
   `client_headers_never_choose_the_environment` (Task 3),
   `spoofed_headers_cannot_cross_environments` (Task 6).
2. **A model outside the environment**, whether another environment's or
   unknown to Sekisho. Both get the same 404 from Sekisho, and nothing
   reaches a provider. Tests:
   `a_model_outside_the_environment_is_not_found` (Task 5),
   `an_unlisted_model_is_refused_by_sekisho` (Task 6).
3. **A query string carrying a credential** (Gemini's `?key=`, also
   percent-encoded), or any query but `beta=true` and `alt=sse`. It is
   refused before any provider. Tests: `only_two_queries_pass_the_rule`
   (Task 3), `a_query_never_carries_a_token_to_a_provider` (Task 6).
4. **A provider base URL with user info, a query or a fragment.**
   agentgateway refuses such a `baseUrl` when it loads the file, which
   would freeze every environment's config. Such URLs are refused when a
   provider is saved, and never rendered for rows saved before this plan.
   Tests: `base_urls_with_user_info_query_or_fragment_are_refused`
   (Task 4), `base_urls_render_without_user_info_query_or_fragment`
   (Task 3).
5. **Codex asks for Claude on the Anthropic provider or on Foundry**, which
   no translation reaches. It gets Sekisho's 400 naming the APIs that work,
   not agentgateway's conversion error. Tests:
   `responses_cannot_reach_claude_on_anthropic_or_foundry` (Task 5),
   `codex_gets_a_clear_answer_for_claude` (Task 6).

---

### Task 1: Client APIs, reach and host APIs

**Files:**
- Modify: `crates/sekisho-core/src/formats.rs`, `crates/sekisho-core/src/lib.rs`
- Create: `crates/sekisho-core/src/presets.rs`
- Test: unit tests in both files

**Interfaces:**
- Consumes: `ApiFormat`, `ProviderKind`, `EnvName` (plan 1).
- Produces (`sekisho_core::formats`):
  - `ClientApi::{Messages, ChatCompletions, Responses, Gemini}`, with `as_str` `messages` / `chat_completions` / `responses` / `gemini`, and `described()`: `Anthropic Messages API` / `Chat Completions API` / `Responses API` / `Gemini API`.
  - `ClientApi::of_route(path: &str) -> Option<ClientApi>`: the client's full path (no query) when it is exactly a model endpoint that `MODEL_ROUTE_RULE` admits. `count_tokens` is `Messages`; Gemini's `countTokens` is `Gemini`. The environment segment must parse as an `EnvName`.
  - `ApiFormat::client_apis(self) -> &'static [ClientApi]`: Anthropic `[Messages]`, OpenAi `[ChatCompletions, Responses]`, Gemini `[Gemini]`.
  - `is_claude(kind: ProviderKind, model: &str) -> bool`: the matching rules in Global Constraints (always true for Anthropic, false for the others).
  - `reaches(api: ClientApi, kind: ProviderKind, model: &str) -> bool`: the reach table.
  - `reaches_format(format: ApiFormat, kind: ProviderKind, model: &str) -> bool`: every API of the format reaches the model.
  - `HostApi::{ChatCompletions, Messages, Responses}` (`as_str` `chat_completions` / `messages` / `responses`, `parse`); `HostApiPath { api: HostApi, path: Option<String> }`; `HostApis`, whose `HostApis::new(Vec<HostApiPath>) -> Result<HostApis, String>` enforces the rules in Global Constraints and sorts by API (chat, messages, responses). Also `HostApis::chat_only()`, `iter()` and `get(HostApi) -> Option<&HostApiPath>`.
- Produces (`sekisho_core::presets`): `HostPreset { id, name: &'static str, base_url: Option<&'static str>, apis: &'static [(HostApi, Option<&'static str>)], catalog_key: Option<&'static str> }`; `PRESETS: [HostPreset; 12]` in the table's order; `preset(id: &str) -> Option<&'static HostPreset>`; `HostPreset::host_apis(&self) -> HostApis`.
- `ProviderKind::formats()` stays until Task 4 removes it.

- [x] **Step 1: Write the failing tests**

```rust
// formats.rs
#[test] fn routes_are_classified_exactly() {
    // Some: /env/team-a/anthropic/v1/messages → Messages; …/messages/count_tokens → Messages;
    //   /env/team-a/openai/v1/chat/completions → ChatCompletions; …/openai/v1/responses → Responses;
    //   /env/team-a/gemini/v1beta/models/gemini-2.5-pro:generateContent | :streamGenerateContent
    //   | :countTokens, and v1 and v1alpha → Gemini.
    // None: /env/team-a/openai/v1/models, …/v1/embeddings, …/anthropic/v1/messages/batches,
    //   …/anthropic/v1/chat/completions, …/openai/v1/messages, …/openai/v1/responses/compact,
    //   gemini path on the openai segment, …/gemini/v1beta/models/a/b:generateContent,
    //   …/gemini/v2/models/m:generateContent, trailing slash, doubled slash, %2F in any segment,
    //   /env/Team-A/…, /env/-a/…, /env/a..b/../…, /env/<64 chars>/…, /env, /env/team-a, /bare/openai/v1/chat/completions.
}
#[test] fn reach_follows_agentgateway() {
    // Responses: Anthropic/claude-x false; Azure/claude-sonnet false, Azure/CLAUDE-x false, Azure/gpt-5 true;
    //   Bedrock/us.anthropic.claude-sonnet-4-5-v1:0 true; OpenAiCompatible true; Gemini true; OpenAi true.
    // Gemini: true only for ProviderKind::Gemini. Messages and ChatCompletions: true for every kind.
}
#[test] fn a_format_reaches_a_model_through_every_api() {
    // reaches_format(OpenAi, Anthropic, "claude-sonnet-4-5") == false (Responses can't);
    // reaches_format(OpenAi, Bedrock, "anthropic.claude-…") == true; reaches_format(Anthropic, Gemini, "gemini-2.5-pro") == true;
    // reaches_format(Gemini, OpenAiCompatible, "qwen3") == false.
}
#[test] fn claude_is_recognised_as_agentgateway_does() {
    // Bedrock: "anthropic.claude-3", "us.anthropic.claude-sonnet-4-5-v1:0", "ANTHROPIC.CLAUDE-x" true; "amazon.nova-pro" false.
    // Azure: "claude-sonnet-4-5", "Claude-x" true; "my-claude" false. OpenAi "claude-x" false.
}
#[test] fn host_apis_follow_their_rules() {
    // Ok: [chat]; [responses, chat] sorted to [chat, responses]; [chat, messages("/anthropic/v1/messages")].
    // Err: []; [messages]; [chat, chat]; paths "", "v1/x", "/a//b", "/a/./b", "/a/../b", "/a?b", "/a b", "/" + 256 chars.
}

// presets.rs
#[test] fn presets_match_agentgateway_and_are_valid() {
    // ids unique and in the table's order; every host_apis() Ok and includes chat;
    // every base URL https:// except ollama (None); scaleway has no catalog key;
    // deepseek: chat, messages at /anthropic/v1/messages, responses; preset("nope") None.
}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core`
Expected: compile errors for `ClientApi`, `reaches`, `HostApis`, `presets`.

- [x] **Step 3: Implement the types and functions above**

`of_route` splits on `/` and matches segments, with no regex dependency.
A comment on `reaches` names the agentgateway source it mirrors, and says
to re-check it on every agentgateway bump.

- [x] **Step 4: Run the tests to see them pass**

Run: `cargo test -p sekisho-core`
Expected: PASS.

- [x] **Step 5: Commit**

```bash
git add crates/sekisho-core/src/formats.rs crates/sekisho-core/src/presets.rs crates/sekisho-core/src/lib.rs
git commit -m "feat(core): client APIs, what reaches each model, host APIs and presets"
```

*As built (2026-11-15):*
- Additions to the interfaces: `ClientApi::ALL` (in `as_str`'s order,
  for Task 5's 400, which lists the APIs that reach a model) and
  `HostApi::ALL`. `HostApi` derives `Ord` in its listing order, which is
  how `HostApis::new` sorts.
- `of_route` takes the path without its query, as the interface says, and
  returns `None` for a path that still has one
  (`…/messages?beta=true`), so Task 5 strips the query first. The tests
  also refuse `…/models/:generateContent` (no model), `…:embedContent`,
  `//env/…` and the `/v1/messages` root.
- `HostApis::new` checks duplicates, then Chat Completions, then paths;
  its errors name the API, never the path (as plan 1's M1).
- Checked again against agentgateway v1.7.0 before writing: Claude on
  Bedrock is reached by Responses because Sekisho renders Bedrock with the
  default `RuntimePreferred` endpoint and agentgateway's Runtime chat uses
  Converse (`AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE` unset); on Mantle a
  Claude model gets only Messages. `count_tokens` reaches every provider:
  agentgateway estimates it locally when the provider has no count of its
  own. The `reaches` doc comment says both.
- The presets test compares `PRESETS` with the table written out
  separately, row by row, and checks catalog keys against
  `^[a-z0-9][a-z0-9._-]{0,63}$`'s alphabet.

### Task 2: Prices by model

**Files:**
- Move: `crates/sekisho-hooks/catalog/agentgateway-v1.7.0.model-catalog.json` → `crates/sekisho-core/catalog/`, and `crates/sekisho-hooks/src/catalog.rs` → `crates/sekisho-core/src/catalog.rs`
- Modify: `crates/sekisho-core/src/pricing.rs`, `crates/sekisho-core/src/formats.rs`, `crates/sekisho-core/src/lib.rs`, `crates/sekisho-hooks/src/lib.rs`, `crates/sekisho-hooks/src/ratelimit.rs`, `crates/sekisho-store/src/models.rs`, `crates/sekisho-gateway/src/snapshot.rs`, `crates/sekisho-gateway/src/render.rs`, `.claude/skills/working-with-agentgateway/SKILL.md` (the catalog's new path)
- Test: `pricing.rs` and `catalog.rs` unit tests, `crates/sekisho-store/tests/providers_models.rs`, `crates/sekisho-hooks/tests/ratelimit.rs`, `crates/sekisho-gateway/tests/render.rs`

**Interfaces:**
- Consumes: Task 1's `is_claude`; plan 1c's `ModelPrices`, `Rates`, `ModelPricing`, `PricedModel`.
- Produces (`sekisho_core`):
  - `pricing::CacheDefaults::{Anthropic, OpenAi, Gemini, InputPrice}` and `CacheDefaults::for_model(kind: ProviderKind, model: &str) -> CacheDefaults`, following the rules in Global Constraints.
  - `ModelPrices::rates(&self, defaults: CacheDefaults) -> Rates`, replacing `rates(ApiFormat)`. Ratios as fractions: Anthropic (1/10, 5/4), OpenAi (1/2, 1), Gemini (1/4, 1), InputPrice (1, 1). Rounded half up as before.
  - `ProviderKind::catalog_key(self) -> Option<&'static str>`: `anthropic`, `openai`, `gcp.gemini`, `aws.bedrock`, `azure`; `None` for OpenAI-compatible.
  - `catalog::rates(catalog_key: &str, defaults: CacheDefaults, model: &str) -> Option<Rates>` and `catalog::knows(catalog_key: &str, model: &str) -> bool` (both input and output prices present).
- Produces (`sekisho_store`): `ModelPricing { provider: ProviderName, kind: ProviderKind, catalog_key: Option<String>, cache: CacheDefaults, prices: Option<ModelPrices> }`. Its `catalog_key` is `kind.catalog_key()` until Task 4 adds providers' own keys.
- Produces (`sekisho_gateway`): `PricedModel { provider, kind, catalog_key: String, model, prices, cache: CacheDefaults }`. Its `catalog_key` is the key the inline catalog files the model under: the kind's own key, or for OpenAI-compatible the provider's name (its `providerOverride`).

- [x] **Step 1: Write the failing tests**

```rust
// pricing.rs
#[test] fn cache_defaults_follow_the_model() {
    // (Anthropic, "claude-x") → Anthropic; (Bedrock, "us.anthropic.claude-…") → Anthropic;
    // (Bedrock, "amazon.nova-pro") → OpenAi; (Azure, "claude-sonnet") → Anthropic; (Azure, "gpt-5") → OpenAi;
    // (OpenAi, _) → OpenAi; (Gemini, _) → Gemini; (OpenAiCompatible, "claude-lookalike") → InputPrice.
}
#[test] fn default_cache_rates_follow_the_defaults() {
    // input 3_000_000: Anthropic → 300_000 / 3_750_000; OpenAi → 1_500_000 / 3_000_000;
    // Gemini → 750_000 / 3_000_000; InputPrice → 3_000_000 / 3_000_000; explicit 1 / 2 win for each.
}
// catalog.rs (moved tests kept, plus)
#[test] fn the_catalog_is_read_by_key() {
    // rates("togetherai", InputPrice, <a togetherai model in the copy>) is Some, its missing cache prices at input;
    // knows("togetherai", that model); !knows("scaleway", that model); !knows("togetherai", "no-such-model").
}

// crates/sekisho-store/tests/providers_models.rs
#[tokio::test] async fn model_pricing_names_the_cache_defaults_and_catalog_key() {
    // Bedrock model "anthropic.claude-x" → cache Anthropic, catalog_key Some("aws.bedrock");
    // OpenAI-compatible model → cache InputPrice, catalog_key None.
}

// crates/sekisho-hooks/tests/ratelimit.rs
#[tokio::test] async fn an_open_weight_models_cache_reads_cost_its_input_price() {
    // OpenAI-compatible model at $1 / $2, no cache prices; reported input 1_000 with cache_read 600, output 10:
    // charged (400 + 600) × 1 + 10 × 2 = 1_020 micro-USD.
}
```

Update `inline_catalog_carries_cache_rates` (render.rs): an OpenAI-compatible
model's inline `cacheRead` and `cacheWrite` are its input price.

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core -p sekisho-store -p sekisho-hooks -p sekisho-gateway`
Expected: compile errors for `CacheDefaults` and `catalog::rates`.

- [x] **Step 3: Move the catalog and change every caller**

`git mv` both catalog files; the hooks crate no longer has a `catalog`
module. Then fix the callers:
- the rate-limit service uses `catalog::rates(p.catalog_key?, p.cache, model)`;
- the store computes `cache` from the model's kind and name;
- the snapshot and renderer file inline prices under `PricedModel::catalog_key`.

In the skill, the bump steps name the new path.

- [x] **Step 4: Run every test**

Run: `cargo test --workspace`
Expected: PASS (Docker Desktop running for the store tests).

- [x] **Step 5: Commit**

```bash
git add crates/sekisho-core crates/sekisho-hooks crates/sekisho-store/src/models.rs crates/sekisho-store/tests/providers_models.rs crates/sekisho-gateway/src crates/sekisho-gateway/tests/render.rs .claude/skills/working-with-agentgateway/SKILL.md
git commit -m "feat: default cache prices follow the model; the catalog copy moves to sekisho-core"
```

*As built (2026-11-15):*
- Two more test files change, and go in the commit:
  `crates/sekisho-gateway/tests/snapshot.rs` (its three `PricedModel`
  expectations take `catalog_key` and `cache`) and the golden
  `crates/sekisho-gateway/tests/golden/basic.yaml`, whose OpenAI-compatible
  `mock-model` now has `cacheRead: '3'` (its input price) instead of
  `'1.5'`. That one line is the whole golden diff, reviewed by hand. In
  `render.rs` the vLLM model's expected `cacheRead` moves from `0.05` to
  `0.1` too.
- `CacheDefaults::for_model` checks `is_claude` first, so Anthropic and
  Claude on Bedrock or Azure share one arm. The ratios moved into a private
  `CacheDefaults::ratios`.
- The store's model query no longer selects `p.api_format`: nothing reads
  it there now. `create_model` still reads the provider's format for the
  Claude-on-Azure check until Task 4.
- The snapshot still leaves out a model whose provider was deleted since
  the list was read, with its own check now that `format` is gone.
- Extra tests: `every_kind_has_its_catalog_key` (each kind's key is in the
  copy), `entries_without_both_prices_are_left_out`, a Gemini rounding
  case, one cache price given and the other defaulted, and a non-Claude
  Bedrock model's inline rates (OpenAI's ratios). The rate-limit rig gains
  an OpenAI-compatible `qwen-host` with `qwen3` at 1 / 2.
- The rate-limit test also failed on behaviour: run on `164aa30` with only
  the test file changed, it charged 720 micro-USD (cache reads at half
  price), not 1,020.
- The skill's bump step names both new paths
  (`crates/sekisho-core/catalog/…` and `crates/sekisho-core/src/catalog.rs`);
  Task 7 adds the re-checks of the reach table, presets and `is_claude`.

### Task 3: One `llm:` block

**Files:**
- Modify: `crates/sekisho-gateway/src/snapshot.rs`, `crates/sekisho-gateway/src/render.rs`
- Replace: `crates/sekisho-gateway/tests/golden/` (the basic golden config)
- Test: `crates/sekisho-gateway/tests/render.rs` (rewritten for the new shape), `crates/sekisho-gateway/tests/snapshot.rs`

**Interfaces:**
- Consumes: Task 1's `HostApis`; Task 2's `PricedModel`; plan 1b's `ProviderCredential`, `ProviderOptions`; `Store::provider_with_credential`.
- Produces (`sekisho_gateway`):
  - `ProviderEntry { name: ProviderName, kind: ProviderKind, base_url: Option<String>, options: ProviderOptions, credential: ProviderCredential, apis: HostApis, catalog_key: Option<String> }`. Its `Debug` shows only the credential's kind. Until Task 4, `apis` is `chat_only()` for OpenAI-compatible providers, and `catalog_key` is `None`.
  - `ModelEntry { env: EnvName, model: ModelName, provider: ProviderName }`.
  - `GatewaySnapshot { providers: Vec<ProviderEntry>, models: Vec<ModelEntry>, priced_models: Vec<PricedModel>, hooks: HookTargets }`. `providers` is sorted by name and holds only providers some environment uses, each read once with its credential. `models` is sorted by environment name, then the environment's own order. `EnvRoutes` and `ModelRoute` are gone.
  - `render(&GatewaySnapshot, &RenderOptions) -> String` (signature unchanged), giving the shape in Global Constraints. `pub const MODEL_ROUTE_RULE: &str` holds the rule's CEL text.
  - Header names used by Task 5: `x-sekisho-env` and `x-sekisho-model`, added to the hook request.
- The bare route (`bare_route`) stays a hook-free top-level route to the provider of the first model entry whose kind is OpenAI or OpenAI-compatible. It renders as an ordinary route with an `ai` backend, as today.

- [x] **Step 1: Write the failing render tests**

```rust
#[test] fn basic_matches_golden_and_schema() { /* two environments, three models, two providers; golden file; validate() Ok */ }
#[test] fn each_provider_is_written_once() {
    // 3 environments each listing 2 models of provider p (key "k-unique-1"): llm.providers.len() == 1,
    // YAML contains "k-unique-1" exactly once; 6 model entries each naming {reference: p}.
}
#[test] fn model_entries_match_their_environment() {
    // id "<env>/<model>", name model, matches [{headers:[{name:"x-sekisho-env", value:{exact: env}}]}],
    // requestHeaders.remove == ["x-sekisho-env"]; order: env name, then the environment's own model order.
}
#[test] fn client_headers_never_choose_the_environment() {
    // extAuthz addRequestHeaders x-sekisho-env and x-sekisho-model are the CEL in Global Constraints
    // (from the path and llm.requestModel, never request.headers); the transformation sets x-sekisho-env
    // from the path and the metadata sekisho_env likewise.
}
#[test] fn charges_read_the_environment_from_metadata() {
    // every remoteRateLimit descriptor's env entry is "metadata.sekisho_env"; key/person from extauthz.*.
}
#[test] fn only_two_queries_pass_the_rule() {
    // the authorization rule is exactly MODEL_ROUTE_RULE, which contains 'request.method == \'POST\''
    // and '([?]beta=true|[?]alt=sse)?$'.
}
#[test] fn client_credentials_are_removed_before_the_provider() {
    // transformations.request.remove == ["authorization", "x-api-key", "api-key", "x-goog-api-key"].
}
#[test] fn each_kind_renders_its_provider_block() {
    // anthropic / openAI / gemini; custom {providerOverride: <name>, formats:[{type: completions},
    //   {type: messages, path: "/anthropic/v1/messages"}, {type: responses}]} from HostApis;
    // bedrock params.awsRegion; azure params azureResourceName/azureResourceType (openAI | foundry)/azureProjectName;
    // every provider params.tokenize == true; the whole config validates.
}
#[test] fn built_in_kinds_get_their_base_path() {
    // anthropic base "https://proxy.example.com" → baseUrl "https://proxy.example.com:443/v1";
    // openai "http://h:8000/v1/" → "http://h:8000/v1"; gemini/bedrock/azure "http://mock:8000" → "http://mock:8000";
    // no base URL → no baseUrl.
}
#[test] fn base_urls_render_without_user_info_query_or_fragment() {
    // "https://u:p@h.example/v1?x=1#f" (a row saved before Task 4) → "https://h.example:443/v1".
}
#[test] fn each_credential_renders_its_auth() { /* defaults.auth: key / aws keys (+session token) / azure clientSecret / aws {} / azure implicit */ }
#[test] fn cloud_credentials_never_render_for_other_kinds() { /* as plan 1b: the schema refuses the block */ }
#[test] fn bare_route_skips_the_hooks() { /* routes[0] "bare-openai": no extAuthz/remoteRateLimit/extProc, no tokenize */ }
#[test] fn an_environment_without_models_renders_no_entries() {}
// kept, adapted: hooks_fail_closed_by_default, fail_open_option_switches_modes, each_hook_fails_open_on_its_own,
// mutation_is_rejected_by_schema, validation_errors_never_echo_config_values, render_is_deterministic,
// usd_strings_are_exact, debug_output_hides_provider_keys, descriptors_report_each_measure,
// spend_is_charged_to_the_key_extauthz_verified, descriptors_name_the_person, inline_catalog_carries_cache_rates.
```

In `snapshot.rs`: `snapshot_reflects_the_store` (each provider once, an entry per
environment and model, the environment's order kept) and
`a_credential_renders_with_the_settings_saved_with_it` (kept).

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-gateway`
Expected: compile errors for `ProviderEntry` and `ModelEntry`.

- [x] **Step 3: Implement `build_snapshot` and `render` for the new shape**

Keep the one-read-per-provider rule (`provider_with_credential`, cached by
id). Build `baseUrl` from the parsed parts only (`Upstream`). Delete the
per-route renderer, except the `ai` backend that the bare route still
needs.

- [x] **Step 4: Run the tests to see them pass**

Run: `cargo test -p sekisho-gateway`
Expected: PASS.

- [x] **Step 5: Validate the golden config with the skill's script, and once more with one field broken**

Run: `bash .claude/skills/working-with-agentgateway/validate.sh crates/sekisho-gateway/tests/golden/<basic>.yaml`
Expected: `VALID`. Then rename `pathPrefix` to `pathPrefx` in a scratch
copy and run it again. Expected: a schema error.

- [x] **Step 6: Run plans 1, 1b, 1c and 2's end-to-end suites on the new shape**

Run, with Docker Desktop and the offline image build that
`CLAUDE.local.md` describes for this machine:
`docker compose -f e2e/docker-compose.yml up -d --no-build --wait`, then
`cargo test -p sekisho-e2e -- --ignored --test-threads=1`, then
`docker compose -f e2e/docker-compose.yml down -v`.
Expected: 39 passed. A test that fails only because the router now answers
an unlisted model with its own 404 (not the old authorization rule's 403)
is updated to expect 404 and to still assert that nothing reached the
mock. Note each such change in the log. The spike put credentials on each
model entry; this shape puts them on the provider (`defaults.auth`). If
the mock doesn't see the provider's credential, stop and ask the user,
since D138 rests on it.

- [x] **Step 7: Commit**

```bash
git add crates/sekisho-gateway crates/sekisho-e2e/tests/e2e.rs
git commit -m "feat(gateway): one llm block serves every environment's model routes"
```

*As built (2026-11-15):*
- Checked in agentgateway v1.7.0 (`types/local.rs`) before writing: a
  model entry that names a provider (`provider: {reference}`) takes the
  provider's `params`, its `defaults.auth` and its TLS
  (`apply_provider_reference`), and a custom provider without a
  `providerOverride` gets the provider's name. An explicit
  `gateways: sekisho` takes the same attached path as the spike's implicit
  `default` gateway (`convert_attached_llm`, policies on the route), so the
  policy order the spike proved holds.
- `ProviderEntry.apis` is `HostApis::chat_only()` for every kind until
  Task 4; only OpenAI-compatible providers render it (`custom.formats`).
- A Bedrock or Azure provider without its setting renders a `params`
  field the schema refuses (`unsupported`), so such a config is never
  published: agentgateway v1.7.0 refuses the whole file without
  `awsRegion` or Azure's resource ("bedrock requires aws_region"). The old
  per-route shape had the same guarantee through `bedrock: {}`. Test:
  `a_cloud_provider_without_its_setting_never_validates`.
- Tests beyond the brief's list: `a_cloud_provider_without_its_setting_never_validates`;
  `snapshot.rs`'s `bedrock_routes_carry_their_credential_and_format`
  became `a_bedrock_provider_carries_its_credential_and_region` (kept
  rather than dropped: it is the only store-to-YAML check of AWS keys and a
  region). `snapshot_reflects_the_store` adds a provider no environment
  uses (left out, its key never rendered) and a second environment sharing
  both providers. Old render tests whose subject is gone were dropped or
  folded in: per-route names, `routes_match_only_posts` (the rule; the bare
  route's match is still checked), `each_format_names_its_model_endpoints`
  (the router classifies paths; the bare route's `ai.routes` is still
  checked), `routes_follow_the_provider_format`,
  `built_in_kinds_with_a_base_url_always_get_a_path_prefix` (now
  `built_in_kinds_get_their_base_path`), `environment_backends_tokenize`
  and `cloud_identity_gets_explicit_auth_even_with_a_base_url` (both
  folded into `each_kind_renders_its_provider_block` and
  `each_credential_renders_its_auth`).
- Validation reports anything wrong inside `llm:` as one `anyOf` failure
  at `/llm` (the schema allows `llm: null`), so
  `validation_errors_never_echo_config_values` expects `/llm` there; the
  messages still quote no value.
- The YAML writes `:path` as a plain key (`:path: request.pathAndQuery…`),
  valid YAML that agentgateway reads.
- `crates/sekisho-server/tests/api.rs`: two assertions looked for the old
  route (`pathPrefix: /env/<env>/openai`); they look for the model entry
  (`id: <env>/mock-model`).
- `crates/sekisho-e2e/src/lib.rs`: `wait_route_at` waited for the
  environment's route by probing a model it doesn't list until the answer
  stopped being 404. Under one `llm:` block the router answers that probe
  404 whether or not the environment is live, and a probe for a listed
  model reaches the mock and is charged (the exact-spend tests would see
  it). The probe now only learns that the hook takes the key (no
  `"reason"` in the body), and the environment's model entries are looked
  up in the config the gateway agent wrote (`docker compose exec -T
  gateway-agent cat /config/config.yaml`, `gateway_config()`), then 500 ms
  for agentgateway's reload. Task 5's refusal bodies must keep having no
  `"reason"` key, or the probe would wait forever.
- Step 6 ran on an image built offline from host-vendored crates (this
  machine's Norton TLS scanning); e2e 39/39 twice. The one status change
  is `unlisted_model_never_reaches_the_provider`: 403 → 404 (the router),
  nothing reaching the mock, as expected.
- Step 5's `validate.sh` couldn't reach GitHub from this shell; its schema
  cache was seeded from the local agentgateway clone's
  `v1.7.0:schema/config.json`, byte-identical to the vendored schema.
- The commit adds `crates/sekisho-e2e/src/lib.rs` and
  `crates/sekisho-server/tests/api.rs` to the paths below.

### Task 4: Providers without a route format

**Files:**
- Create: `crates/sekisho-store/migrations/0008_providers_by_model.sql`
- Modify: `crates/sekisho-store/src/providers.rs`, `crates/sekisho-store/src/models.rs`, `crates/sekisho-store/src/environments.rs`, `crates/sekisho-store/src/lib.rs`, `crates/sekisho-core/src/formats.rs` (drop `ProviderKind::formats`), `crates/sekisho-gateway/src/snapshot.rs`, `crates/sekisho-server/src/api/providers.rs`, `crates/sekisho-server/src/api/mod.rs`, `crates/sekisho-e2e/src/lib.rs`, `crates/sekisho-e2e/tests/e2e.rs` (provider bodies without `format`)
- Test: `crates/sekisho-store/tests/providers_models.rs`, `crates/sekisho-store/tests/environments_keys.rs`, `crates/sekisho-server/tests/api.rs`, `crates/sekisho-gateway/tests/snapshot.rs`

**Interfaces:**
- Consumes: Task 1's `HostApis` and `presets`; Task 2's `catalog::knows`; Task 3's `ProviderEntry`.
- Migration 0008 drops `api_format` and its two checks. It adds `apis jsonb`
  (`[{"api": "chat_completions"}, {"api": "messages", "path": "/anthropic/v1/messages"}]`),
  set to `[{"api": "chat_completions"}]` for existing OpenAI-compatible
  rows and `NULL` for every other kind (checked). It also adds
  `catalog_key text` (checked by the pattern; `NULL` unless the kind is
  OpenAI-compatible).
- Produces (`sekisho_store`):
  - `NewProvider { name, kind, base_url, options, credential, allow_private_network, apis: Option<HostApis>, catalog_key: Option<String> }`, with no `format`. `apis` is required for OpenAI-compatible and refused for other kinds; so is `catalog_key`. `NewProvider::keyed` keeps its signature, giving OpenAI-compatible `chat_only()`.
  - `ProviderUpdate` gains `apis: Option<HostApis>` and `catalog_key: Option<Option<String>>`.
  - `Provider` loses `format` and gains `apis: Option<HostApis>` and `catalog_key: Option<String>`.
  - Validation errors in this order: `credential`, `region`, `endpoint`, `base_url`, `apis`, `catalog_key`, then the credential's own fields. `allowed_credentials` depends on the kind alone: Azure takes a key, a service principal or the cloud identity.
  - A `base_url` with user info, a query or a fragment is refused: `use a URL without user name, password, query or fragment`.
  - `create_model`:
    - an OpenAI-compatible model without prices is accepted only when `catalog::knows(provider.catalog_key, name)`; otherwise it gets the old "need prices" errors, which say a preset's catalog doesn't know the model;
    - a `claude*` model on Azure needs a Foundry endpoint (field `name`, the old Foundry message) and an Entra credential (field `name`, the old Entra message). The old rule that an Anthropic-format Azure provider's names start with `claude` is gone.
  - `update_provider` refuses:
    - on Azure, a key credential or a non-Foundry endpoint while the provider has `claude*` models (fields `credential` / `endpoint`, naming the models);
    - a `catalog_key` change that leaves an unpriced model unknown to the catalog (field `catalog_key`, naming the models).
  - `upsert_environment` no longer refuses two providers of one format.
  - `ModelPricing::catalog_key`: for OpenAI-compatible, the provider's own key.
- Produces (`sekisho_gateway`): `ProviderEntry::apis` and `catalog_key` come from the provider. `PricedModel::catalog_key` for OpenAI-compatible is the provider's catalog key, or its name when it has none.
- Produces (admin API):
  - `POST /api/v1/providers` takes `apis` (`[{"api": "...", "path": "..."?}]`), `catalog_key` and `preset` (a `presets` id, which fills in the kind, base URL, APIs and catalog key that aren't given). `format` is now an unknown field (400); an unknown preset is a 400 on `preset`.
  - `PATCH` takes `apis` and `catalog_key` (`null` removes it).
  - Provider bodies drop `format`, and add `apis` (`null` for kinds other than OpenAI-compatible) and `catalog_key`.
  - `GET /api/v1/provider-presets` (admins): `[{"id", "name", "base_url", "apis", "catalog_key"}]` in `PRESETS` order.

- [x] **Step 1: Write the failing tests**

```rust
// providers_models.rs
#[tokio::test] async fn one_bedrock_or_azure_provider_needs_no_format() { /* Bedrock with access keys, Azure Foundry with a service principal: created, listed without a format */ }
#[tokio::test] async fn an_open_weight_host_declares_its_apis() {
    // apis [chat, messages "/anthropic/v1/messages"] stored and read back; [] / [messages] refused on "apis";
    // apis on a Bedrock provider refused on "apis"; catalog_key "Bad Key" refused on "catalog_key".
}
#[tokio::test] async fn base_urls_with_user_info_query_or_fragment_are_refused() {
    // "https://u:p@h.example/v1", "https://h.example/v1?x=1", "https://h.example/v1#f": field "base_url", value not quoted; also on PATCH.
}
#[tokio::test] async fn a_preset_hosts_model_known_to_the_catalog_needs_no_price() {
    // provider catalog_key "togetherai", model <in the copy>: created without prices; "unknown-model" without prices: refused.
}
#[tokio::test] async fn changing_the_catalog_key_keeps_every_model_priced() {
    // a togetherai-keyed provider with an unpriced catalog model: PATCH catalog_key null, or "mistral": refused on
    // "catalog_key", naming the model; after the model gets prices: accepted.
}
#[tokio::test] async fn claude_on_azure_needs_foundry_and_entra() {
    // Azure OpenAI endpoint + "claude-sonnet": refused; Foundry + key + "claude-sonnet": refused; Foundry + service principal: ok;
    // then PATCH that provider to a key credential, or to an openai.azure.com endpoint: refused, naming claude-sonnet;
    // "gpt-5" on Azure OpenAI with a key: ok.
}
#[tokio::test] async fn migration_0008_keeps_existing_providers() {
    // run migrations 0001–0007 (Migrator with its migrations truncated), insert a Bedrock anthropic-format provider,
    // an Azure openai-format provider and an openai_compatible one with models; run all migrations;
    // all three list, the OpenAI-compatible one with apis [chat] and no catalog key; their models still price.
}
// environments_keys.rs
#[tokio::test] async fn an_environment_mixes_providers_of_one_format() { /* two OpenAI-compatible providers' models in one environment: saved */ }
// snapshot.rs
#[tokio::test] async fn host_apis_and_catalog_keys_reach_the_snapshot() {}
// crates/sekisho-server/tests/api.rs
#[tokio::test] async fn a_preset_fills_in_the_host() {
    // POST {"name":"scw","preset":"scaleway","api_key":"k"} → kind openai_compatible, base_url https://api.scaleway.ai/v1,
    // apis [{"api":"chat_completions","path":null}], catalog_key null; a given base_url wins over the preset's.
}
#[tokio::test] async fn presets_are_listed() { /* 12, in order; non-admin 403 */ }
#[tokio::test] async fn format_is_no_longer_a_provider_field() { /* POST with "format": 400 unknown field */ }
#[tokio::test] async fn a_hosts_apis_can_be_edited() { /* PATCH apis without a credential: 200; re-rendered */ }
```

Update the existing provider tests in `providers_models.rs` and `api.rs` that
name a format (plan 1b's route choice is gone).

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-store -p sekisho-server -p sekisho-gateway`
Expected: compile errors for `HostApis` on `NewProvider`, and the
migration test failing on `api_format`.

- [x] **Step 3: Write migration 0008, then change the store, snapshot and API**

- [x] **Step 4: Run every test**

Run: `cargo test --workspace`
Expected: PASS.

- [x] **Step 5: Commit**

```bash
git add crates/sekisho-store crates/sekisho-core/src/formats.rs crates/sekisho-gateway/src/snapshot.rs crates/sekisho-gateway/tests/snapshot.rs crates/sekisho-server crates/sekisho-e2e
git commit -m "feat: providers serve every tool; open-weight hosts declare their APIs; host presets"
```

*As built (2026-11-15):*
- `crates/sekisho-store/src/lib.rs` and `crates/sekisho-e2e/src/lib.rs`
  needed no change: no new store type is exported, and the e2e seed's
  provider body had no `format`. `e2e.rs` lost four `format` fields.
- Migration 0008's catalog key check is
  `catalog_key IS NULL OR (pattern AND kind = 'openai_compatible')`: the
  first form, without `IS NULL`, made every other kind's insert fail,
  since `NULL AND false` is false (the first test run: 38 failures).
- `[]` and `[messages]` can't reach the store: `HostApis::new` refuses
  them, so the store test asserts that and the API test answers 422 on
  `apis` (also an unknown API name, a `..` path and a repeated API).
- The admin API: `kind` is optional when `preset` is given (a preset is
  always `openai_compatible`; another kind with a preset is a 422 on
  `kind`; neither is a 422 on `kind`, where serde used to answer 400). An
  unknown preset is a 422 on `preset`, like every other field error here,
  and reported alone. An OpenAI-compatible provider posted without `apis`
  or a preset serves Chat Completions, so plan 1's bodies still work.
  `apis` answers as `[{"api", "path"}]`, `path` `null` when standard.
  `GET /api/v1/provider-presets` is `providers::list_presets`.
- Concurrency: `create_model` share-locks its provider, and
  `update_provider` reads the provider's models under its `for update`
  lock, so no model is added under settings an update is changing. The
  Claude-on-Azure and catalog-key refusals name the models (`; this
  provider serves …`, `… would have no prices …`).
- The "need prices" message no longer carries a run of spaces from a
  broken line continuation, and says whether the provider has a catalog
  key.
- Tests changed beyond the brief: `credentials_must_fit_the_kind` lost
  its four format cases and the Foundry-key case (Foundry takes a key for
  GPT now); `provider_addresses_are_checked` lost
  `http://203.0.113.10@10.1.2.3/v1` (user info is refused outright);
  `two_providers_same_format_rejected` and
  `bedrock_formats_count_per_provider` became
  `an_environment_mixes_providers_of_one_format` (two Bedrock providers
  too); the API's `provider_credentials_and_formats_are_validated` is
  `provider_credentials_are_validated`; core's two `formats()` tests became
  `path_segments`. `a_credential_renders_with_the_settings_saved_with_it`
  pauses `build_snapshot` on `environments`, not `models`, since
  `update_provider` now reads `models`.
- The e2e suites weren't run in this task (Task 6 runs them twice).

### Task 5: `extAuthz` checks the model

**Files:**
- Modify: `crates/sekisho-store/src/keys.rs` (`EnvAccess`, `auth_snapshot`), `crates/sekisho-hooks/src/cache.rs`, `crates/sekisho-hooks/src/authz.rs`, `crates/sekisho-e2e/tests/e2e.rs` (statuses now Sekisho's)
- Test: `crates/sekisho-hooks/tests/authz.rs`, `crates/sekisho-hooks/tests/cache.rs`, `crates/sekisho-store/tests/environments_keys.rs`

**Interfaces:**
- Consumes: Task 1's `ClientApi::of_route` and `reaches`; Task 3's `x-sekisho-model` header.
- Produces (`sekisho_store`): `EnvAccess` gains `models: Vec<EnvModel>`, where `EnvModel { name: ModelName, kind: ProviderKind }` is read in `auth_snapshot`'s transaction. A model's kind and name never change, so `ChangeKind::Environments` still covers every change to these lists.
- Produces (`sekisho_hooks`):
  - `CachedEnvironment` gains `models: HashMap<String, ProviderKind>`;
  - `pub const ROUTE_MODEL_HEADER: &str = "x-sekisho-model"`;
  - the hook reads its own request path through `ClientApi::of_route`, then refuses as Global Constraints' table says, in that order. The hook's doc comment says where the environment and model headers come from (agentgateway's CEL on the client's path and `llm.requestModel`, overwriting any client copy).
  - The 400's message lists the APIs that do reach the model, from `reaches`.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-hooks/tests/authz.rs (a helper sends the env and model headers and a model path)
#[tokio::test] async fn a_model_the_environment_lists_is_allowed() {}
#[tokio::test] async fn a_model_outside_the_environment_is_not_found() {
    // model of another environment vs a name Sekisho doesn't have: both 404, bodies byte for byte equal
    // apart from the model name; no x-sekisho-model header: 404 model_not_found.
}
#[tokio::test] async fn responses_cannot_reach_claude_on_anthropic_or_foundry() {
    // /openai/v1/responses for an Anthropic-kind model and for Azure "claude-sonnet": 400 api_not_served,
    // message names "Chat Completions API" and "Anthropic Messages API"; /openai/v1/chat/completions: allowed.
}
#[tokio::test] async fn the_gemini_api_reaches_only_gemini_models() { /* gemini path for an OpenAI model: 400; for a Gemini model: allowed */ }
#[tokio::test] async fn a_path_that_is_no_model_endpoint_is_refused() { /* GET-style /openai/v1/models: 404 not_found */ }
#[tokio::test] async fn the_model_check_comes_after_access() { /* a key for env b, unlisted model, env a: 403 wrong_environment, not 404 */ }
#[tokio::test] async fn a_used_up_budget_still_refuses_a_listed_model() { /* 429 as before */ }
// cache.rs
#[tokio::test] async fn the_cache_holds_each_environments_models() { /* reload after an environment's models change */ }
// environments_keys.rs
#[tokio::test] async fn the_auth_snapshot_lists_each_environments_models() { /* names in order, with provider kinds */ }
```

Update the existing authz tests to send the model header and a model path.

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-hooks -p sekisho-store`
Expected: compile errors for `EnvModel` and `ROUTE_MODEL_HEADER`.

- [x] **Step 3: Implement the snapshot field, the cache and the checks**

- [x] **Step 4: Run every test**

Run: `cargo test --workspace`
Expected: PASS.

- [x] **Step 5: Update the e2e assertions that now meet Sekisho's answer first**

In `e2e.rs`, `only_model_calls_reach_the_provider`,
`unlisted_model_never_reaches_the_provider` and
`encoded_paths_cannot_cross_environments` expect Sekisho's 404 where the
authorization rule or the router answered before. Each still asserts that
nothing reached the mock. These run in Task 6.

*Carried from Task 3:* `wait_route_at` (`crates/sekisho-e2e/src/lib.rs`)
takes any refusal whose body has a `"reason"` key to mean the hook doesn't
take the key yet, and keeps probing (with a model nothing lists). So the
`model_not_found`, `api_not_served` and `not_found` bodies must have no
`"reason"` key, or every e2e test that waits for an environment times
out. `unlisted_model_never_reaches_the_provider` already expects 404 since
Task 3 (the router's); with Task 5 it is Sekisho's, so also assert the
body's `"error": "model_not_found"`.

- [x] **Step 6: Commit**

```bash
git add crates/sekisho-store/src/keys.rs crates/sekisho-store/tests/environments_keys.rs crates/sekisho-hooks crates/sekisho-e2e/tests/e2e.rs
git commit -m "feat(hooks): extAuthz refuses a model the environment or the client's API can't reach"
```

*As built (2026-11-16):*
- The hook refuses anything but a POST as `not_found` too, mirroring
  `MODEL_ROUTE_RULE` (agentgateway v1.7.0's HTTP `extAuthz` forwards the
  client's method, `http/ext_authz.rs`, and runs before the route's
  `authorization`, `proxy/httpproxy.rs`; the model router resolves only at
  the backend call, after both), so `only_model_calls_reach_the_provider`
  expects 404 for every case.
- The checks are `model_refusal` in `authz.rs`, returning
  `Option<Decision>` (clippy refuses a `Result` with the large `Decision`
  as its error). A request without a model (no, an empty or two
  `x-sekisho-model` headers) gets `model_not_found` with the message
  "the request names no model".
- `crates/sekisho-store/src/lib.rs` (exports `EnvModel`) and
  `crates/sekisho-store/tests/people.rs` (its `EnvAccess` literal gains
  `models`) also change and join the commit.
- `encoded_paths_cannot_cross_environments` now expects 403 for a's key
  on b's route and Sekisho's 404 for each encoded path on a's route.
- The hook tests send paths through reqwest, which resolves `..`
  segments, so dot-segment paths are covered by `of_route`'s unit tests
  (Task 1) and the e2e test above, not by `tests/authz.rs`.

### Task 6: Acceptance against agentgateway

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs` (the mock model), `crates/sekisho-e2e/src/lib.rs`
- Create: `crates/sekisho-e2e/tests/hosts.rs`

**Interfaces:**
- Consumes: everything above, through the admin API and the gateway.
- The mock gains these endpoints, each recorded like the others:
  - `POST /v1/responses`: plain, and streamed `response.output_text.delta` events ending in `response.completed` with usage;
  - `POST /anthropic/v1/messages`, answered like `/v1/messages`;
  - `POST /v1/messages/count_tokens`: `{"input_tokens": 1000}`;
  - Gemini: `POST /v1beta/models/{model_action}`, which answers `:generateContent`, `:streamGenerateContent` (SSE with `alt=sse`, `usageMetadata` in each chunk, `finishReason` on the last) and `:countTokens`;
  - `POST /v1beta/openai/chat/completions`, Gemini's OpenAI-compatible endpoint, answered like `/v1/chat/completions`;
  - `x-mock-cached: N`: N of the 1,000 prompt tokens are cache reads, in each format's own convention: chat `prompt_tokens_details.cached_tokens` within `prompt_tokens`; Messages `cache_read_input_tokens` beside `input_tokens = 1000 − N`; Responses `input_tokens_details.cached_tokens`; Gemini `cachedContentTokenCount`.

  The module comment lists them.

- [x] **Step 1: Write the acceptance tests (`hosts.rs`, each `#[ignore]` like the others)**

Every test checks what reached the mock: the path, the provider's
credential, and no `sek_` or session token in any header. Charges are
compared exactly, in micro-USD, through the budget the test sets.

```rust
#[tokio::test] #[ignore] async fn a_chat_only_host_serves_every_tool() {
    // OpenAI-compatible provider, apis [chat] (Scaleway's shape), model qwen-mock $1/$2:
    // Claude Code Messages plain + streamed, Codex Responses plain + streamed, Chat Completions plain:
    // all reach /v1/chat/completions with Bearer <host key>; each charged exactly.
}
#[tokio::test] #[ignore] async fn a_host_that_speaks_messages_gets_them_unchanged() {
    // apis [chat, messages "/anthropic/v1/messages"]: Claude Code reaches /anthropic/v1/messages; Codex reaches /v1/chat/completions.
}
#[tokio::test] #[ignore] async fn a_host_that_speaks_responses_gets_them_unchanged() { /* Codex reaches /v1/responses, plain and streamed */ }
#[tokio::test] #[ignore] async fn claude_and_an_open_weight_model_share_an_environment() {
    // one environment: claude-mock (Anthropic provider) and qwen-mock (OpenAI-compatible): Claude Code reaches both,
    // each with its own provider's credential (x-api-key vs Bearer).
}
#[tokio::test] #[ignore] async fn two_providers_of_one_format_share_an_environment() { /* the lifted limit: two OpenAI-compatible hosts, distinct keys */ }
#[tokio::test] #[ignore] async fn cached_tokens_are_charged_by_each_hosts_rules() {
    // model at input $1, cache_read $0.10, output $2; x-mock-cached: 600; 20 output tokens:
    // Messages → chat (translated), Messages passthrough, Responses passthrough, Responses → chat:
    // each charged 400×1 + 600×0.1 + 20×2 = 500 micro-USD.
}
#[tokio::test] #[ignore] async fn a_cut_off_translated_stream_is_charged_an_estimate() {
    // Claude Code stream to a chat-only host with x-mock-cached: 600, hang up after 5 deltas: charged between the prompt's
    // cost and the full answer's (assert_between, as plan 1c), never the cached tokens twice.
}
#[tokio::test] #[ignore] async fn the_gemini_route_reaches_gemini() {
    // Gemini provider at the mock: generateContent plain (exact charge), streamGenerateContent?alt=sse, countTokens (not charged);
    // upstream path /v1beta/models/<model>:<action>, the provider key in x-goog-api-key, no sek_ anywhere.
}
#[tokio::test] #[ignore] async fn claude_code_reaches_a_gemini_model() { /* Messages → /v1beta/openai/chat/completions */ }
#[tokio::test] #[ignore] async fn codex_gets_a_clear_answer_for_claude() { /* Responses for claude-mock: 400 api_not_served; nothing reached the mock */ }
#[tokio::test] #[ignore] async fn an_unlisted_model_is_refused_by_sekisho() {
    // another environment's model and an unknown name: the same 404 body; nothing reached the mock.
}
#[tokio::test] #[ignore] async fn spoofed_headers_cannot_cross_environments() {
    // env-a's key, x-sekisho-env: env-b and x-sekisho-model: <env-b's model>, path /env/env-a/…: 404, nothing reached the mock;
    // env-a's own model with the spoofed headers: served by env-a's provider credential, charged to env-a.
}
#[tokio::test] #[ignore] async fn a_query_never_carries_a_token_to_a_provider() {
    // ?key=<sek_>, ?%6Bey=<sek_>, ?alt=sse&key=<sek_>, ?foo=1 on the Gemini and OpenAI routes: 403, nothing reached the mock;
    // ?beta=true on Messages and ?alt=sse on streamGenerateContent: served.
}
#[tokio::test] #[ignore] async fn count_tokens_is_never_charged() {
    // Anthropic provider (passed through to /v1/messages/count_tokens) and a chat-only host (agentgateway answers): budget unchanged after 6 s.
}
#[tokio::test] #[ignore] async fn one_bedrock_provider_serves_every_tool() {
    // one Bedrock provider with access keys: Claude Code (Messages), Codex (Responses) and Chat Completions for its models,
    // all signed (AWS4-HMAC-SHA256) and charged.
}
#[tokio::test] #[ignore] async fn one_azure_provider_serves_gpt_through_both_openai_apis() { /* key credential; chat + responses; charged */ }
#[tokio::test] #[ignore] async fn a_preset_hosts_model_is_charged_the_catalog_price() {
    // togetherai preset, base URL pointed at the mock with allow_private_network, a model the catalog prices, no admin price:
    // charged the catalog's rates for the reported usage.
}
```

- [x] **Step 2: Build the stack and run the new tests**

Run: the stack as in Task 3, Step 6, then
`cargo test -p sekisho-e2e --test hosts -- --ignored --test-threads=1`.
Expected: all pass. A failure that is agentgateway's behaviour, not
Sekisho's, goes in the log with what was found and how the plan changes,
as plan 1c Task 7 did. Ask the user before changing a decision.

- [x] **Step 3: Run every end-to-end suite, twice**

Run: `cargo test -p sekisho-e2e -- --ignored --test-threads=1`, twice, then
`docker compose -f e2e/docker-compose.yml down -v`.
Expected: every test passes both times (39 earlier plus this task's). Record
the counts in the log.

- [x] **Step 4: Commit**

```bash
git add crates/sekisho-testkit/src/main.rs crates/sekisho-e2e
git commit -m "test(e2e): open-weight hosts, mixed providers and the Gemini route"
```

*As built (2026-11-16):*
- The mock also answers Azure's `POST /openai/v1/responses`, which
  `one_azure_provider_serves_gpt_through_both_openai_apis` needs.
- The request and charging helpers both suites use moved from `e2e.rs`
  to `crates/sekisho-e2e/src/lib.rs` (`cloud_env`, `messages_request`,
  `the_request_since`, `micro_usd`, `deltas`, `read_then_hang_up`,
  `charged`, `assert_between`), with new `responses_request`,
  `requests_since`, `read_stream` and `wait_charged`.
- agentgateway v1.7.0 sends a Gemini key in `x-goog-api-key` on the native
  endpoints only when it starts with `AIza` or `AQ.`; anything else stays
  a bearer token. The test key is `AIza-e2e-mock`, short of the pattern
  secret scanners match, as `AKIAE2EHOSTSKEY01` is for AWS.
- Only `x-sekisho-env` is removed before the provider; a client's own
  `x-sekisho-model` passes on (a minor for the final review).
- Docs in the same commit: `docs/README.md`'s not-yet-proven list,
  token counting never charged, and which Gemini key shapes go where.
- e2e: 56 passed twice (e2e 27, hosts 17, people 12).

### Task 7: Many environments, and the docs

**Files:**
- Create: `crates/sekisho-gateway/tests/scale.rs`, `crates/sekisho-e2e/tests/scale.rs`
- Modify: `README.md` (status), `.claude/CLAUDE.md` (status), `.claude/skills/working-with-agentgateway/SKILL.md`

**Interfaces:**
- Consumes: Task 3's `render` and `validate`; the e2e helpers.

- [x] **Step 1: Write the measurements**

```rust
// crates/sekisho-gateway/tests/scale.rs
#[test] #[ignore] fn render_scales_with_environments() {
    // 1_000 environments × 10 models from 5 providers: print YAML bytes, render and validate times;
    // assert render < 1 s and validate < 5 s (release build); each provider's key appears once.
}
// crates/sekisho-e2e/tests/scale.rs
#[tokio::test] #[ignore] async fn many_environments_add_no_latency() {
    // median of 50 chat requests in one environment; then add 300 environments × 5 models; again in the last one:
    // the median grows < 2 ms; a new environment is still live within 5 s.
}
```

- [x] **Step 2: Run them**

Run: `cargo test --release -p sekisho-gateway --test scale -- --ignored --nocapture`.
Then, last on a fresh stack (it leaves 300 environments behind):
`cargo test -p sekisho-e2e --test scale -- --ignored --nocapture`, then
`down -v`.
Expected: PASS. Put the numbers in the log and in the design's risk 9.

- [x] **Step 3: Update the docs**

- `README.md`: the status paragraph, adding open-weight hosts and
  environments that mix providers.
- `.claude/CLAUDE.md`: the status line (plan 1d built).
- The agentgateway skill's proven-behaviour table:
  - the `llm:` block shape;
  - `llm.requestModel` already set for `extAuthz`;
  - `llm.providers` with `defaults.auth`;
  - `baseUrl` refused at load with user info, a query or a fragment;
  - `llm.inputTokens` normalised to include cache tokens;
  - the router's 404.

  Its bump steps also re-check `ClientApi`'s reach table (against
  `CHAT_TRANSLATIONS` and `supported_chat_formats`), the presets (against
  `custom.rs`) and `is_claude`.
- The design's risk 9 and section 11 say what was proved here, and every
  *As built* note goes in place.

- [x] **Step 4: Run the docs audit**

Run: `bash .claude/skills/auditing-sekisho-docs/audit.sh`
Expected: every decision present; read for contradictions as the skill
says.

- [x] **Step 5: Commit**

```bash
git add crates/sekisho-gateway/tests/scale.rs crates/sekisho-e2e/tests/scale.rs README.md .claude/CLAUDE.md .claude/skills/working-with-agentgateway/SKILL.md
git commit -m "docs: plan 1d status; agentgateway's llm block in the skill; scale measured"
```

Then the bookkeeping, and the independent review of the whole range, code
and docs.

*As built (2026-11-16):*
- The e2e scale test waits for a served request (`wait_served`) for each
  environment it makes, not `wait_route`: its fixed 500 ms after the file
  check holds for small configs only.
- **Found:** agentgateway v1.7.0 (and `main` at `18f83707`) can miss a
  config write that lands while it reloads: on replacement its file watch
  stops, it reloads, and only then watches again. Repeating the scale test
  on one stack failed at about 1,500 environments (the last change of a
  burst stayed unloaded). The user decided (D162) that the gateway agent
  writes the latest config once more after 2 s with no newer version
  (`agent::REWRITE_AFTER`, tests `rewrites_the_last_config_once_after_quiet`
  and `the_rewrite_is_of_the_latest_version`), and to report it upstream.
  With it, the scale test passed up to about 3,000 environments.
- The commit also takes `crates/sekisho-gateway/src/agent.rs`,
  `crates/sekisho-gateway/tests/agent.rs`, `crates/sekisho-server/src/main.rs`,
  `crates/sekisho-e2e/src/lib.rs` (a comment on `wait_route_at`),
  `docs/running.md` and `.claude/skills/auditing-sekisho-docs/decisions.tsv`
  (D162).

## Independent review (2026-11-16)

A fresh-context Opus reviewer read `4983947..61c52ad`, code and docs, with
the Review Focus and the ledger's rulings. All five focus items held, and
D162's re-write was judged correct. No Critical. One Important in the code:
base URLs were split by hand, but agentgateway parses them with the `url`
crate and refuses its whole file if one fails, so a typo
(`http://10.0.0.256:11434/v1`) froze every environment's config and a
backslash (`http://169.254.169.254\x.com/v1`) passed the metadata rule.
Fixed test-first with one parser, `sekisho_store::address::parse_base_url`
(and `read_saved_base_url` for older rows, which the renderer leaves out
with a warning when unreadable). Two Important docs findings fixed: the
not-yet-proven list now says no e2e test calls a real provider; the base
URL rules are stated as enforced. Workspace 431 passed, e2e 56/56.
Committed as `c10115f`. Nine minors deferred (ledger `Final: minor`), among
them: a client's own `x-sekisho-*` headers reaching the provider; Codex on
a Mantle-only Bedrock Claude model; an environment named `models` on the
Gemini route; D162 re-writing only once.
