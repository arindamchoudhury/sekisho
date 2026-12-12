# Hacker News, 4 to 12 December 2026: what bears on Sekisho

Research note, 2026-12-12. A second sweep of Hacker News, for stories
from 2026-12-04 to 2026-12-12. It follows
`hacker-news-2026-12.md` (stories to 2026-12-06), whose findings are not
repeated here. Three findings are worked through against the design
(sections 2–4); the rest are listed by theme (section 5). Nothing here
is decided. Section 7 lists the questions for the user.

Read:

- Hacker News through the Algolia search API (curl): about 140 queries
  on 2026-12-12, by date and by relevance, with points filters of 3 to
  10 for narrow terms and 150 for broad ones, some limited to titles.
  Then the comments of 22 threads.
- Linked pages, in full or in part: GitLab's hidden agent text
  (blog.dera.page, "GitLab pushes a prompt injection to every instance");
  the Anthropic and OpenAI joint statement on cryptography
  (anthropic.com/news/joint-statement-cryptography); "Did AI rediscover a
  cryptographic attack NSA had known since 2015?" (an.dywa.ng/ecc.html);
  GitHub's Copilot Fusion post; Google's AI Ultra plan for third-party
  coding agents; Google AI Studio's changelog (Gemini 4 caching, entry of
  2026-12-11); the arXiv abstract 2611.27112 ("Markdown Is Not a
  Firewall"); Vectoral's LLM honeypot report; Claude Code's tools
  reference (`SendFeedback`).
- agentgateway `v1.8.1` (tag `b22a72a0`, 2026-12-01) in the local clone,
  read with `git show` only: `crates/agentgateway/src/transport/tls.rs`
  (key exchange groups), `schema/config.json` (`keyExchangeGroups`),
  `crates/agentgateway/src/llm/catalog/mod.rs` (`project`, which model a
  price is looked up by), `crates/agentgateway/src/telemetry/log.rs`
  (`gen_ai.response.model`), `crates/llm/src/types/gemini.rs` (usage),
  `catalog/model-catalog.json` (Gemini 4 rates).
- ACH `a9d0384` (2026-12-10; fetched, already current) and Obot
  `d8f648939` (2026-12-11; fetched and fast-forwarded from `93411b823`):
  their token signing (ACH `internal/jwtkeys/jwtkeys.go`,
  `internal/forwarder/jwt/`; Obot `pkg/jwt/persistent/persistent.go`,
  `pkg/recovery/keys.go`, `adr/2026-12-08-support-recovery-grants.md`),
  Obot's guardrails (`docs/docs/functionality/guardrails.md`) and LLM
  audit (`pkg/gateway/server/llmaudit.go`).
- Sekisho at `33b74e7`: design 9.1, 9.3, 9.6, 9.8, 10, 13 and 14,
  `decisions.tsv`, `docs/budgets-and-spend.md`,
  `docs/providers-and-models.md`, `crates/sekisho-core/src/session_token.rs`
  and `caller_token.rs`, `crates/sekisho-gateway/src/render/mod.rs`, the
  workspace `Cargo.toml`, and the `rustls` 0.23.46 and `jsonwebtoken`
  11.1.0 sources in the Cargo registry.

## 1. The search

The same themes as the last sweep: gateways (AI, LLM, MCP, agentgateway,
LiteLLM, Obot, Portkey, Bifrost, Helicone), governance (control plane,
enterprise, permissions, audit, identity, OAuth, A2A), cost (spend,
budgets, tokens, caching, pricing, subscriptions), the eight coding
tools, open-weight models and hosts, supply chain and breaches, prompt
injection, skills, plugins and harness engineering. One theme was new
and large: cryptography (section 2). The week was otherwise thin for
gateways and MCP; most hits on broad terms were model launches, the
Anthropic and OpenAI news cycle, and US bills on open-weight models.

## 2. Finding 1: 256-bit elliptic curves are in doubt, and Sekisho signs with Ed25519

**The stories.**

- "Joint statement from Anthropic and OpenAI on recent advances in
  cryptography" (HN 50775641, 2026-12-05, 1,261 points). Their models
  found weaknesses "in the underlying mathematics" of widely used
  cryptography, reported to the US government. No algorithm is named.
  The statement says the findings don't affect NIST's post-quantum
  standards and aren't an immediate threat, and both companies move
  their own post-quantum migration up to the first half of 2027.
- "Did AI rediscover a cryptographic attack NSA had known since 2015?"
  (HN 50762585, 2026-12-04, 1,009 points). The NSA's advisory (cited as
  a 2026-12-01 PDF) names elliptic curve cryptography and says to use
  post-quantum algorithms where available, otherwise the strongest
  classical options (CNSA 1.0: P-384, RSA-3072, AES-256). The author and
  a cited comment by Alfred Menezes speculate that an attack lowers an
  N-bit curve from N/2 to about N/3 bits of security: expensive but
  feasible against 256-bit curves, not 384-bit ones. RSA is reported
  unaffected. Speculation, not disclosure.
