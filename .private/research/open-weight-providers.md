# Open-weight models: who serves them, and what Sekisho needs

Research for design section 9.3 (models and providers), done on
**2026-11-13**. Proposals are marked as such.

**Outcome (2026-11-13):** the user decided that release 1 also serves
open-weight models rented from hosts such as Scaleway, and lifted the
one-provider-per-format limit after risk 9's spike
(`.private/research/spike-risk-9.md`), in a plan 1d after plan 2. P1 became
"a provider declares the APIs its host speaks, and every tool reaches its
models"; P2 (presets) was decided; P3, P4, P5, P6 and P7 went in as our
calls. All are in the design (8, 9.2, 9.3, 9.4, 9.6, 9.10, 11, risk 9,
section 14) as D109–D120.

Every factual claim was checked against a source on 2026-11-13; section 9
says how. Claims that rest on a secondary source or on inference say so where
they appear, marked **(weak)** or **(inferred)**.

Sources: agentgateway tag `v1.7.0` (its config schema, `crates/llm/src/custom.rs`,
`crates/llm/src/bedrock.rs`, `crates/llm/README.md`,
`crates/agentgateway/src/llm/mod.rs`, `crates/llm/src/conversion/{completions,openai_compat}.rs`,
read through the GitHub API); Sekisho's copy of agentgateway's price catalog
(`crates/sekisho-hooks/catalog/agentgateway-v1.7.0.model-catalog.json`,
generated 2026-10-27); Sekisho at `7a8fbb6`; Obot `main` at `3b7263a`
(2026-11-13) and `obot-platform/tools` `main`; ACH `1d5146e` (local clone);
the providers' and servers' own documentation pages listed in section 9.

A follow-up the same day read two comparisons the user pointed to: Thibaud
Colas's "Comparing open weight AI models and providers" on the Wagtail blog
(2026-06-23), and `xigh/open-weight-models` at `ed2fece` (2026-10-29,
CC-BY 4.0), a curated list of open-weight models by licence and size. Their
claims that matter here were checked against the models' Hugging Face cards
and licence files, Meta's Llama 4 use policy, and Scaleway's and Neuralwatt's
own pages (sections 3.1, 4.1, 6.1 and 9).

## 1. What this means for Sekisho

**Today.** An admin can add any server that speaks OpenAI's Chat Completions
as an `openai_compatible` provider. Sekisho renders it as agentgateway's
`custom` provider with one format, `completions`
(`crates/sekisho-gateway/src/render.rs:204`), and puts it on the OpenAI route
only (`crates/sekisho-core/src/formats.rs:84`). A server on the gateway's own
network needs the provider's `allow_private_network` setting. Its models need
admin prices; a price of 0 is accepted (`models.rs` refuses only negatives).
Open-weight models on Bedrock and Azure go through those providers.

**What works without new code (inferred from the source, not tested end to end):**

- Bedrock's open-weight models through Sekisho's existing Bedrock provider:
  about 48 current catalog entries (DeepSeek, Qwen3 Coder, Kimi, GLM, MiniMax,
  gpt-oss, Mistral, Gemma, Nemotron, Llama). agentgateway sends a model that
  is only on Bedrock's newer "Mantle" endpoint there by itself (section 5).
- Azure Foundry's open-weight models (DeepSeek, Kimi, Llama, Phi and others)
  through Sekisho's Azure provider on the OpenAI route.
- Codex against a Chat-Completions-only server: agentgateway translates
  Responses to Chat Completions (section 2).

**What's missing:**

1. **Claude Code can't reach a custom provider.** That's a Sekisho limit, not
   agentgateway's: v1.7.0 translates Anthropic Messages to Chat Completions,
   and passes Messages through to a custom provider that declares the
   `messages` format. Almost every source in this note serves Anthropic
   Messages natively now: DeepSeek, Moonshot (Kimi), Z.ai (GLM), MiniMax,
   Alibaba (Qwen), Fireworks, Together, OpenRouter, DeepInfra, Baseten,
   vLLM, SGLang, Ollama, llama.cpp and LM Studio. The exceptions found
   (Scaleway, Mistral, Groq, Cerebras, Hugging Face) serve only OpenAI
   formats; Scaleway's own Claude Code guide puts a translating proxy in
   front.
