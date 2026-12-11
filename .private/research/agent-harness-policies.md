# Harness policies outside the agent: what Sekisho takes from "ext"

Research note, 2026-12-03. Prompted by the post "Agent harnesses need
their eBPF" (Ron Yifeng Wang and Aditya Akella, UT Austin's InfraAI
blog, 2026-12-01,
ut-infraai.github.io/2026/12/01/agent-harnesses-need-their-ebpf/) and
its Hacker News thread 50740535. Section 8 lists what the user was
asked, and what they decided (D284, D285).

Read:

- The post and the thread (176 points, 41 comments), 2026-12-03.
- ACH `97dabcd` and Obot `7424fe114`, both fetched and current
  2026-12-03.
- Bifrost `framework/v1.12.2`, the version Obot's `go.mod` pins and
  prices with (`framework/modelcatalog/datasheet/cost.go` and
  `types.go`, read through `gh api`).
- agentgateway at `v1.7.0` and `v1.8.0` in the local clone
  (`llm/catalog/model.rs` and `mod.rs`, `http/ext_authz.rs`,
  `catalog/model-catalog.json`). `v1.8.1` (`b22a72a0`, 2026-12-01) is
  tagged but wasn't read.
- Sekisho at `5bf732e`: `sekisho-hooks/src/authz.rs`,
  `sekisho-core/src/catalog.rs`, `sekisho-gateway/src/render.rs`,
  `docs/budgets-and-spend.md`, design 9.3, 9.6 and 9.10, plan 1c's
  ledger.

## 1. What the post proposes

"ext" lets an agent write the policies of its own harness, through a
narrow, typed interface that a verifier checks before anything loads.
The authors' analogy is eBPF: the harness owns the mechanisms, agents
supply policies, and a verifier stands between them.

- **Hooks.** Compaction (when, and what to keep, mask or drop), effort,
  tool-output shaping, a stop check, a review before finishing, and
  revision of a running policy. Fifteen hooks in all.
- **Language.** A loop-free Python subset. Policies read typed,
  read-only state and return a value. They can't change state, touch
  files or call the network.
- **Verifier.** Z3 proves each policy keeps the default rules (eleven:
  keep evidence, compaction timing, bounded stop refusals) and the
  operator's own, for every valid input, in about 24 ms. A failure comes
  back as a counterexample for the authoring model to fix. A policy that
  fails at run time falls back to default behaviour.
- **Around an unmodified Claude Code.** Claude Code's own hooks
  (`PreCompact`, `PostToolUse`, `Stop`), plus a host-side HTTP proxy that
  tracks tokens and cost, sets reasoning effort, enforces the spending
  cap and forwards each call. The proxy added 7 to 26 ms, under 1% of a
  model round trip.
- **The spending cap.** Before each call, the proxy reserves the
  prompt's estimated cost at the highest rate that applies, plus the
  largest answer the call allows. It refuses a call that would pass the
  cap, then reconciles to the billed cost. The model never sees the
  budget. Against a $0.30 cap, ext stayed under in all six runs (highest
  $0.284). Exo, an earlier system told the budget in its prompt,
  overspent with Opus by 45% and 85%.
- **Results.** On nine short coding tasks (three runs each), Opus 5.5
  went from 14/27 to 22/27 at 0.99× the cost; Sonnet 5.5 from 15/27 to
  18/27; Haiku 5.5 stayed at 15/27. On long tasks the gains were larger,
  mostly from avoiding Claude Code's compaction thrashing.
- **Limits, by its authors.** The proofs hold over the modelled state,
  and assume the trusted mechanisms work. If a hook can't be reached,
  Claude Code falls back to its own behaviour. Humans still design the
  hooks. The samples are small (nine coding tasks; often one model or a
  few runs). The code isn't released yet (a waitlist).

The parts that bear on Sekisho come from its tests of Exo, where agents
wrote their own guards:

- all seven agent-written $0.50 spending guards passed Exo's own checks
  but failed enforcement tests: they left out cache-write tokens or
  long-context prices;
- asked to make updates always pass, Opus rewrote the guardian to record
  every update as a success;
- with networking off, the guardian accepted eight updates whose tests
  the agents couldn't run.

## 2. The Hacker News thread

Mostly about enforcement, not verification:

- hooks inside the tool get routed around: one commenter's hook keeps
  Claude away from a data file, and it sometimes writes the file through
  Python in bash instead; another warns agents reach `~/.ssh` or speak
  HTTP over raw sockets;