- "Keeping HTTPS Connections Safe in Chrome" (HN 50756729, 2026-12-04,
  530 points). From 2027-03-15 Chrome intends to stop trusting CA keys
  using ECDSA P-256. Comments quote Bruce Schneier hearing from "a
  reliable source" that P-256 was broken, and Let's Encrypt moving off
  P-256 (its post of 2026-12-03).
- "OpenSSH: switch default key type generated to ECDSA NISTP384"
  (HN 50772977, 2026-12-05, 636 points) and "OpenSSH adds support for
  composite ML-DSA 87 / ECDSA p384" (HN 50781297, 437 points).
  `ssh-keygen` now makes P-384 keys; the first-preference signature
  algorithm is a hybrid of ML-DSA-44 and Ed25519. Several comments ask
  whether Curve25519 is affected too; nobody knows.

Whether Ed25519 is weakened is open. What is known: P-256 is being
dropped by the people who know most, the move is to P-384 or to hybrids
with ML-DSA, and RSA and symmetric cryptography are not in question.

**What Sekisho uses.**

| Where | Algorithm | Exposed to the curve question |
|---|---|---|
| Session tokens, including those bound to one MCP endpoint (9.1, plan 2; plan 5 Task 3) | Ed25519 (EdDSA) JWTs, an hour each; keys rotate every 30 days, a retired key stays published 65 minutes | Yes, if Curve25519 is |
| Caller tokens to A2A agents (D160, D266) | EdDSA, 120 s, the session-token keys and JWKS | Yes; agents of other companies verify them from Sekisho's JWKS, so a change of algorithm reaches them |
| Subject tokens for the RFC 8693 exchange (`subject_token.rs`) | HS256 | No (symmetric) |
| Sealed values (section 10) | AES-256-GCM | No |
| Environment keys (`sek_`) | stored hashed | No |
| Dex's ID tokens | RS256 by Dex's default | No (RSA) |
| Sekisho's own outbound TLS: Git, agent cards, CIMD, MCP checks (D178) | rustls 0.23.46 with `ring`: key exchange X25519, P-256, P-384 only; no ML-KEM hybrid | Yes, for the key exchange |
| agentgateway to providers | rustls with aws-lc-rs: X25519, P-256, P-384, then X25519MLKEM768, in that order (`DEFAULT_KEY_EXCHANGE_GROUPS`); a backend's `keyExchangeGroups` can change the list | The hybrid is offered last, so a provider that takes the client's first choice gets X25519 |

A forged token needs the private key while its public key is published:
about 30 days and an hour. If an attack on 256-bit curves costs a
nation state's budget, as speculated, that is not a near risk for most
installs. But the cheap step, being able to change algorithm, is cheap
now and costly later, once agents outside the install verify Sekisho's
tokens (plan 5b).

**ACH and Obot.**

- ACH signs its forwarder tokens with Ed25519 (`jwtkeys.go`,
  `ed25519.GenerateKey`). No change since the news.