2. **Gemini CLI can't reach open-weight models at all.** agentgateway has no
   translation from the Gemini format to anything else ("cross-provider
   translation is out of scope"), and no open-weight host found here speaks
   Gemini's `generateContent`. Qwen Code, which also reads the OpenAI format,
   can.
3. **Budgets don't bite on self-hosted models.** GPU time isn't billed per
   token; at a price of 0, USD budgets never stop anyone. Obot's budgets can
   also cap tokens or requests (section 7).
4. **Prices the catalog can't express.** DeepSeek's prices double at peak
   hours; the catalog holds the off-peak price, so peak use is undercharged by
   half. Several makers sell flat-rate "coding plans" whose bill isn't per
   token at all (section 3).
5. **Admins type in base URLs and prices that agentgateway already knows.**
   v1.7.0 ships 16 named presets (base URL, formats, catalog key) and prices
   for several hundred of their models (section 2).

**Proposals for design 9.3 (not decided):**

- **P1. A custom provider declares which APIs it serves** (Chat Completions,
  Responses, Anthropic Messages), as Obot's "Serves the OpenAI Responses API"
  switch does. Sekisho renders them as `custom.formats` and puts the provider
  on the OpenAI route, the Anthropic route, or both. agentgateway passes a
  request through when the server speaks its format and translates otherwise.
  Two shapes, for the user to choose:
  - **(a) one provider on both routes.** Simplest for admins, but unlike
    Bedrock and Azure, where a provider serves one format and an admin adds two
    providers to use both (plan 1b).
  - **(b) one format per provider, chosen when added**, as for Bedrock and
    Azure. Consistent, and one more provider for anyone who wants both.
- **P2. Named presets** for the hosts agentgateway knows (Together,
  Fireworks, Groq, DeepInfra, Baseten, Cerebras, Hugging Face, OpenRouter,
  DeepSeek, Mistral, Ollama, ...). The admin picks one, gives a key, and gets
  the base URL, formats and catalog prices. Caveat: presets lag the providers
  (agentgateway's Together preset lists Chat Completions only; Together now
  also serves Responses and Messages), so formats stay editable.
- **P3. Token or request budgets** beside USD ones, for self-hosted models.
  That reopens the USD-only budget design (9.6, D60–D61), so it is the user's
  call; the alternative is a notional price per million tokens, which works
  today.
- **P4. Time-of-day prices** are not worth modelling in release 1 **(our call
  to propose)**: document that the catalog uses DeepSeek's off-peak price and
  that an admin who wants an upper bound sets the peak price.
- **P5. Plan 4 (delivery) maps Claude Code's model tiers.** Every maker's
  Claude Code guide sets `ANTHROPIC_DEFAULT_OPUS_MODEL`, `..._SONNET_MODEL`,
  `..._HAIKU_MODEL` and `CLAUDE_CODE_SUBAGENT_MODEL`, because Claude Code asks
  for a Haiku-class model in the background and fails on a name the endpoint
  doesn't know. Sekisho's environment default models (D62) would feed these.
- **P6. Warn about retired models.** Hosts retire open-weight models often
  (Wagtail ranks providers on their "model lifecycle"). agentgateway's catalog
  marks 165 of its 920 entries `deprecated` (no retirement date). Sekisho
  could show that status on a model and warn on each environment that still
  uses one. It lags reality: Sekisho's copy of the catalog changes only when
  the agentgateway pin moves (design 9.3), and a custom provider's models are
  found only under a catalog key (P2).
- **P7. Cache prices for custom providers default to the input price**
  **(our call to propose)**. Design 9.3 fills a model's missing cache prices
  from "the provider's usual ratios" (OpenAI format: read at 0.5 times
  input). For a custom host that is a guess: one that reports cached tokens
  but bills them in full would be undercharged by half. Wagtail treats a host
  without separate cache prices as a warning sign. Charging the full input
  price errs toward overcharging; the admin sets the real cache price.

**Risks:**

- Anthropic "doesn't support routing Claude Code to non-Claude models through
  any gateway" (its LLM gateway docs). It works today, but nothing promises it
  keeps working as Claude Code adds features.
- Translated requests lose what the target API lacks: Ollama's Messages
  endpoint ignores `cache_control` and `tool_choice`; DeepSeek ignores
  `cache_control`; MiniMax accepts only `tool_choice: auto`. Whether Claude
  Code stays usable against each is a test, not a reading.
- Untested: whether vLLM, SGLang, Ollama, llama.cpp and LM Studio report usage
  at the end of a stream when asked. agentgateway always asks (section 2);
  where a server doesn't answer, plan 1c's estimates apply, counted with
  `o200k_base`, which isn't these models' tokenizer.

## 2. agentgateway v1.7.0

**Custom providers declare their formats.** `CustomProvider` has
`providerOverride` (the catalog key for prices and telemetry, else
`"custom"`) and `formats`, a list of `{type, path}`. The types are
`completions`, `messages`, `responses`, `embeddings`, `anthropicTokenCount`,
`generateContent`, `geminiCountTokens`, `realtime`, `rerank`, `decisions` and
`systemOne`.

**Chat translations** (`CHAT_TRANSLATIONS` in `llm/mod.rs`). agentgateway
picks the first row whose input is the client's format and whose output the
provider supports:

| Client sends | Served to the provider as, in order of preference |
|---|---|
| Responses | Responses (passthrough); Chat Completions; Bedrock Converse |
| Anthropic Messages | Messages (passthrough); Responses; Chat Completions; Bedrock Converse |
| Chat Completions | Gemini `generateContent`; Chat Completions; Messages; Bedrock Converse |
| Gemini | `generateContent` only |

Missing, as the source says: Responses → Messages, and Gemini → anything
else.

**Stream usage.** For every streamed Chat Completions request agentgateway
sets `stream_options.include_usage: true`, whether the client sent Chat
Completions (`llm/mod.rs`, "We always set it") or the request was translated
from Messages (`conversion/completions.rs`) or Responses
(`conversion/openai_compat.rs`).

**Reasoning.** When a Chat Completions answer is translated, reasoning is read
from `reasoning_content` (llama.cpp, DeepSeek, LiteLLM) or `reasoning` (vLLM,
OpenRouter) and becomes a `thinking` block (Messages) or a `reasoning` item
(Responses) (`crates/llm/README.md`).

**Cache tokens.** A custom provider on the `messages` format counts input
without cache tokens (Anthropic's convention); on other formats, input
includes them (`cache_convention_for`). If Sekisho gives custom providers the
Anthropic format, its own tally and charges must follow the same split
**(inferred; to check against `sekisho_hooks::tally`)**.

**Presets** (`ProviderPreset` in `custom.rs`). They are accepted only in the
top-level `llm:` block (`LocalModelAIProvider`), not on route backends, so
Sekisho can't name a preset directly; it can render the same `custom` block.

| Preset | Base URL | Formats |
|---|---|---|
| `baseten` | `https://inference.baseten.co/v1` | completions, messages |
| `cerebras` | `https://api.cerebras.ai/v1` | completions |
| `cohere` | `https://api.cohere.ai` | completions (`/compatibility/v1/chat/completions`), embeddings, rerank |
| `deepinfra` | `https://api.deepinfra.com/v1/openai` | completions, messages (`/anthropic/v1/messages`), embeddings |
| `deepseek` | `https://api.deepseek.com/v1` | completions, messages (`/anthropic/v1/messages`), responses |
| `fireworks` | `https://api.fireworks.ai/inference/v1` | completions, messages, responses, embeddings, rerank |
| `groq` | `https://api.groq.com/openai/v1` | completions, responses |
| `huggingface` | `https://router.huggingface.co/v1` | completions, responses |
| `meta` | `https://api.meta.ai/v1` | completions, messages, responses |
| `mistral` | `https://api.mistral.ai/v1` | completions, embeddings |
| `ollama` | `http://localhost:11434/v1` | completions, responses, embeddings |
| `openrouter` | `https://openrouter.ai/api/v1` | completions, messages, responses, embeddings, rerank |
| `perplexity` | `https://api.perplexity.ai/v1` | responses |
| `togetherai` | `https://api.together.xyz/v1` | completions, embeddings, rerank |
| `typesafe` | `https://api.typesafe.ai/v1` | systemOne |
| `xai` | `https://api.x.ai/v1` | completions, responses, realtime |

(Meta, Perplexity, xAI and Typesafe don't serve open-weight models as far as
this note checked; they are listed for completeness.)

**Prices in the catalog** (Sekisho's copy, generated 2026-10-27), by catalog
key: `deepinfra` 77 models (51 with a cache-read price), `huggingface` 82 (9),
`togetherai` 32 (18), `mistral` 32 (18), `fireworks` 29 (29), `baseten` 14
(14), `groq` 10 (4), `deepseek` 4, `cerebras` 2 (2). Sekisho's
`openai_compatible` provider sets `providerOverride` to the provider's own
name (`render.rs:205`), so these prices apply only by coincidence of naming
today.

## 3. The model makers' own APIs

All five Chinese labs below run Anthropic-compatible endpoints aimed at Claude
Code. The same weights are also served by US and EU hosts and by Bedrock and
Azure; which ones a team may use is already the environment's model
allow-list **(inferred)**.

| Maker | Open-weight models (as of 2026-11) | Anthropic Messages | OpenAI-format | Notes |
|---|---|---|---|---|
| DeepSeek | V4 Pro, V4 Flash, V4.1 Flash (MIT, Hugging Face cards) | `https://api.deepseek.com/anthropic`; key as `x-api-key` or `Authorization: Bearer` | Chat Completions; Responses at `https://api.deepseek.com` (stateless, added for Codex) | Peak and off-peak prices (below). Ignores `cache_control`. Maps `claude-opus*` to `deepseek-v4-pro`, other `claude*` names to `deepseek-flash` |
| Moonshot (Kimi) | Kimi K3 (`kimi-k3` licence); Kimi K3.1 Pro (`kimi-k3.1-pro` licence, repo created 2026-11-02). Both ungated on Hugging Face | `https://api.moonshot.ai/anthropic` (`.cn` for China keys); Bearer | Chat Completions and Responses on `/v1` **(weak)** | Model `kimi-k3[1m]` on the Anthropic endpoint. "K3 always reasons" |
| Z.ai (GLM) | GLM-5.3 (`glm-5.3` licence); GLM-5.3-Flash (MIT). Mistral's model list calls both MIT; the Hugging Face cards don't | `https://api.z.ai/api/anthropic` | Codex: `https://api.z.ai/api/v1`; others: `https://api.z.ai/api/coding/paas/v4`; pay-as-you-go `https://api.z.ai/api/paas/v4` **(weak)** | The coding endpoints need a GLM Coding Plan subscription |
| MiniMax | M3, M3.1 Flash (`minimax-community` licence, Hugging Face cards) | `https://api.minimax.io/anthropic` | Chat Completions and Responses (its docs index lists both) | `tool_choice` only `auto`; temperature and `top_p` ignored; M3.1 Flash always thinks and refuses `thinking: disabled` |
| Alibaba (Qwen) | Open Qwen3 models; Model Studio also serves API-only ones **(inferred)** | `https://dashscope-intl.aliyuncs.com/apps/anthropic` (Beijing: `dashscope.aliyuncs.com`); `x-api-key` or Bearer **(weak)** | `https://dashscope-intl.aliyuncs.com/compatible-mode/v1` **(weak)** | Coding Plan and Token Plan keys have their own base URLs |
| Mistral | Mistral Small 4 and Ministral 3 (Apache 2.0); Mistral Large 4 (Mistral Ecosystem Open Weight License) | — | Chat Completions (agentgateway preset) | Codestral is proprietary; Devstral 2 is deprecated. Also hosts GLM 5.3 and DeepSeek V4.1 Flash |

**DeepSeek's prices** (per million tokens, off-peak / peak): `deepseek-flash`
input $0.15 / $0.30, cache hit $0.003 / $0.006, output $0.60 / $1.20;
`deepseek-v4-pro` input $0.66 / $1.32, output $1.98 / $3.96. "Off-peak rates
are half of the peak rates." Peak is 01:00–04:00 and 06:00–10:00 UTC on
weekdays, except Chinese public holidays. The catalog's `deepseek-flash`
(input 0.15, cache read 0.003, output 0.6) is the off-peak price.

**Flat-rate plans.** Z.ai's GLM Coding Plan, Alibaba's Coding Plan, MiniMax's
M Plan and Fireworks' Fire Pass sell subscriptions with their own keys and,
for some, their own base URLs. Per-token prices don't describe that bill.
Whether their terms allow a team to share one plan's key through a gateway was
**not checked**.

### 3.1 Licences

"Open weight" covers very different licences. `xigh/open-weight-models`
sorts them by whether a company may use them commercially and in the EU; its
licence table and rejected list are the best summary found. What was checked
at the source:

| Licence | Models (Hugging Face card) | What it means for a Sekisho operator |
|---|---|---|
| MIT | DeepSeek V4 Pro, V4 Flash, V4.1 Flash; GLM-5.3-Flash | No conditions beyond the notice |
| Apache 2.0 | Qwen3.8-27B, Qwen3-Coder-Next, gpt-oss-120b, Gemma 4 31B | No conditions beyond the notice; patent grant |
| `kimi-k3`, `kimi-k3.1-pro` | Kimi K3, Kimi K3.1 Pro | K3's licence file: MIT-style, plus a separate agreement for a "Model as a Service" business over $20M revenue a year, and attribution for products over 100M monthly users or $20M monthly revenue. Neither applies to "internal use", nor to "mere relaying of requests to models hosted by others", which is what a gateway does. K3.1 Pro's file was not read |
| `glm-5.3` | GLM-5.3 | Custom; not read |
| `minimax-community` | MiniMax M3, M3.1 Flash | Custom; not read |
| `llama4` (gated, manual approval) | Llama 4 Scout and Maverick | Meta's Llama 4 use policy: for "any multimodal models included in Llama 4", the licence's rights "are not being granted" to individuals or companies based in the EU; the restriction "does not apply to end users of a product or service" that includes them |

For Sekisho these are the operator's obligations, not Sekisho's: an
environment's model list already decides who may use which model
**(inferred)**. The Llama 4 clause is the one that bites a Sekisho customer
directly: an EU company that self-hosts Llama 4 for its own developers is
the licensee, not an end user of someone else's product **(inferred; not
legal advice)**. Llama 4 is also on Azure (section 5). Nothing is proposed
for release 1; a free-text note per model would be the smallest help.

## 4. Hosted inference providers

Formats and base URLs are agentgateway's presets (section 2) unless a row says
the provider's docs were read.

| Provider | What was checked in its own docs |
|---|---|
| Together | "Together also supports the OpenAI Responses API and the Anthropic Messages API"; `POST /v1/responses` supported. OpenAI base URL `https://api.together.ai/v1`. Newer than agentgateway's preset |
| Fireworks | Anthropic `/v1/messages` with streaming at `https://api.fireworks.ai/inference` (or US-only `us.api.fireworks.ai/inference`); key as Bearer or `X-Fireworks-Api-Key`; `count_tokens` returns 404 **(weak)** |
| OpenRouter | Anthropic-compatible "Anthropic Skin" at `https://openrouter.ai/api` (OpenRouter's blog); its Messages answers carry `usage.cost` **(weak**, from a third-party PR) |
| Groq, DeepInfra, Baseten, Cerebras, Hugging Face | Not checked beyond the preset |

### 4.1 EU-hosted providers (from the Wagtail post)

Wagtail's core team chose providers for coding agents by sovereignty (who
controls the company, where data is stored, processed and governed), breadth
(at least three model families near the price-capability frontier), model
lifecycle, energy and cache hit rates. It reviews four, none of which
agentgateway has a preset for:

| Provider | Wagtail's view (2026-06-23) | API, as checked |
|---|---|---|
| Scaleway (France) | Wagtail's choice since 2025; EU company and data centres; good lifecycle policy; limited cache support and breadth | OpenAI-compatible at `https://api.scaleway.ai/v1`. Scaleway's own Claude Code guide runs a local translating proxy (y-router) in front of it, so it doesn't serve Anthropic Messages. Through Sekisho, P1's translation would replace that proxy |
| Neuralwatt | Energy transparency and its pricing model | OpenAI-compatible, `https://api.neuralwatt.com/v1` **(weak)**. Bills energy, not tokens: $10 per kWh pay-as-you-go, each request capped at its listed token price; "energy and cost on every response" **(weak**: Norton flagged the pricing page as a possible prompt injection; the facts used here agree with third-party pages) |
| TensorX | EU company; data centres in Ireland (US-owned) and Finland; good breadth; lifecycle policy unclear | Not checked |
| Argyll Data (UK) | New; plans its own renewable-powered data centre in Scotland | Not checked |

Neuralwatt's billing is a case Sekisho's prices can't express: the bill
follows energy, not tokens. Its cap means that charging the listed token
price is an upper bound, which is the safe side for a budget
**(inferred)**.

## 5. Clouds Sekisho already supports

**Bedrock.** agentgateway's Bedrock provider has an `endpointPreference`,
default `RuntimePreferred`: chat goes to Bedrock Runtime (Converse) unless the
catalog lists the model only on Mantle, Bedrock's OpenAI- and
Anthropic-compatible endpoint at `bedrock-mantle.<region>.api.aws`, signed as
service `bedrock-mantle`. Sekisho renders `bedrock: {region}` and so gets
the default. Mantle-only open-weight models in the catalog include
`deepseek.v3.1`, `qwen.qwen3-coder-480b-a35b-instruct`,
`qwen.qwen3-coder-30b-a3b-instruct` and the Gemma 4 models. Sekisho's
AWS host check already allows `.api.aws` (`providers.rs:209`). AWS added six
open-weight models in February 2026 (DeepSeek V3.2, MiniMax M2.1, GLM 4.7,
GLM 4.7 Flash, Kimi K2.5, Qwen3 Coder Next), served by Mantle (AWS
announcement). Plan 1b's e2e tested only Converse, with a mock `gpt-oss`
model.

**Azure.** The catalog's current Azure entries include `deepseek-v3.2`,
`deepseek-v4-pro`, `deepseek-v4.1-flash`, `kimi-k2.5`, `kimi-k2.6`,
`kimi-k2.7-code`, Llama 3.3 and 4, Mistral Small, and the Phi 4 family.

**Vertex AI** serves open models too, but Sekisho has no Vertex provider in
release 1 (design section 8). Not researched further.

## 6. Self-hosted servers

| Server | Chat Completions | Responses | Anthropic Messages | Keys | Notes |
|---|---|---|---|---|---|
| vLLM | Yes | Yes (`/v1/responses`, retrieve, cancel) | Yes (`/v1/messages`, `/v1/messages/count_tokens`) | `--api-key` covers `/v1`, `/v2`, `/inference`, `/cohere`; "Do not rely on `--api-key` alone" | `max_tokens=0` on Messages is a 400 |
| SGLang | Yes | Listed **(weak)** | Yes, with `count_tokens`, registered automatically | — | Serves the loaded model whatever `model` says. Router and PD mode lacked `/v1/messages` until recent PRs |
| Ollama | Yes | Yes (agentgateway preset) | Yes, since v0.14.0 (Ollama blog, 2026-01-16) | The local server ignores keys; Ollama's cloud needs Bearer | Its Messages endpoint doesn't support `tool_choice`, `metadata`, `cache_control`, citations, PDF documents, image URLs or `count_tokens` |
| llama.cpp (`llama-server`) | Yes | Yes (translated to Chat Completions inside) | Yes, with `count_tokens` (PR #17570) | `x-api-key` in its example | "No strong claims of compatibility with the Anthropic API spec"; tool use needs `--jinja` **(weak)** |
| LM Studio | Yes | Its docs have a Responses page (not read) | Yes (`/v1/messages`) | `x-api-key` or Bearer when authentication is on | — |

All of them need `allow_private_network` when they run on the gateway's
network, as in Obot.

### 6.1 What a team can run itself

`xigh/open-weight-models` sorts models by the memory their weights need at
4-bit quantization: up to 128 GB (one high-end workstation), and an extended
tier up to 256 GB. The frontier open-weight models are past both: Kimi K3
(about 1.5 TB at 4-bit), GLM-5.3 (about 415 GB), DeepSeek-V4.1-Flash (about
410 GB), DeepSeek-V4-Pro (about 800 GB) and Mistral Large 4 (about 550 GB),
by the list's own estimates. What fits a workstation or one 80 GB server GPU
includes Qwen3.8-27B, gpt-oss-120b and -20b, Gemma 4 31B, GLM-4.7-Flash,
Nemotron 3.5 Super-VL and, in the extended tier, DeepSeek-V4-Flash and
GLM-5.3-Flash. So a team that self-hosts behind Sekisho will mostly run the
smaller models, and reach the frontier ones through a host or a cloud
**(inferred)**. P1 serves both: passthrough to the self-hosted servers, which
now speak Anthropic Messages, and translation for OpenAI-only hosts.

## 7. How others do it

**Obot** (`main`, 2026-11-13; its docs `configuration/model-providers.md` and
`llm-gateway/how-it-works.md`). Built-in providers include Mistral, Groq,
xAI, DeepSeek, OpenRouter, Cohere, vLLM and Ollama; `obot-platform/tools`
also has model-provider packages for DeepSeek, Groq, Ollama, vLLM, xAI, a
generic OpenAI provider and a generic Responses provider. "A custom provider
points at any OpenAI-, Anthropic-, Gemini- or Cohere-compatible endpoint."
For a server without the Responses API, an admin leaves **Serves the OpenAI
Responses API** off, and "the gateway then serves Responses API and Anthropic
Messages requests (from Codex or Claude Code, for example) to it through Chat
Completions." Ollama and vLLM "don't need a key." A base URL ending in `/v1`
is saved without it. Private addresses need **Allow private network
addresses**, as in Sekisho. Budgets cap "spend (USD), total/input/output
tokens or requests".

**ACH** (`1d5146e`). An environment's models are LiteLLM `model_name` values;
providers are LiteLLM's. ACH has no open-weight code of its own and inherits
LiteLLM's provider list.

## 8. Coding tools

- **Claude Code** sends Anthropic Messages. Anthropic's gateway page: "Any
  gateway that exposes a supported API format works. Anthropic doesn't
  endorse, maintain, or audit third-party gateway products, and doesn't
  support routing Claude Code to non-Claude models through any gateway."
  The makers' guides map every model tier and the subagent model (P5), and
  some set `CLAUDE_CODE_AUTO_COMPACT_WINDOW` to the model's context.
- **Codex** sends Responses; agentgateway translates to Chat Completions where
  needed. DeepSeek, MiniMax, Together, Fireworks, vLLM and llama.cpp serve
  Responses natively.
- **Gemini CLI**: Gemini format only; no path to open-weight hosts.
- **OpenCode, Pi, Qwen Code, Kilo CLI, Copilot CLI** can all use the OpenAI
  route, which works today; Copilot CLI, Pi and Qwen Code can also speak the
  Anthropic format (design 9.10's tool table).

## 9. How each claim was checked

All on 2026-11-13.

| Claim | How it was checked |
|---|---|
| Sekisho's current behaviour | Read `formats.rs`, `render.rs` (`backend`, `default_path_prefix`, catalog keys), `providers.rs` (`AWS_HOSTS`, `allow_private_network`), `models.rs` (price checks), `address.rs` |
| agentgateway custom provider, presets | v1.7.0 `schema/config.json` (`CustomProvider`, `ProviderFormat`, `ProviderPreset`, `LocalModelAIProvider`); `crates/llm/src/custom.rs` read in full |
| Translations, stream usage, cache convention | `crates/agentgateway/src/llm/mod.rs`: `CHAT_TRANSLATIONS`, `supported_chat_formats`, `chat_translation`, `cache_convention_for`, the `include_usage` block; `conversion/completions.rs` and `conversion/openai_compat.rs` (`stream_options`) |
| Reasoning fields | `crates/llm/README.md`, "Upstream reasoning responses" |
| Bedrock Runtime and Mantle | `crates/llm/src/bedrock.rs` (`BedrockEndpointPreference`, `resolve_endpoint`, host and signing name) |
| Catalog coverage and tags | Python over Sekisho's catalog copy: models per provider, cache-read prices, Bedrock tags, Azure entries |
| DeepSeek | https://api-docs.deepseek.com/guides/anthropic_api, https://api-docs.deepseek.com/guides/responses_api, https://api-docs.deepseek.com/quick_start/pricing |
| Moonshot | https://platform.kimi.ai/docs/guide/claude-code-kimi; weights and licence from the Hugging Face cards and K3's `LICENSE` (section 3.1) |
| Z.ai | https://docs.z.ai/devpack/latest-model; pay-as-you-go URL from search summaries **(weak)** |
| MiniMax | https://platform.minimax.io/docs/llms.txt and https://platform.minimax.io/docs/api-reference/text-anthropic-api.md |
| Alibaba | Search summaries of https://www.alibabacloud.com/help/en/model-studio/claude-code; page not opened **(weak)** |
| Mistral | https://docs.mistral.ai/getting-started/models/models_overview/ |
| Together | https://docs.together.ai/docs/inference/openai-compatibility |
| Fireworks | Search summaries of https://docs.fireworks.ai/tools-sdks/anthropic-compatibility and https://docs.fireworks.ai/nexus/harnesses/claude-code **(weak for `count_tokens`)** |
| OpenRouter | Search summaries of https://openrouter.ai/blog/tutorials/claude-code-openrouter/ and mmornati/system-one-router PR #7 **(weak)** |
| Bedrock's February 2026 models | Search results citing https://aws.amazon.com/about-aws/whats-new/2026/02/amazon-bedrock-adds-support-six-open-weights-models |
| vLLM | https://docs.vllm.ai/en/latest/serving/online_serving/ (endpoint index) and `.../online_serving/openai_compatible_server/` (`--api-key`) |
| SGLang | Search summaries of https://docs.sglang.io/docs/basic_usage/anthropic_api and sgl-project/sglang PRs #28008, #29474, #43566 **(weak for Responses)** |
| Ollama | https://docs.ollama.com/api/anthropic-compatibility; version from https://ollama.com/blog/claude (via search) |
| llama.cpp | Search summaries of `tools/server/README.md`, PR #17570 and the Hugging Face blog "New in llama.cpp: Anthropic Messages API" |
| LM Studio | https://lmstudio.ai/docs/developer/anthropic-compat |
| Anthropic's gateway stance | https://code.claude.com/docs/en/llm-gateway |
| Obot | `gh api` reads of `docs/docs/configuration/model-providers.md` and `docs/docs/llm-gateway/how-it-works.md` at `main` `3b7263a`; tree of `obot-platform/tools` |
| ACH | grep of the local clone for provider configuration; `docs/api-reference/ach.ackstorm.ai.md` (`models` field) |
| Wagtail's criteria and providers | https://wagtail.org/blog/comparing-open-weight-ai-models-and-providers/ (read in full through WebFetch's summary) |
| `xigh/open-weight-models` | `README.md`, `config.toml` and `LICENSE` at `ed2fece` through `gh api`: criteria, generalist, code, licence and rejected tables, and the release-tracking tool's description |
| Licences and dates | Hugging Face model API (`/api/models/<id>`: `cardData.license`, `license_name`, `gated`, `createdAt`) for the 14 models in section 3.1; Kimi K3's `LICENSE` file read in full |
| Llama 4 EU clause | https://dev.meta.ai/llama/llama4/use-policy/ (after two redirects from llama.com) |
| Scaleway | https://www.scaleway.com/en/docs/generative-apis/reference-content/integrate-with-claude-code/ |
| Neuralwatt | https://portal.neuralwatt.com/pricing (flagged by Norton; see section 4.1); base URL from search results **(weak)** |
| Catalog lifecycle data | Python over Sekisho's catalog copy: `status` values (736 none, 165 `deprecated`, 18 `beta`, 1 `alpha`); no retirement dates |

Not checked: whether each self-hosted server honours `include_usage` in
practice; Groq, DeepInfra, Baseten, Cerebras and Hugging Face beyond
agentgateway's presets; the coding plans' terms; Vertex AI; TensorX and
Argyll Data; the `glm-5.3`, `minimax-community` and `kimi-k3.1-pro` licence
texts; `xigh/open-weight-models`' benchmark numbers, which this note doesn't
use.