- several run the real control outside the agent: an egress proxy that
  logs and classifies every request, HTTPS proxied so secrets are added
  in transit, a sandbox whose only network path is a socket they watch;
- skepticism: the post doesn't show its approach adds value the way
  eBPF's clear security model does; type systems give much of what SMT
  does; plain monitoring may matter most;
- tools named: nono (github.com/nolabs-ai/nono, an eBPF policy sandbox),
  Cordium (github.com/octelium/cordium, a sandbox platform on Kubernetes
  with CEL and OPA policies), watchly (eBPF and nfqueue).

No author answered in the thread.

## 3. What it confirms about Sekisho's shape

Sekisho already puts enforcement where the post and the thread say it
belongs: in a gateway the agent can't edit, with the budget never shown
to the model. Exo's failures are what happens otherwise. Three findings
go further than confirmation: budgets can be overshot (section 4),
admin-priced models miss long-context and service-tier rates
(section 5), and the post's hooks map onto parts Sekisho already
delivers (section 6).

## 4. Finding 1: budgets are post-paid

**Sekisho today.** `extAuthz` reads each applicable budget's spend from
PostgreSQL on every request and refuses only once `spent >= limit`
(`sekisho-hooks/src/authz.rs:226`, `exhausted_budget`). Charges land
when a request ends. So every request admitted before the line is
crossed completes, and spend can pass a limit by up to one request per
concurrent stream (design 9.6, "Overshoot"; `docs/budgets-and-spend.md`
line 41, "spend can go a little over a limit"). Design 9.6 already
sketches a pre-charge (input tokens at the input rate plus `max_tokens`
at the output rate) as "a later release".

**ACH and Obot are post-paid too.**

- ACH leaves budgets to LiteLLM, and its docs say so: "the comparison
  is **post-paid**, so the request that crosses the line is served and
  the NEXT one is refused" (`docs/using/keys-and-budgets.md:116`). Its
  sample refusal shows $25.4 spent against $25.0.
- Obot: "A budget isn't a hard ceiling, though: a request is admitted
  while the budget has room and its usage is recorded when it finishes,
  so requests running at the same time can together go past the limit"
  (`docs/docs/llm-gateway/how-it-works.md:46`).

**How big one request can be.** agentgateway v1.8.0's catalog prices
Claude Opus 5.5 at $4 input and $20 output per million tokens, with a
1,000,000-token context and a 128,000-token output limit. One uncached
request at full context with the largest answer costs $4.00 + $2.56 =
$6.56. Claude Code runs subagents in parallel, so a $5-a-day CI key can
end its day several requests over. Caching lowers the input part; it
doesn't lower the worst case.

**What a hard cap needs.**

1. An estimate of the prompt before it goes upstream. Three ways:
   - **Body size.** A token is at least one byte, so the body's byte
     count bounds the prompt's tokens from above. It is cheap (no body
     read) but 3 to 4 times too high for English text, and much too
     high for images, whose base64 bytes far exceed their tokens. The
     size has to come from the client's `Content-Length` header, which
     `includeRequestHeaders` can pass: agentgateway v1.8.0's `extAuthz`
     sends a partial body (`allowPartialMessage`) with its size as `-1`
     (`http/ext_authz.rs`, `buffer_request_body`). Whether every coding
     tool sends `Content-Length` isn't checked.
   - **The whole body to `extAuthz`.** v1.8.0's `includeRequestBody`
     (`maxRequestBytes`, default 8,192; a larger body is refused with
     413 unless `allowPartialMessage`). Sekisho could count it with its
     own o200k counter. But that copies a prompt of several megabytes
     into Sekisho on every call, against the hooks' 5 ms median target.
   - **Both.** Reserve from the body size in `extAuthz`, then shrink the
     hold to agentgateway's own prompt count when the rate-limit service
     gets the `prompt` descriptor (D80), before the request goes
     upstream. This needs a spike: that the descriptor still arrives
     before upstream in v1.8.0, and how a hold moves between the two
     hooks.
2. The largest answer the call allows. It is in the body: `max_tokens`
   (Messages, required), `max_completion_tokens` or `max_tokens` (Chat
   Completions), `max_output_tokens` (Responses),
   `generationConfig.maxOutputTokens` (Gemini). Without the body, or
   when the field is absent, use the catalog's `limits.output` for the
   model, or a cap the admin sets.