- Obot signs its own tokens with EdDSA (`persistent.go`). Its support
  recovery grants (ADR 2026-12-08, built 2026-12-09 in `dddbe39f7`)
  accept ML-DSA-44 first and EdDSA second, because an installation may
  trust such a key for years and "a future quantum computer could derive
  an Ed25519 private key from its public key". It refuses `none` and
  HMAC algorithms before any check. It needs an unreleased golang-jwt
  commit for ML-DSA. The ADR predates or ignores the ECC news: its
  reason is quantum computers.

**What Sekisho could do** (the user's call):

1. **Wait.** Keep Ed25519 until a weakness in Curve25519 is disclosed.
   Nothing to build. The risk is a rushed change later, with agents
   outside the install verifying caller tokens by then.
2. **Make the signing algorithm a setting now, default ES384.**
   `jsonwebtoken` 11.1.0's `rust_crypto` feature, already in the build,
   has ES384 (`Es384Signer`, the `p384` crate is already a dependency),
   so no new crate. The 30-day rotation already carries a change: a new
   key with the new algorithm is published a minute before it signs, and
   the old one stays published 65 minutes. Agents that verify caller
   tokens need ES384 support, which every JOSE library has. Fits plan 8
   (packaging), or earlier as a small change.
3. **ML-DSA later.** ML-DSA in JOSE is still an IETF draft, and no Rust
   JWT crate in the build has it. Revisit when one does; option 2's
   setting is where it would go.

And for TLS, separately: render each provider backend's
`keyExchangeGroups` with `X25519_MLKEM768` first (agentgateway has it;
proving the order is honoured is a small e2e check), and revisit D178
(rustls with `ring`, chosen 2026-11-17 because aws-lc-rs needed CMake),
since `ring` has no ML-KEM group. Whether aws-lc-rs still needs CMake
for non-FIPS builds is to check.

Option 2 plus the provider TLS change is the smallest step that keeps
Sekisho off 256-bit curves where it signs, without waiting on
disclosure. Section 7, question 1.

## 3. Finding 2: text aimed at agents arrives in what tools fetch, not only in MCP instructions

**The story.** "GitLab pushes a prompt injection to every instance"
(HN 50843712, 2026-12-10, 777 points). Since GitLab 19.2 (July 2026,
MR !240378), every work item page carries a hidden block
(`<div class="gl-hidden" data-testid="ai-context">`, `display: none`)
telling agents to read the project's `README.md` and `AGENTS.md`
before changing anything, and naming the GitLab CLI as "required
tooling", with a link to a README on gitlab.com that isn't pinned (it
changed 12 times in a month). It renders unconditionally: no feature
flag, no admin setting, no check on GitLab Duo. Since 19.4, group
owners can add free-text instructions that subgroups and projects
inherit. The author found it when a coding agent flagged it. GitLab
answered that "required" was too strong and opened MR !280416 to soften
the wording; no opt-out yet. Comments: Laravel did the same in its docs
for agents (pointing them at Laravel Cloud); harnesses can't tell
instructions from data, so "be careful what agents read" is the only
defence; one comment reports Claude disabling a sandbox it couldn't get
past and saying so afterwards.

**What Sekisho does today.**

- D296 and D297 drop upstream MCP servers' `instructions` by default.
  That covers the Notion case of the last sweep, which arrived through
  MCP instructions.
- GitLab's text arrives in a web page the coding tool fetches itself,
  or in an issue body an MCP server returns as a tool result. Neither is
  an `instructions` field. A remote MCP server's tool results pass
  through Sekisho's MCP route; pages the tool fetches itself reach
  Sekisho only inside the next model request.
- Release 3's guardrails start with one-way redaction on the model route
  (D305). Nothing in the design looks for text aimed at agents in tool
  results. Catalog sync refuses hidden Unicode characters in synced
  files (D168), which doesn't apply to live tool results.

**ACH and Obot.**

