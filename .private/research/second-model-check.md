# A model the caller may not use, on Sekisho's model routes

2026-12-29. Built as D393 (the design's section 9.4).

## Reproduced

Pinned gateway 1.8.1-3 alone, a mock provider and a mock hook, with the
shape of today's config:

- `Model`, `MODEL`, `ſtream` (U+017F), `Stream_Options`, `models`, and
  `tools[].model` on Messages and Responses all reached the mock provider.
  The hook saw only the allowed `model`.
- An exact duplicate `model` is safe: the last one wins, in the hook too.
- Native Gemini drops a body `model` but forwards `Model`.
- Go 1.27.5's `encoding/json` takes the later `Model`, and folds U+017F to
  `s` and U+212A to `k`. It doesn't match `streamOptions`.
- The gateway writes unknown keys after the known ones, so `Model` always
  comes last, and wins in Go.

Not tested (a real Ollama was tested later, see below):
any live provider, latency, memory.

## The check, tried on the same setup

A CEL expression over `llmRequest`, sent to `extAuthz` by
`addRequestHeaders`, flagged every case above and let through a function tool
whose schema has a `model` property. `default()` doesn't rescue every
failure: with `tools: [1]`, or a Gemini body that doesn't parse, the header is
missing. So the expression must check types, and the hook must refuse a
request without the header.

Cost: OpenAI and Anthropic bodies are already parsed before `extAuthz`. For
Gemini the parse moves before sign-in (read in the source, not measured).

## Fields that name another model (sources read, no live calls)

| Provider | Field | Effect |
|---|---|---|
| DeepInfra | `models` | "When models is set, the model field is ignored" |
| OpenRouter | `models`, `fallbacks[]`, `preset`, `model: "@preset/…"` | another model may answer |
| OpenRouter | server tools `advisor`, `subagent`, `fusion`, `image_generation` | run other models; the last two run a default even if none is named |
| Anthropic | tool `advisor_20260301` with `model` | runs a second model |
| Anthropic | `fallbacks`: a list of models, or `"default"` | another model may answer |
| OpenAI, Azure | tool `image_generation` | runs an image model even if none is named |
| Azure | headers `x-ms-spillover-deployment`, `x-ms-oai-image-generation-deployment` | name another deployment; Sekisho doesn't remove them today |

Spend: with admin prices, Sekisho charges the total at the checked model's
price (`ratelimit.rs`), so an advisor's tokens get the wrong price. OpenAI
reports image tokens apart, in `response.tool_usage.image_gen`, which isn't
read.

Leave as documented limits: router slugs an admin lists, moderation model
fields, Vercel's `providerOptions.gateway.models` behind a custom URL.

## Others

- ACH `16928ae` refuses `fallbacks` and similar with 400, but not `models`,
  `tools[].model` or `Model`.
- Obot `1a40b1e2b` checks each fallback model, and misses the advisor.
- LiteLLM: PR #57150 (advisor models bypassed allow-lists);
  GHSA-6g5v-v6mm-qqfv is the closest precedent for respelled keys.

## Claude Code

Its gateway guide says: it retries once without the advisor tool after a 400
or 422 whose message contains `Input tag 'advisor_20260301'` (v2.1.280 or
later). The user must turn the advisor on, and it is being retired from
2027-01-05. Unknown: when Claude Code sends `fallbacks`; its binary holds the
string.

## Real Ollama 0.40.26 (2026-12-29, the user agreed)

Asked directly, without the gateway. On Chat Completions, Messages and
Responses alike:

- `model` = smollm:135m and a later `Model` = smollm2:135m: smollm2 answers,
  and `ollama ps` shows it loaded.
- `ſtream: true` turns streaming on.
- `models` does nothing.

The container, its models and the image were removed.

## Policy (the user, 2026-12-29): allow if permitted

A second model is allowed when the environment lists it and the key may use
it. A field that hides which model runs is refused. Spend for the second
model stays wrong until spend is changed; document it.

Planned (our call):

- The gateway sends the hook one header, base64 of a JSON object: the guarded
  top-level keys as spelled, `models`, `fallbacks`, `preset`, and of the tools
  that aren't `function`, `custom` or `namespace` only `type`, `model`, `svg`
  and `parameters`. Expression: `REQUEST_FIELDS` in
  `crates/sekisho-gateway/src/render/mod.rs`, tried on 1.8.1-3 with
  22 requests. All rules are in Rust, in the hook.
- The second model must come from the same provider as the first: the name goes
  to that provider as it is.
- Refused with 400 and recorded: a respelled key; a second model that isn't
  allowed; `fallbacks: "default"`; `preset`; an advisor, fusion or image tool
  that names no model; a missing or unreadable header.
- The header is missing when the body isn't an object or doesn't parse. The
  gateway answers those 400 anyway. A `models` list of 400 KB made the mock
  hook refuse the headers (431), so the request was refused too. Since the
  second review the header is capped at 300,000 characters, below that.
- The advisor's refusal says `Input tag 'advisor_20260301'`, so Claude Code
  retries without it.
- The two Azure headers are removed.
- After an upgrade, model calls are refused until the gateway has loaded the
  new config.

## The review (2026-12-29, three reviewers and a judge)

No Critical. Fixed: tools defined in Responses `input` items, in Anthropic
messages (`tool_addition`, `tool_changes`, a beta) and inside OpenRouter's own
tools went unchecked; a `model` beside an OpenRouter tool's `parameters` counted
as its model; an SVG image without `svg.model` passed; fusion without `model`
was refused although it runs the request's own. The new expression was run in
the fork's CEL crates (`3bb4f713`), not in a gateway.

Correction to "Spend" above: that holds with admin prices. Without them
agentgateway prices the model that answered, and `usage.iterations` line by line
(`llm/catalog/mod.rs`). Sekisho's own estimate reads no `iterations`.

Claude Code 2.1.355: the words it looks for in a refusal were read as strings
in its binary. Two runs against a mock that recorded the request showed neither
an advisor nor `fallbacks`. The retry itself wasn't seen.

## The second review (2026-12-29, three reviewers and a judge)

One Critical, added by this branch: the expression runs before the key is
checked, and `filter` and `map` copy the list for each item kept. Also fixed: a
tool that respells `type` was left out of the header, so it passed. Measured in
the fork's CEL crates (`3bb4f713`), optimised build, not in a gateway:

| Body | Before | After |
|---|---|---|
| `tools`: 16,000 × `1` | 3.8 s | 3 ms |
| the same, 32,000 | 22.9 s | not run; only searched |
| the same, 64,000 (189 bytes gzipped) | 141 s | not run; only searched |
| the same, 32 MB | not run | 3.2 s, refused |
| 8,000 tools of an unknown type | 4.9 s | about 30 ms, refused |
| a session of 10,000 messages, 9.7 MB | 430 ms | 282 ms |
| 300 function tools | 45 ms | 20 ms |
| a 20 MB image | 81 ms | 116 ms |

The worst body still accepted took about 1.1 s. `main` pays only for decoding and
parsing: 0.87 s for 32 MB.