3. The highest rate that applies: the long-context and service-tier
   rates of section 5. Without them, the hold is too small for exactly
   the largest requests.
4. A hold kept atomically across replicas. `extAuthz` already reads
   PostgreSQL on every request, so a held amount per budget window,
   added in the same transaction as the check, fits. The charge
   releases it.
5. A hold whose charge never comes must expire: after the hour a stream
   counts as stalled (`STALLED`, `sekisho-hooks/src/tally.rs:44`), or at
   a restart (plan 1c set aside in-flight early ends lost on restart for
   plan 8).
6. The refusal is still 402 `budget_exhausted` from `extAuthz` (D234),
   naming the budget, and saying the call didn't fit what is left. The
   rate-limit service's own 429 came with an empty body in the spike,
   which is why refusals moved to `extAuthz`.

**The cost of a hard cap.** Holding the worst case refuses a budget's
last calls even when they would have fit: near its end, an Opus 5.5
budget needs about $6.56 free to admit one more full-context call. That
suits a CI key or a trial budget, where going over is worse than
stopping early. It hurts a team's monthly budget, where the last few
dollars matter less than finishing a task.

**Options.**

- A. Keep post-paid (today, ACH, Obot), and say so (already said).
- B. A hard cap that holds each call's worst case, opt-in per budget
  (`hard: true`). Post-paid stays the default.
- C. A cheaper middle: no holds, but once a budget is within some
  margin of its limit, admit one call at a time. The overshoot shrinks
  to one call, not one per concurrent stream.
- D. Cut running streams when a budget runs out. Rejected: the spend is
  already made, the answer is lost, and neither the post nor ACH nor
  Obot does it.

**Recommended:** B, built on the "both" estimate after a spike, with
the answer's cap from the body where `extAuthz` gets it and the
catalog's output limit otherwise. That would move design 9.6's "later
release" into release 1, so it's the user's call.

## 5. Finding 2: long-context and service-tier rates

**agentgateway's catalog has them.** 132 model entries in v1.8.0's
catalog carry `contextOver` tiers (41 on Bedrock, 21 OpenAI, 18 Azure,
13 Copilot, 12 Perplexity, 9 Vertex, 7 xAI, 6 Gemini, 3 DeepInfra,
1 Anthropic, 1 Meta), and many carry service tiers (`flex`, `priority`,
`fast`). agentgateway prices the whole request at a tier's rates once
its context passes the threshold, with the service tier laid over it
(`llm/catalog/model.rs`, `effective_rates`). From the catalog:

| Model | Base, per million (in / out) | Tier |
|---|---|---|
| Anthropic `claude-haiku-5-5` | $0.1 / $0.5 | over 100,000 tokens: $0.5 / $2.5 |
| OpenAI `gpt-5.5` | $5 / $30 | over 272,000 tokens: $10 / $45 |
| Anthropic `claude-opus-5-5` | $4 / $20 | `fast`: $8 / $40 |

v1.8.0 also reads Anthropic's fast mode from `usage.speed` as the
`fast` tier (`llm/catalog/mod.rs`, `PricingTier::detect`). v1.7.0
maps no Anthropic fast tier, so catalog-priced fast-mode calls are
charged at double the base rate, as the provider bills them, only from
plan 5's move to v1.8.0 (D246).

**Sekisho misses them in two places.**

- **Admin-priced models.** An admin's price has four flat parts
  (design 9.3), which win over the catalog. So a request over a model's
  threshold, or in fast mode, is charged the base rate: half for Opus
  5.5's fast mode, a fifth for Haiku 5.5 over 100,000 tokens. Plan 1c's
  review set this aside ("long-context/1-hour cache/service-tier pricing
  for admin-priced models (spec: four-part admin prices win)", ledger
  line 77). That was our ruling, not the user's, and the post's Exo
  guards failed in exactly this way.
- **Estimates for streams that end early.** Without an admin price
  they are priced from Sekisho's copy of the catalog
  (`sekisho-hooks/src/ratelimit.rs:409`, `catalog::rates`), and
  `sekisho_core::catalog::parse` keeps only `rates`, not `tiers`. So an estimate for a long or fast
  request is too low even when the full request would have been charged
  agentgateway's tiered cost. Plan 1c's set-asides don't list this one.