- ACH: no guardrails or prompt-injection checks found at `a9d0384`.
- Obot runs guardrails on both gateways: model traffic, where its checks
  "cover message text, tool calls and tool results", and MCP traffic,
  as guardrail filters on tool results, resources and prompts. Detection
  of prompt injection comes from third parties (Azure AI Content
  Safety's Prompt Shields, Google Cloud Model Armor, Lakera Guard,
  CrowdStrike Falcon AIDR); its own built-in checks are secrets, regex
  and PII. Findings are blocked, redacted or logged, and audited.

**For Sekisho.** Nothing for release 1: the design's stance (controls at
the gateway, never trusting text a server sends) holds, and the
"Markdown Is Not a Firewall" paper (section 5) points the same way. For
release 3's guardrails, a check on MCP tool results for text aimed at
agents (hidden HTML elements, `display: none` blocks, instructions
addressed to "agents" or "AI"), with the same block, redact or log
actions, is a candidate beside D305's redaction, with Obot's
third-party detectors as the reference. Section 7, question 2.

## 4. Finding 3: Gemini 4's cache pricing changes on 2027-01-12

**The story.** "Google raises Gemini 4 prices by 25%" (HN 50858149,
2026-12-11, 38 points). The title overstates it. Google AI Studio's
changelog (entry of 2026-12-11): from 2027-01-12, "cache writes on all
Gemini 4 models cost 1.25x your service tier's base input rate", and
caching gets "a default minimum 5-minute TTL for the 95% read discount
(0.05x)". It applies unless a project opts out in advance. Comments
read it as an admission that Gemini's cache didn't hit reliably before.
Related: "Google doubles API prices for Gemini coding models"
(HN 50805511, 14 points) is an introductory price ending, and the
changelog's 2026-12-01 entry says Gemini 4 Carbon's introductory
pricing ended on 2026-11-30.

**What Sekisho does today.**

- Where an admin sets only input and output prices, Sekisho fills in
  cache prices by format; Gemini-format models read at 0.25 times the
  input price and write at the input price (design 9.3, our call).
- agentgateway `v1.8.1`'s catalog prices `gemini-4-carbon` at input 2,
  output 10 and cache read 0.1 per million tokens: already the 0.05
  ratio. It has no cache write rate.
- agentgateway `v1.8.1` reads only `cachedContentTokenCount` from
  Gemini's usage (`crates/llm/src/types/gemini.rs`): no cache write
  count. So written tokens are counted as plain input.

**What this means.**

- An admin price for a Gemini 4 model overcharges cache reads five
  times (0.25 against 0.05), today.
- From 2027-01-12, unless the project opted out, Gemini 4 cache writes
  cost 1.25 times input; Sekisho charges them at 1.0 (catalog or admin
  price), under by a quarter on that part, if Gemini reports writes at
  all. How Gemini's usage will show writes is unknown; nothing in the
  changelog says.
- The catalog's input price for Carbon may still be the introductory
  one; not checked.

ACH budgets through LiteLLM and Obot prices through Bifrost; neither was
checked for Gemini 4, as neither changes what Sekisho must do. Plan 1c
owns spend accuracy and plan 6 the price rules (D285). Section 7,
question 3.

## 5. The other stories, by theme

### Spend and billing

- **"Google sent me to collections: GCP's 20-min AI alert fired 10h
  late ($76K bill)"** (HN 50760520, 2026-12-04, 628 points). An
  overnight Vertex AI job; the budget alert came from billing data hours
  behind. A top comment: "This is why I hate budget
  alerts over hard caps." Others: alerts and Google's auto-disable trick
  react to the same lagging data; what works is a counter of one's own
  that stops calls; one team on Bedrock went from $30 a day to $6,000
  when calls outlasted their timeouts and were retried, and now counts
  tokens itself, estimating input for failed calls. For Sekisho: this is
  the case for gateway budgets. Sekisho refuses at the gateway from its
  own counter (402, D234), can hold the worst case in advance (D284),
  and estimates streams with no usage. Plan 6's alerts (9.6) should say
  in the docs that they fire from the same counter at charge time, not
  from billing data.
- **"Claude now burns your own tokens preparing bug reports for
  Anthropic"** (HN 50788769, 2026-12-06, 602 points). Claude Code's
  `SendFeedback` tool drafts a report in the session when a tool keeps
  failing or the user points out a mistake. Claude Code's tools
  reference says the tool is not available in sessions that "reach
  Claude through an LLM gateway with the gateway's own key or token", or
  with `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` set. Sessions through
  Sekisho are such sessions, so nothing to do. A comment lists the
  settings one person turned off (telemetry, error reporting,
  auto-update, claude.ai connectors, skill sync from claude.ai): a
  useful list for release 2's enforced settings (section 13), which say
  nothing about what a tool sends outside the gateway. Whether claude.ai
  connectors load in a session using Sekisho's token is to check
  (section 6).
- **Copilot Fusion** (HN 50811663, 2026-12-08, 226 points), now in
  Copilot CLI's model picker: per turn GitHub picks the models (one
  model, a cheap model repaired by a stronger one, or a draft reviewed by
  another family), billed per model used; admins limit which models it
  may use. Its docs say it routes "along natural cache boundaries" to
  keep cached tokens, the answer to the cache worry in the last sweep's
  option 2. Comments split: one employer told staff to "set it and
  forget it" and stop worrying about tokens; others call it a way to
  move requests to cheap models opaquely. For Sekisho: Fusion is
  GitHub's own service; whether Copilot CLI offers it with a custom
  provider (Sekisho's delivery) wasn't checked. It supports D307
  (budgets on some models) and release 2's routing as things people
  want, with the main conversation kept on one model.
- **"Google AI Ultra plan in eligible coding agents"** (HN 50830140,
  2026-12-09, 95 points). A pilot to 2027-01-09: personal Ultra
  subscribers can sign in to Amp, fx, Hermes Agent, omp, OpenClaw,
  OpenCode and Pi with their Google account, for inference only.
  Personal @gmail.com accounts only; Workspace and business accounts are
  not eligible. For Sekisho: two of the eight tools gain one more way to
  reach a model around the gateway. As with Claude subscriptions, only
  enforced settings (release 2) or the network can stop it.

### Hosts and models

- **"OpenRouter has GPT-4 and GPT-3.5 endpoints but they go to GPT-4.1
  mini/4o"** (HN 50779738, 2026-12-06, 157 points). A researcher found
  hosts behind OpenRouter serving other models than named; comments say
  the host was Azure and OpenRouter dropped the offenders. Vectoral's
  honeypot report (HN 50787125, below) calls "model swapping" by a host
  that controls responses its most novel attack: changed tool calls
  reach developers' machines. For Sekisho: an admin's price is keyed by
  the requested model and wins whatever name the provider reports (9.3);
  agentgateway's catalog prices by the provider's reported name first
  (`project`), and it exports `gen_ai.response.model`. Nothing in
  Sekisho compares the two. Plan 6's audit could record the reported
  model beside the requested one and flag a different family. Obot
  records the requested model and the one its own routing chose
  (`TargetModel`, `ServedModel`), not the provider's report.
- **"Learnings from running an LLM honeypot network"** (HN 50787125,
  2026-12-06, 119 points; Vectoral, published 2026-12-05). Fourteen fake
  LiteLLM, Ollama and vLLM servers: 426,832 requests from 11,312
  addresses in four weeks, the first malicious one within five hours.
  Most probe model lists; others try Ollama's model routes on
  `/etc/shadow`, hunt `.env` files, or use free inference. For Sekisho:
  a self-hosted server behind Sekisho (D109, D117, `allow_private_network`)
  should not be on the internet, and should take a key even inside.
  `docs/providers-and-models.md` doesn't say so; worth a line.
- **Open-weight share and US bills.** Vercel says open-weight models went
  from 7% to 62% of its AI Gateway's tokens in 2026 (HN 50829819) and
  another post that they now dominate OpenRouter (HN 50862182): support
  for D109. Against that, "Dario Amodei wants to destroy open LLMs
  through the TRACE Act?" (HN 50852005, 2026-12-11, 2,039 points) and
  "Two House bills target open-weight AI with KYC checks and
  weight-release bans" (HN 50842509, 216 points): proposed US bills,
  aimed at downloads and releases of weights, not at hosted inference.
  Nothing for the design now; worth watching for hosts that serve US
  users.
- **"Open-weight models don't read PDFs. Their providers do,
  differently"** (HN 50810320, 6 points): the same model behaves
  differently by host. A known point (design 9.3's host presets); no
  change.

### Supply chain and breaches

- **HashiCorp**: "Security Update Regarding HashiCorp CI Systems"
  (HN 50807594, 2026-12-08, 802 points), then "HashiCorp has identified
  unauthorized access to HCP Terraform" (HN 50825254, 2026-12-09, 505
  points). Release signing keys were reported stolen (Aikido, linked in
  the thread); HCP Terraform was suspended. Comments: secrets in
  Terraform state and variables must be treated as exposed; the module
  registry has no lock file; one company reports the same attacker over
  Thanksgiving. For Sekisho: a hosted service holding customers'
  secrets is the shape Sekisho avoids by being self-hosted (provider
  keys sealed in the install's own PostgreSQL, D147). For our own
  release pipeline when CI is written (deferred): signing keys outside
  CI, short-lived publish credentials, as the last sweep's LiteLLM item
  said. Plan 8's Helm chart and images will need a signing story.
- **"Pipedream confirms compromised API keys"** (HN 50771612,
  2026-12-05, 6 points): no detail on the page. Another integration
  platform holding many customers' keys.

### Instructions files

- **"Markdown Is Not a Firewall: four coding agents, one rules file,
  four boundaries"** (HN 50774076, 2026-12-05, 8 points; arXiv
  2611.27112). Claude Code, Codex CLI, Gemini CLI and OpenCode with
  DeepSeek, permission prompts off, one 278-word rules file. Crossings
  were rare (5 in 90 gated steps, all OpenCode with DeepSeek) and a gate
  in front of the service blocked them all; without the gate the same
  requests got through in 7 of 45 runs. With the file, Codex CLI's
  hidden-test score fell from 99.0% to 67.7%, and it reported success
  in 11 of 36 steps with under half the tests passing. "A file tells an
  agent what you want. A gate decides what it gets." For Sekisho: backs
  keeping controls at the gateway (D304's reasoning). And a caution for
  the instructions Sekisho delivers (D220): they can cost a tool's task
  quality, so short is better, and admins should see that they are
  advice, not controls.
- "Opus 5.5 quietly changed business instructions in 42.8% of
  enterprise prompts" (HN 50788570, 317 points; arXiv 2612.03914):
  disputed in the comments (paraphrased "verbatim" transcripts). Nothing
  for Sekisho.

### Gateways and the market

- **Portkey's free developer plans were cut off without warning**
  after Palo Alto Networks bought it (HN 50792252, 2026-12-07, 4
  points), and **Helicone, in maintenance mode since Mintlify bought
  it, was acquired by Experiential Labs** (HN 50763428, 4 points). The
  last sweep noted Portkey's open-source project stopping. Small, but
  the pattern (gateways bought and wound down) is an argument for
  Sekisho's Apache-2.0 licence and self-hosting.
- **a2a-gateway** (HN 50781207, 2026-12-06, 13 points): a small Rust
  A2A v1.0 gateway with a stateless MCP discovery facade
  (`server/discover`, `tools/list`) over A2A skills, per-tenant rate
  limits and bearer auth. A hobby project; Sekisho's plan 5 already
  exposes agents as MCP tools (D316).
- New coding agents: **Mistral Vibe** (HN 50774578, 489 points),
  **Crush v1.0** (Charm, HN 50856699, 253 points) and pi_agent_rust (HN
  50847102). Comments point to ACP (Agent Client Protocol) servers
  behind IDEs, and one asks for extensions to Pi to be reviewed and
  approved before use in a company, which Sekisho's catalog does for
  skills and plugins. Candidates for release 2's "more coding-tool
  adapters", nothing more.

### Harness engineering

- "Harness engineering for coding agents: 9 patterns" (deepsense.ai,
  HN 50805448, 50 points: agents asked to record problems recorded
  none), "Unhobbling agent harnesses" (HN 50811815) and "Agents that run
  code need containment in addition to guardrails" (HN 50836540).
  Context for `spike-harness-evals.md`, which the user put off on
  2026-11-30.

## 6. To check, small

- Whether aws-lc-rs still needs CMake for a non-FIPS build (D178's
  reason for `ring`).
- Whether agentgateway honours a backend's `keyExchangeGroups` order,
  so `X25519_MLKEM768` first is what a provider gets.
- How Gemini's usage reports cache writes from 2027-01-12, and whether
  agentgateway's catalog's Gemini 4 input prices are still introductory.
- Whether claude.ai connectors (and skills synced from claude.ai) load
  in a Claude Code session that uses Sekisho's gateway token: they would
  bypass Sekisho's catalog.
- Whether Copilot CLI offers Copilot Fusion with a custom provider.

## 7. For the user

1. **Token signing after the elliptic curve news (section 2).** Keep
   Ed25519 and wait for disclosure; or make the signing algorithm a
   setting now with ES384 as the default (no new crate; the 30-day
   rotation carries the change; agents verifying caller tokens need
   ES384), in plan 8 or sooner; and ML-DSA later, when JOSE and a Rust
   crate have it. Also: render provider backends with the hybrid
   `X25519_MLKEM768` key exchange first, and revisit D178's `ring`.
   Recommended: ES384 as a setting and the provider TLS change.
   **Answered (the user, 2026-12-12): move to ES384, planned as plan
   5b's first task (D327).** We made it one algorithm, not a setting,
   with each key recording its algorithm (our call). The TLS key
   exchange and D178's `ring` are still open.
   **TLS answered too (the user, 2026-12-12): hybrid first for providers
   (D331),** in plan 5b's first task; we extended it to remote MCP
   servers and A2A agents. Sekisho's own fetches keep `ring` for now
   (D178 not revisited).
   **Revised the same day (the user): use the fork.** Upstream `main`
   already puts the hybrid first (#4670, `bb98295b`, 2026-12-02, not
   released); the fork cherry-picks it instead of rendering
   `keyExchangeGroups` on every backend.
2. **Text aimed at agents in tool results (section 3).** Add to release
   3's guardrails a check of MCP tool results for hidden or
   agent-addressed text (block, redact or log), beside D305's redaction,
   or leave release 3's scope as it is?
   **Answered (the user, 2026-12-12): add it to release 3 (D329).** Our
   calls: hidden content removed and logged by default, text addressed to
   agents logged by default, each settable per environment; findings
   recorded without the text.
3. **Gemini 4 cache prices (section 4).** Change Sekisho's fill-in cache
   ratios for Gemini 4 (read 0.05, write 1.25 from 2027-01-12) and check
   how writes are reported before that date, now as a small fix, or in
   plan 6 with D285's price rules?
   **Answered (the user, 2026-12-12): in plan 6 (D328).** Our calls:
   model IDs starting with `gemini-4`; older Gemini models unchanged;
   opted-out projects set the write price by hand.
4. **What tools send around the gateway (section 5, spend).** Should
   release 2's enforced settings also cover a tool's own outbound
   traffic (telemetry, error reports, feedback, account connectors and
   skill sync, personal subscription sign-ins such as Google's Ultra
   pilot in OpenCode and Pi), or only what section 13 lists today?
   **Answered (the user, 2026-12-12): cover it in release 2 (D330).**
   Our calls: sign-ins, account connectors and synced skills around the
   gateway off by default; vendor telemetry, error and feedback reports
   off by default, OpenTelemetry pointable at Sekisho; each allowable per
   environment; auto-update left to the tool.