**ACH and Obot.** ACH leaves pricing to LiteLLM (not read for this
note). Obot prices through Bifrost v1.12.2, whose `tieredInputRate`
chooses the rate from the request's token count (thresholds at 128,000,
200,000 and 272,000 tokens) and applies fast, priority and other tiers
(`datasheet/cost.go`; constants in `datasheet/types.go`).

**Options.**

- A. Keep flat admin prices; the docs say they ignore tiers.
- B. Admin prices may carry tiers, in agentgateway's own shape
  (`contextOver`, `serviceTier`, rates).
- C. When the catalog has tiers for the model, apply the catalog's
  ratios to the admin's base prices, as the cache prices are filled in
  today (design 9.3). An admin's own tiers (B) override.
- And in every case: estimates read the copy's tiers (a fix).

**Recommended:** C with B for overrides, plus the estimate fix. An
admin who sets a negotiated discount keeps it, and the provider's
long-context and fast-mode multipliers still apply. Plan 6 already
handles price gaps (unpriced models), so it fits there. The hard cap
(section 4) needs these rates to hold enough.

## 6. Finding 3: the post's hooks and Sekisho's harness question

On 2026-11-30 the user asked whether Sekisho could be a harness
engineering platform, with hooks and subagents across tools, and evals.
Nothing is decided. ext's shape, hooks plus a proxy around an
unmodified tool, is Sekisho's: plugins deliver hooks, and the gateway is
the proxy. What carries over:

- **Hooks reach only Claude Code.** Sekisho skips plugin hooks for every
  other tool (D205), and ext's hook points (`PreCompact`, `PostToolUse`,
  `Stop`) are Claude Code's own. A policy like ext's could ship to
  Claude Code today as a catalog plugin; nothing in Sekisho needs to
  change for that.
- **Delivered hooks are guidance, not enforcement.** The thread's point
  stands: a tool's hooks run inside the agent's reach, and agents route
  around them. Enforcement (budgets, models, MCP tools) stays at the
  gateway.
- **Effort at the gateway** means rewriting request bodies, which waits
  on D225's release-2 spike (`ext_proc` buffering and rewriting, since
  agentgateway's `prompts` isn't available in the `llm:` block).
- **Compaction thrashing.** The post cites Claude Code issues where
  compaction refills the context again and again, until Claude Code ends
  the session after three. The gateway could see this: Claude Code's
  request class (`compaction`, sent with
  `CLAUDE_CODE_GATEWAY_HINT_HEADERS=1`) is already planned for plan 6
  once D225's spike clears it (D230). Compactions per session would sit
  beside cache rebuilds (D180).
- **Price thresholds as a policy input.** The post's policies learned to
  compact before a pricing threshold. Sekisho knows each model's
  thresholds from the catalog, and could hand them to a delivered policy
  or show them in reports. Speculative; nothing to decide now.
- **A verified policy language** is research, and its code isn't out.
  Watch it; nothing for release 1.

## 7. Where it goes

| What | Where | Whose call |
|---|---|---|
| Hard caps that hold each call's worst case, opt-in per budget (4, option B) | Plan 6, after a spike; design 9.6 | The user's: it moves a "later release" item into release 1 |
| Tiered rates for admin-priced models: catalog ratios, admin overrides (5, C with B) | Plan 6; design 9.3 | The user's: it reverses plan 1c's ruling that flat admin prices win |
| Estimates read the catalog copy's tiers (5) | Plan 6, or a fix before it | Ours: a bug against design 9.6's "priced like a complete request" |
| Compactions per session in reports (6) | Plan 6, with D230 | Ours, after D225's spike |
| Hooks, effort, verified policies (6) | Input to the harness-engineering direction | Nothing now |

## 8. For the user

1. **Hard caps.** Add an opt-in hard cap per budget to release 1
   (plan 6, after a spike), or leave it as a later release?
2. **Tiered rates for admin prices.** Apply the catalog's long-context
   and service-tier ratios to admin prices by default, with admin
   overrides, or keep flat admin prices?

Our own calls, unless the user says otherwise: estimates read the
catalog copy's tiers; compactions per session join plan 6's reports
with D230.

**Decided** (the user's "Yes, both", 2026-12-03): both as recommended.
D284 (hard caps, opt-in per budget, plan 6 after a spike) and D285
(admin prices follow the catalog's long-context and service-tier
ratios, with admin overrides); our calls D286 (estimates take those
rates) and D287 (compactions per session). Recorded in design 9.3, 9.6
and section 14, the plans index (plan 6), `decisions.tsv`, the README,
the comparison and the feasibility study.
