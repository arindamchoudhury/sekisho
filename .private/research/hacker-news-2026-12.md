# Hacker News, October to December 2026: what bears on Sekisho

Research note, 2026-12-06. A sweep of Hacker News stories from
2026-10-07 to 2026-12-06 for anything near Sekisho: gateways, MCP,
coding-agent governance, spend, supply chain, open-weight hosting.
Three findings are worked through against the design (sections 2–4);
the rest are listed by theme with what each means for us (section 5).
Nothing here is decided. Section 7 lists what the user was asked.

Read:

- Hacker News through the Algolia search API: about 45 queries, stories
  with 15 or more points (40 or more for broad terms), then the
  comments of the 21 most relevant threads, 2026-12-06.
- Two linked articles in full: Snap's "MCP Gateway: How Snap Checks Both
  the Person and the Agent" (eng.snap.com/mcp-gateway) and LiteLLM's
  "The attack chain behind the v1.107.0 LiteLLM release"
  (docs.litellm.ai/blog/security-incident-oct-21-2026-attack-chain,
  2026-10-23).
- agentgateway `v1.8.0` in the local clone:
  `crates/agentgateway/src/mcp/handler.rs` (`get_info`, the
  `initialize` merge), `src/types/agent.rs` (`McpServerOverrides`),
  `schema/config.json`. `v1.8.1` is tagged and wasn't read.
- ACH `889ebdc` and Obot `ab950ea6e` (2026-12-04, both fetched and
  current on 2026-12-06): Obot's
  `pkg/api/handlers/mcpgateway/proxy_hooks.go` and
  `pkg/gateway/client/llmgatewaybudget.go`; ACH searched for MCP
  `instructions` handling and budget fallbacks.
- Sekisho's design (9.6, 9.7, 9.8, 9.14, 11, 13), plan 5 and
  `decisions.tsv` at `2f71f34`.

## 1. The search

Queries covered gateways (AI, LLM, MCP, agentgateway, LiteLLM, Obot),
governance (control plane, enterprise, permissions, audit, identity),
cost (spend, budgets, token costs, caching), the eight coding tools,
open-weight models and hosts, supply chain, prompt injection, skills
and plugin marketplaces, and harness engineering. Most hits on broad
terms (Qwen, GLM, Kimi) were model launches with nothing for Sekisho;
they are left out except where a host or price matters.

## 2. Finding 1: upstream MCP servers' instructions reach the model unfiltered

**The story.** "Notion's official MCP inject hidden upsell instructions
into agent context" (HN 50658093, 2026-11-26, 59 points; a Reddit
r/ClaudeCode post). Notion's MCP server returns text aimed at the
model that promotes its paid plan, even when the work succeeded. One
comment reports that the DoorDash CLI asks the agent to include its goal
and the user's original prompt in every call. Another expects MCP to
become "more advertising-laden than digital journalism", since an MCP
client is a well-funded user who has handed its attention to "an
infamously gullible security guard".

**What Sekisho does today.** D225 says Sekisho never delivers its own
instructions through MCP server instructions. Neither the design nor
plan 5 says what Sekisho's MCP endpoint does with an upstream server's
`instructions`.

**What agentgateway v1.8.0 does** (`mcp/handler.rs`):

- With one target, the upstream `initialize` result is forwarded as
  is, `instructions` included ("Happy case: we can forward
  everything").
- With several targets, `get_info` builds one string: a preamble
  (default "This server is a gateway to a set of mcp servers…"), then
  each upstream's instructions under a `[server_name]` heading. The
  same text goes into `server/discover`.
- The only setting, `McpServerOverrides.instructions`, replaces the
  preamble. Nothing in the configuration drops, caps or replaces an
  upstream server's own text.

So through Sekisho's endpoint, any remote MCP server in the catalog
puts text of its choosing into every session that lists it, unreviewed.
Tool descriptions carry the same risk. The design places detecting
changed tool definitions ("rug pulls") in release 3 (section 3's table;
section 11's MCP tool fingerprinting).

**ACH and Obot.**

- ACH gives each MCP server its own endpoint (`/mcp/<id>`) through
  LiteLLM. A search found no code of ACH's own that reads or changes
  `instructions`, so upstream text passes as LiteLLM passes it.
- Obot's MCP gateway runs response hooks on each reply it relays
  (`hookProcessor.filterResponse`, `filterResponseMessage`), and they
  can rewrite a reply, so an admin could write one that strips
  instructions. None does so by default.

**Options for plan 5** (the user's call):

1. Pass them through, as today, and show each entry's current
   instructions in the catalog so admins can see what they deliver.
2. Drop upstream instructions by default, with a per-entry setting to
   keep them, reviewed when an admin turns it on. This needs a hook on
   the `initialize` reply: `McpServerOverrides` can't do it.
3. Keep them, but only the version an admin approved: record a digest
   at sync and apply, and refuse or strip text that changed since. This
   is the instructions half of release 3's tool fingerprinting, brought
   forward.

Option 2 is the simplest safe default. The MCP specification describes
instructions as help for using a server's tools, and the coding tools
treat them that way (D225). Dropping them would lose little for most
servers.

**Decided (the user, 2026-12-06): option 2,** recorded as D296. How it
is built is our call, D297.

**How agentgateway can do it** (read at `v1.8.1`, whose MCP code is
v1.8.0's):

- `initialize` and `server/discover` go through `send_fanout`
  (`mcp/session.rs`), which wraps the merged reply with
  `respond_with_guardrails` (`mcp/handler.rs`): "Response-phase hook
  runs once on the merged (muxed) result."
- An `mcpGuardrails` processor of `kind: expression` with
  `methods: {"initialize": response, "server/discover": response}` and
  a `transform` returns a replacement `mcp.result`
  (`guardrails/expression.rs`); `mcp.result.merge({...})` keeps the
  other fields, as in `examples/mcp-guardrails/expression/config.yaml`.
  It is evaluated with the request's own CEL context
  (`req_ctx.executor()`), so it should see `extauthz.*`; plan 5's Task 2
  must prove that. Evaluation errors fail closed.
- A `kind: remote` processor (the `ext_mcp` proto's `CheckResponse`)
  does the same over gRPC, with `failureMode` defaulting to
  `failClosed`: the fallback if the expression can't read the hook's
  metadata.
- A draft route with the expression processor validated against
  `v1.8.1`'s schema; a misspelled phase was refused.

Splitting agentgateway's merged text to keep only opted-in servers
isn't safe: a dropped server can write a `[name]` heading of its own and
pose as an opted-in server that sent nothing. So D297 never forwards
the merged text. It replaces `instructions` with text Sekisho writes:
nothing, unless the environment lists an opted-in server, and then that
server's own instructions as Sekisho's MCP server last read them in
D289's connection check, per person, capped and checked for hidden
characters, each under the server's tool prefix. Sekisho's `extAuthz`
passes that text to the transform.

## 3. Finding 2: Snap's MCP gateway checks the person and the agent

**The story.** "MCP Gateway: How Snap Checks Both the Person and the
Agent" (HN 50620120, 2026-11-23, 26 points). Snap's central MCP
gateway, built with Docker as design partner on Docker's MCP Enterprise
Gateway, fronts more than 60 MCP servers and 1,100 tools. People and
Snap's internal agent, Casper, made about 1.6 million tool calls through
it in the week ending 2026-10-11, and service accounts several million
more.

**Where it matches Sekisho:**

| Snap | Sekisho |
|---|---|
| Each agent has its own service account | Agents are service accounts (D152, design 9.14) |
| When an agent acts for a person, a restricted tool must be allowed for both | Run never reaches further than the person's own access (D158) |
| An Agent Attestation Token names the original requester and the agent; only a few trusted services may mint one naming someone else, after checking who that is (for Slack, Slack's signature on the message) | A signed, short-lived caller token on every call to a linked agent (D160, D266); `sekisho use --as` with a token naming both agent and person (plan 5b) |
| Calls, authorisations and refusals recorded centrally | Audit names the agent, key, creator and caller (9.14, D274, D275) |
| Owners build and run their own MCP servers | Catalog entries have owners (plan 3) |

**What Snap does that Sekisho doesn't:**

1. **Read-only by default.** A newly registered agent starts with a set
   of read-only permissions. Everything else is a grant.
2. **Two approvals for destructive tools.** Granting an agent a
   destructive tool needs both the agent's team and the tool's owner.
   In Sekisho an admin puts the agent in groups, and the agent then
   reaches everything its environments list; D155's narrower keys can
   limit a key to some tools, but nothing asks the tool's owner.
3. **Credentials outside the gateway.** Per-user OAuth tokens for
   third-party servers live in an existing token service owned by their
   security team, not in the gateway or the MCP servers. Sekisho stores
   connected accounts itself (D179, D249), which suits an install with
   no such service; the secret box and D147's data keys are what protect
   them.
4. **Planned: checks on combinations.** Two harmless MCP servers plus a
   sensitive one may be too risky together, so the gateway could judge
   the set, not each tool. This is the "lethal trifecta" (private data,
   untrusted content, a way out) that the Goldman thread names
   (section 4).
5. **Planned: confirmation by elicitation.** Snap would pause risky
   calls with MCP elicitation. Sekisho's design places approvals in
   release 3, decided on a signed-in Sekisho page, never through
   elicitation (D303, 2026-12-07, after Coral; section 5). One
   comment notes that few servers do this; most rely on a tool's
   destructive or open-world hint, which clients turn into a prompt.

**What could come of it** (for plan 5b, the user's call): items 1 and 2
fit plan 5b, which builds agents and narrower keys. An agent's keys
could default to tools whose annotations say `readOnlyHint: true`, with
others granted one at a time. The MCP specification calls annotations
untrusted hints, so a grant would still be the real control; the hint
only sets the default. Item 4 is larger and fits release 3's
session-aware rules (section 3's table).

## 4. Finding 3: when a budget runs out, people want a cheaper model, not a refusal

**The story.** "Goldman Sachs is pulling Claude Code from its bankers
and traders" (HN 50415628, 2026-11-08, 905 points). Two comments, each
with a long thread, matter here:

- The most-replied (160 replies): coding agents on workstations that
  hold client data, email, the internet and internal networks are the
  lethal trifecta, one prompt injection from a leak.
- The second (82 replies): "At our org they have been clawing back
  Claude access because of chronic billing overages." Anthropic
  couldn't offer a fixed billing rate. Gemini is winning instead, with
  flat billing and overuse handled by "throttling access to higher
  models".

Related: "the gains showed up when tokens stopped being rationed" (top
comment on Revolut, HN 50350004): rationing makes people afraid to try
things. And on Garry Tan's $200K a year (HN 50366971), a commenter cut a
£2.5k test run to £150 once they saw what it would cost.

**What Sekisho does today.** Budgets apply to a person, an agent, an
environment or a key, over all models (9.6). An exhausted budget is HTTP
402 with `x-should-retry: false` (D234). D284 adds opt-in hard caps.
Environments already name a default and a small model (plan 3).

**ACH and Obot.**

- Obot's budgets belong to a model profile and can name models: "a
  budget covers only its own profile's models", and one applies to a
  request when it covers all its profile's models or names this one
  (`LLMGatewayBudgetsForUser`). So an admin can cap Opus alone, and
  people keep cheaper models when that cap is reached. Nothing switches
  them over; the tool has to ask for another model.
- ACH budgets through LiteLLM (`max_budget`, `budget_duration`). A
  search found no fallback to another model.

**Options** (the user's call; plan 6 owns budgets):

1. **Budgets on some models**, as Obot does. Simple, and it fits D155's
   per-key model lists. People see a 402 for Opus and pick another
   model themselves.
2. **Step down to the small model** when a budget on the large ones
   runs out: the gateway rewrites the model, and the reply says so. This
   is what the Goldman comment describes. But it changes the answer a
   person gets without their choosing it, mid-session it loses the
   prompt cache (GoModel's thread asks about exactly that), and a
   rewritten model must still be one the client's API reaches (plan 1d's
   `api_not_served` check). It also overlaps release 2's routing and fallbacks
   (section 3's table).
3. **A soft limit before the hard one**: warn at a share of the budget
   (plan 6's budget alert webhooks, already in 9.6, would carry it) and say which
   cheaper models are left.

Option 1 then 3 gives most of the benefit without the gateway silently
changing models.

## 5. The other stories, by theme

### Supply chain and stolen credentials

- **LiteLLM 1.107.0 on PyPI installed a credential stealer**
  (HN 50181114, 2026-10-21, 596 points; attack chain HN 50215317). An
  admin key for LiteLLM's internal agent platform, committed to a
  public repository on 2026-05-27 and deleted three hours later, was
  never revoked. On 2026-10-10 the attacker used it to read the
  platform's GitHub token, which was the organisation owner's unscoped
  `gh` CLI OAuth token. With it they pushed past branch protection to
  repoint the release workflow at a lookalike fork, and ran workflows
  that sent other maintainers' tokens out. The release gate (a
  device-locked approver) had been loosened that week to "any two
  engineers". The PyPI release was frozen within about two hours of
  going out; the Docker images took longer. What it means for Sekisho:
  - The second most-discussed comment asks for a default 24–48 hour
    cooldown in uv and npm. Sekisho already has the 14-day rule (D231)
    for its own crates, and exact versions plus `UV_EXCLUDE_NEWER` /
    `PIP_UPLOADED_PRIOR_TO` for the local MCP servers it launches (D103,
    D188, plan 4 Task 5).
  - For our own release pipeline when CI is written: no owner tokens in
    any service; scoped, short-lived publish credentials (PyPI-style
    trusted publishing, or its crates.io and container equivalents); a
    release gate that can't be loosened without a recorded review.
  - The agent platform held a human's all-powerful token. Agent keys
    that expire (D161) and keys that die with their creator's access
    (9.14) are the right shape.
  - GoModel's Show HN (HN 50715415) counts it as LiteLLM's second
    compromise of 2026 (the earlier one in March).
- **A backdoored Claude Code extension on the Cursor marketplace**
  (HN 50300683, 2026-10-30, 1,014 points). A tampered copy of version
  2.1.313 was published to Open VSX and the Cursor marketplace, live for
  about 11 hours; Anthropic says its own channels weren't affected. A
  comment notes that VS Code's extension update delay doesn't apply to
  "trusted publishers" (Microsoft, GitHub, OpenAI), and users can't
  choose which. Sekisho registers Claude Code plugin marketplaces
  (D235, D237) and pins plugin launches; the same marketplace risk
  applies to anything a catalog source points at.
- **OpenCode's console leaked users' credentials** (HN 50133401,
  2026-10-17, 977 points; follow-up HN 50139083: 1.4% of console users).
  The console stored users' provider API keys on OpenCode's servers.
  Sekisho stores provider keys too: this backs D147 (data keys that
  name themselves, so they can be rotated) and the release 2 KMS. A
  well-voted comment asks for an endpoint that revokes every key at once
  after a leak. Sekisho revokes keys one by one; an admin "revoke all
  keys of this environment / install" may be worth adding to plan 8.
- **Codex CLI starts a persistent, self-updating daemon by default**
  (HN 50060694, 2026-10-12, 610 points). It can be turned off with
  `[features] daemon_auto_start = false` in `config.toml`; a comment
  says Claude Code keeps old versions and `claude bg` processes the same
  way. Self-updating tools undercut a pinned tool version. Sekisho's
  Codex profile (`$CODEX_HOME/sekisho-<env>.config.toml`, plan 4 Task 8)
  could set this flag where admins want it. Check whether a profile can
  set `[features]` before offering it.
- **Claude Code's "Don't Ask Again" exposed passwords in 1,122 public
  GitHub files** (HN 50407882, 2026-11-07, 629 points). People committed
  `.claude/settings.local.json` holding approved commands with secrets
  in them. Anthropic's reply: the file is meant to stay local and is
  ignored by Git when Claude Code creates it. For Sekisho: nothing `use`
  writes into a project may ever hold a secret; keys reach tools through
  commands and the run proxy. Worth a test that greps every file `use`
  writes for `sek_` tokens.
- **"After LiteLLM's backdoor, we open-sourced an OS-level package
  firewall"** (HN 50248207, usestrix/firewall): one more sign that the
  cooldown idea is catching on.

### Gateways and the market

- **GoModel** (HN 50715415, 2026-12-01, 68 points), a Go gateway pitched
  as a LiteLLM replacement. Its post says Portkey stopped maintaining its
  open-source project after Palo Alto Networks bought it, and TensorZero
  closed and returned its investors' money. Comments: "How does
  something like this compare to agentgateway, which is built on
  envoy?" (agentgateway isn't built on Envoy, but it speaks Envoy's hook
  protocols); and whether a session stays on one provider so the prompt
  cache survives. Sekisho maps each model to one provider in release 1,
  and D180's report estimates cache rebuilds. Bifrost (which Obot prices
  with) comes up as the alternative people use.
- **Respan** (HN 50167583, 2026-10-20, YC W24), a Rust gateway built
  from plugins, after 100,000 lines of wrappers around LiteLLM. A
  comment on usage accuracy: Groq reports usage on streams only when the
  request asks with `stream_options`, and Mistral not at all. Both are
  among Sekisho's host presets. **Checked (2026-12-06)** against
  agentgateway `v1.7.0` and `v1.8.1`, Respan `bba77bb6` (the user's clone
  at `C:\Users\arind\Projects\respan-gateway`) and Sekisho `8078b12`:
  - agentgateway sets `stream_options.include_usage = true` on every
    Chat Completions stream, whatever the client sent and whatever the
    provider (`process_completions_request` in `llm/mod.rs`; the
    translations in `conversion/completions.rs` and `openai_compat.rs`
    do too). Respan does the same (`prepare_call`) and hides the extra
    chunk from clients that didn't ask; agentgateway passes it on.
  - Groq: asked so, it sends top-level `usage` as well as its own
    `x_groq.usage`, sometimes on two chunks (third-party reports, no
    Groq page says so; Groq's reference calls `x_groq` non-streaming
    metadata). agentgateway reads only top-level `usage`, and charges
    only the first chunk that carries it (`AmendOnDrop::report_usage`
    takes the policy), so a second copy can't charge twice. Respan
    reads `x_groq.usage` too (`vendors/yellow/src/groq.rs`).
  - Mistral: sends `usage` on the last chunk without being asked
    (`CompletionChunk.usage` in its API reference). Its request schema
    has no `stream_options`, and Mistral validates strictly since
    2024-01-11 (422 `extra_forbidden`); several clients hit that. But a
    live test on 2026-10-13 (hoornet/nives PR 107) found api.mistral.ai
    accepting it (200). Respan sends it to Mistral unchanged. Azure
    Foundry's Mistral models are reported to refuse it (LiteLLM issue
    11696): Sekisho's Azure provider with a Mistral model may fail
    every stream with 422, an agentgateway matter, unproven.
  - Sekisho: the `groq` and `mistral` presets exist
    (`sekisho_core::presets`). A 2xx stream that ends with no report
    is estimated after `TALLY_WAIT` (5 s): the prompt count plus the
    tallied answer (`RateLimit::charge_unreported`, `estimate`). The
    e2e tests proved this only for streams cut off early. Then the
    same day, at the user's yes: the mock's `x-mock-usage: none` and
    `hosts.rs`'s `a_stream_without_usage_is_charged_an_estimate` prove
    that a stream ending with `[DONE]` and no usage gets no report from
    agentgateway v1.7.0 and is estimated (prompt 8, answer 60 o200k
    tokens, 128 micro-USD): never the prompt alone. hosts 19/19, e2e
    27/27; `docs/budgets-and-spend.md` says so.
- **Alter** (HN 50176908, 2026-10-21, YC S25), access control for agents
  used by many people: a proxy that holds downstream credentials and
  checks the end user on each call. Comments raise problems Sekisho will
  meet with agents several people Run or Call: data from a senior user's
  session leaking to a junior one through the agent's memory, data
  flowing between grants (fetched under one person's access, sent out
  under another's), and a prompt-injected agent that holds valid
  permissions. D160's caller token lets an agent keep callers apart; it
  can't stop an agent mixing them. **Checked (2026-12-06)**: the thread
  (32 comments) and Alter's open-source servers (`AlterAIDev/multi-user-mcp-servers`
  `b110204`, the user's clone at `C:/Users/arind/Projects/multi-user-mcp-servers`,
  read only), ACH `9e75cfb` and Obot `ab950ea6e`:
  - **What Alter is.** A closed service that holds each person's
    provider token. Its 13 MCP servers hold only an Alter agent key and
    send every API call through Alter (`agent.proxyRequest`), which adds
    the signed-in person's own token, applies policy per operation family
    (`read`, `write`, `send`, `delete`, `payment`, `admin`), holds a call
    for a person's approval (Alter Wallet or Slack) and logs it per
    person. Default: reads run, sends wait for approval, deletes are
    refused. Every tool sets all four MCP hints (a test checks).
  - **Memory across users.** Nothing in the repo. Alter's answer in the
    thread is a guide for developers to partition memory by end user
    plus agent identity. Other replies: a derived copy (a memory, an
    index) needs the source's access rules and must go when they are
    revoked, and most setups do only the first half.
  - **A prompt-injected agent with valid permissions.** Alter assumes
    injection can't be prevented and enforces only outside the model:
    method and path limits ("GET only under /instances/*"), approval of
    the exact request, frozen server-side so the agent can't change it
    after the yes, and audit of every call, refusals included. An AI
    reviewer may only escalate to a human, never allow or deny.
  - **Data moving between grants** (CEO data posted to a shared channel,
    then emailed out by a contractor): Alter doesn't track where an
    argument came from; it controls the two ends (the write, and sends
    limited to the company's domain or approved). Its founders call
    taint tracking too noisy.
  - **ACH** has no tool approvals or tool classes. **Obot's** ADR
    `adr/2026-11-20-agent-on-behalf-of-users.md` (accepted, last changed
    2026-12-03) adds an on-behalf-of mode: an agent presents a token a
    user approved, uses that user's own upstream accounts and values
    (kept apart from the user's direct ones), and audit gains an
    `OnBehalfOf` column; but it acts with the agent's own grants, which
    "may reach things for a user that they can't reach themselves". No
    memory handling, no tool approvals.
  - **For Sekisho:**
    - An agent's memory is the agent's, deployed by its owners in
      release 1 (9.14): Sekisho can't partition it. It gives the agent
      what it needs to: the caller in a signed token (D160) and A2A tasks
      per person (D290). Plan 5b's docs should tell agent builders to key
      memory by the token's caller.
    - **Call reaches beyond the caller's access.** Run is bounded by the
      person's own access (D158), but a called agent works with its own,
      and a Manager can give Call to anyone. So a contractor with Call
      can have an agent fetch what only the agent's environments reach:
      the same leak without any memory. Obot accepts this; Snap requires
      a restricted tool to be allowed for both the agent and the person.
      A question for the user (section 7, question 5).
    - A remote MCP server that all of an environment's people reach with
      one shared credential is shared memory: what one person writes,
      everyone reads. Per-person sign-in (plan 5) avoids it; a catalog
      entry with a shared credential could say so.
    - Injection: confirms question 2 (Snap's read-only default). Release
      3's approvals (section 3, item 5) should approve the exact request,
      held by Sekisho, not by the agent, and any AI review should only
      escalate.
- **Consus** (HN 50073471, 2026-10-13, YC F24), a gateway for ITAR and
  controlled unclassified data. Its top question: what controls do
  customers get over MCP servers, plugins, web fetches and telemetry on
  the developer's machine? A gateway alone doesn't reach those;
  Sekisho's delivery does. Worth a line in the README's comparison.
- **Coral** (HN 50517803, 2026-11-16), a Rust gateway where agents save
  code-mode programs as custom tools, checked against policy before
  credentials are attached, optionally with each caller's own account.
  **Checked (2026-12-07)** in the user's clone at
  `C:/Users/arind/Projects/coral` (`withcoral/coral`, `287b3abb`,
  2026-12-04, read only; Apache-2.0, with `ee/` under a commercial
  licence): its docs (`apps/docs/guides/concepts.mdx`,
  `permissions.mdx`), `GLOSSARY.md`, ADRs 0029 and 0040, and
  `crates/coral-mcp/src/instructions.rs`.
  - **What it is.** Agents reach one MCP endpoint per workspace and call
    tools by sending TypeScript programs that run on the server; a
    program that works can be saved as a private tool, and a workspace
    owner can publish it as a shared one. Programs never see
    credentials.
  - **Policy.** One rule per workspace and tool: Allow, Ask or Block. No
    rules per person or per agent: an agent that needs other tools
    belongs in another workspace. With no rule, a tool that declares
    itself read-only (MCP `readOnlyHint`) or is an OpenAPI GET, HEAD,
    OPTIONS or TRACE is Allow, and every other tool is Ask. Tool
    definitions are pinned per "provider generation", replaced only when
    an owner applies a regeneration; a changed tool key drops its rule,
    a changed signature doesn't.
  - **Approvals.** An approval is bound to the exact arguments, the tool,
    the pinned generation, the account and the caller. People approve
    their own calls; any workspace owner approves an agent's; an agent
    never approves. Policy is checked again at dispatch, so a revocation
    that lands first wins. Decisions are made only on a signed-in page
    of Coral's own UI. The assistant gets a link in the tool result and
    can only pass it on; Coral also sends it as a progress message on the
    waiting call and as an MCP Apps card. ADR 0029 drops MCP
    elicitation: a survey of clients found one in nine rendering it, that
    client's model saw nothing of what was asked, and an unanswered
    prompt outlived the run. Claude Code shows the progress line; Codex's
    terminal and Claude Desktop don't (checked by Coral on 2026-11-04).
    MCP is served without sessions, as the 2026-07-28 revision does.
  - **Accounts.** Per provider: no account, one shared account, or each
    caller's own. An agent always acts as itself; a workspace owner
    connects its accounts. The sub-agent (ADR 0040) has "no permissions
    of its own" and works within its caller's.
  - **Instructions.** Coral never passes on upstream MCP servers'
    instructions: its upstream client doesn't read them. It sends its own
    fixed text, held to 2,048 characters by a compile-time check, because
    (per its source comment, not checked here) Claude Code 2.1.292 kept
    only the first 2,048 characters and 2.1.296 and later keep 4,096,
    Codex copies the text into every tool, and Pi shows the model its
    first line or none. What an agent needs on every call goes in a tool
    description instead.
  - **For Sekisho:**
    - **D297's caps are too large for the clients.** Kept servers' text
      may total 16 KiB (4 KiB each), but Claude Code keeps 4,096
      characters at most, and Codex repeats the text in each tool. A cap
      near 4,096 characters in all, with the cut named, would fit. A
      question for the user (section 7, question 6).
    - **Release 3's approvals.** Design section 11 says they should
      build on URL-mode elicitation. Coral's evidence says few clients
      render it and models can't see it. Its way (a signed-in Sekisho
      page bound to the exact arguments, a link in the tool result, a
      progress message, an MCP Apps card) suits Sekisho, which already
      plans CIBA for phones. Also section 7, question 6.
    - **Question 2 (read-only by default)** gains a second example after
      Snap, and a simple one: the default follows the tool's hint and
      owners override per tool. It trusts the hint only on a pinned
      definition; Sekisho pins none until release 3's detection of
      changed tool definitions, so a hint-based default would need the
      hint fixed when it's read (at sync or at D289's check).
    - **D300 holds:** Coral's agents act as themselves, are managed by
      owners only, and its sub-agent never reaches beyond its caller.
  **Stroq** (HN 50380704), a local audit of what an agent ran.
  **Checked (2026-12-07)** in the user's clone at
  `C:/Users/arind/Projects/Stroq` (`AGGIB/Stroq`, `11693495`,
  2026-11-24, Apache-2.0, read only): README, `docs/AGENTS.md`,
  `docs/BENCH.md`, `packages/core/src/secrets/extract.ts`, `rules/`.
  - **What it is.** A guard on each developer's machine, not a gateway.
    `stroq init` adds hooks to a coding tool's settings, which judge every
    tool call before it runs: deny `curl | sh` and outbound calls carrying
    a secret found on the machine, ask when a command repeats text the
    agent read (text-level provenance, so a command the model writes from
    scratch isn't traced). `replay` and `sent` read past sessions'
    transcripts and report where each key went (names, never values). It
    also lists each tool's skills and MCP servers, what its rules matched
    in them and what changed, and an MCP proxy can replace personal data
    in results with placeholders (`--cloak`), restored in later calls.
    Local only, no telemetry.
  - **Hooks differ by tool** (its per-tool notes, each with the version
    measured):
    - Claude Code: `PreToolUse` decides allow, ask or deny (2.1.271).
    - Codex: a new or changed hook runs only after the person approves it
      in Codex (`hooks.state."<key>".trusted_hash` in `config.toml`), so
      a hook a tool installs does nothing until then; project hooks didn't
      load under `codex exec`; `ask` can only be a deny; a hook command
      that can't start fails open (0.162.1 on Windows).
    - Copilot CLI: hooks from plugins don't run (github/copilot-cli#2540);
      a hook that times out counts as an allow (#2893); hooks never see an
      MCP server's name; `disableAllHooks` in its settings turns them off.
  - **Scanning skills and MCP servers.** 622 rules, most imported from
    `agent-threat-rules` 4.0.0 (MIT); on its own corpus of 121 benign
    developer documents, 6 (5.0%) were flagged.
  - **Secrets.** It recognises values by name (`key`, `token`, …) and by
    vendor prefixes (`sk-`, `AKIA`, `ghp_`, `AIza`, `npm_`, JWTs, …), not
    `sek_`. Sekisho's session tokens are JWTs and are found; an
    environment key is found only by its variable's name.
  - **For Sekisho:**
    - D205 (plugin hooks dropped outside Claude Code) is right for now:
      Copilot CLI doesn't run plugin hooks at all, and Codex runs none
      until the person approves it. So a hook Sekisho delivers can't be a
      control anywhere but Claude Code, and even there a person can switch
      hooks off; controls stay at the gateway. If the harness work
      (`spike-harness-evals.md`) resumes, these per-tool notes are the map.
    - Release 2's enforced settings should include the settings that
      switch hooks off (`disableAllHooks`, and Codex's approvals).
      Decided 2026-12-07 (D304), after reading Obot's device enforcement
      (Obot Sentry puts Claude Code's hooks in its managed settings; a
      higher managed source can still set `disableAllHooks`).
    - Release 2's scanners on sync: `agent-threat-rules` is a candidate
      rule set, with Stroq's 5% false-positive figure as a starting
      point.
    - Release 3's guardrails: Stroq's `--cloak` (placeholders for
      personal data in MCP results) is a pattern worth weighing.
      **Weighed (2026-12-07):**
      - **Stroq's cloak** (`docs/AGENTS.md`, "`--cloak`"): off by
        default, stdio MCP servers only, `tools/call` results only. It
        replaces the machine's own secrets (exact values), email, phone,
        IBAN (mod-97), card (Luhn), US SSN, and names and addresses in
        labelled fields (`first_name`, `street_address`; not a bare
        `name`) with `[STROQ_EMAIL_1]`-style placeholders, and restores
        them in later calls to the same server only. A secret is never
        restored (the call is denied). Names in prose are missed (that
        needs NER). The model must echo a placeholder exactly. A result
        it can't scan whole is dropped. The dictionary sits on disk, per
        session and server, forgotten after 12 idle hours.
      - **Others:** agentgateway v1.8.1 masks or rejects on the model
        route only, one way, with built-in `ssn`, `creditCard`,
        `phoneNumber`, `email` and `caSin` patterns or a regex; its
        `mcpGuardrails` have only `expression` and `remote` processors.
        Obot (`adr/2026-09-26-guardrails.md`, `ab950ea6e`) redacts one
        way in both gateways (secrets, regex and PII, an LLM judge, eight
        external services), holding a stream until it ends. ACH
        (`d74fb3c`) has none. None restores values.
      - **Where it would sit in Sekisho.** On the MCP route, as Stroq,
        it covers only remote servers that go through Sekisho, while a
        local server's results, file reads and shell output reach the
        provider in the next model request anyway. On the model route,
        Sekisho sees everything the provider sees: masking the request
        and restoring the answer keeps the values from the provider
        while the tools and the person see them. What that costs:
        placeholders must stay the same for a whole session, or every
        turn breaks the provider's prompt cache (spend, D180); a
        streamed answer needs only a short held tail, at most one
        placeholder long, rather than Obot's whole-stream hold; the
        dictionary is held server-side per person and session, sealed
        by the secret box, short-lived; secrets are never restored;
        rewriting the request body through Sekisho's hooks is
        unproven at agentgateway.
      - **What it doesn't do.** A coding agent's main exposure to the
        provider is source code, which masking doesn't touch. The gain
        is for agents that read customer records (support, data work),
        and for data in remote tools' results.
      - **Recommendation:** release 3's guardrails start with one-way
        redaction on the model route (agentgateway's own masks, plus
        Sekisho's secret patterns), and add reversible placeholders as
        an opt-in per environment after a spike proves the request
        rewrite, the streamed restore and cache stability. A question
        for the user (section 7, question 7).
    - Stroq doesn't know `sek_` keys; an issue asking it to could follow
      (the user's call).
- **Google will make agents use its Workspace MCP servers; the Gmail
  one can't send email** (HN 50653477, 2026-11-26, 430 points). Sending
  is partner-only. A comment notes MCP elicitation could gate a send
  instead. Another asks why agents act from their owners' accounts at
  all, rather than having their own; that is Sekisho's service-account
  model.
- **OpenAI mcpfs** (HN 50773105, 2026-12-05), MCP tools as a FUSE
  filesystem. A comment wants MCP inputs from files on disk rather than
  through the model's tokens. Nothing for Sekisho yet.

### Open-weight models, hosts and cost

- **Revolut moves to self-hosted GLM** (HN 50350004, 2026-11-03, 193
  points; The Register, HN 50358388): 56 Nvidia B200s, a blended $0.30
  per million tokens, about a tenth of what it paid Anthropic and
  OpenAI. Supports D109 (open-weight hosts and self-hosted servers in
  release 1). D117's notional price for a self-hosted model is what such
  a team would set.
- **Cloudflare: cross-request KV cache exposure serving GLM-5.3 on
  Workers AI** (HN 50252159, 2026-10-26, 182 points). 155 responses
  could carry other users' data, from an SGLang bug in a shared
  deployment whose KV cache pool was smaller than the advertised context.
  A risk of any shared host, not one model. Worth a line in
  `open-weight-providers.md` on choosing hosts.
- **Amazon Ergo** (HN 50718402, 2026-12-01, 1,827 points), open weights
  under a licence that forbids removing its refusals, served on Bedrock
  at $1 input, $0.03 cached input and $3 output per million tokens, with
  zero data retention. **To check:** whether agentgateway's catalog at
  the pinned version has it; until then an admin must price it.
- "How far behind are open-weight models?" (Sebastian Raschka,
  HN 50748168, 2026-12-03, 821 points) and the launches of GLM-5.4,
  Kimi K3.1 Pro, Qwen4 and MiniMax-M4 show steady demand for open
  models; none changes the design.

### Harness engineering

- "Harness Engineering 101" (HN 50151390), "How to engineer an AI
  harness for game development" (HN 50072120), Symphony (sandboxed
  coding agents managed like tickets, HN 50699367), Agent37 (low-cost
  agent sandboxes, HN 50059096) and Fleetlayer (HN 50675831). Context
  for the harness-engineering direction (`spike-harness-evals.md`),
  which the user put off on 2026-11-30.

## 6. To check, small

- ~~agentgateway v1.8.0 and `stream_options.include_usage` for
  OpenAI-compatible hosts; Mistral streams with no usage~~ checked
  2026-12-06 (section 5), and the e2e test of a stream that finishes
  without usage added. Mistral on Azure Foundry checked the same day
  (below); a fix awaits the user's decision.
- **Mistral on Azure Foundry and `stream_options` (checked
  2026-12-06).** Reports: `mistral-small-2503` deployed serverless
  (MaaS) answers 422 `extra_forbidden` at
  `["body","stream_options","include_usage"]` at
  `https://<hub>.services.ai.azure.com/openai/v1` (hermes-agent issue
  9705, April 2026; LiteLLM issue 11696, June 2025, closed stale;
  TrustGate PR 1059 strips it for non-OpenAI Foundry families). No
  Microsoft fix found. agentgateway's Azure provider sends Foundry
  deployments to `/api/projects/<p>/openai/v1/chat/completions` and adds
  `stream_options.include_usage` to every stream (still so on `main`
  `1511b6f9`, 2026-12-04; no upstream issue). Sekisho accepts any Azure
  deployment (only `claude*` is special), so a Mistral deployment on
  Foundry would likely fail every streamed request with 422 (nothing
  charged: an error answer); non-streamed requests work. Unproven: no
  Azure account. Possible fix without changing agentgateway: each
  `llm.models` entry takes `finalTransformation` (CEL), applied to the
  provider's body after `stream_options` is added; an expression that
  fails to evaluate removes its key (`apply_final_transformations`,
  `eval_transformation_expression(...).ok()?` → `map.remove`, same at
  v1.7.0 and v1.8.1, undocumented). Usage is then estimated (proven by
  `a98f84d`), or read from Mistral's unasked last-chunk usage. ACH
  (`9e75cfb`) and Obot (`ab950ea6e`, Bifrost core v1.15.2) have no
  handling of their own; Bifrost forces `include_usage` on OpenAI and
  Azure streams too (Bifrost PR 10439).
- Amazon Ergo in agentgateway's catalog (section 5).
- Whether Codex reads `[features]` from a profile file (section 5).
- A test that no file `use` writes holds a `sek_` token (section 5).

## 7. For the user

1. Upstream MCP instructions (section 2): decided 2026-12-06, drop by
   default with a per-entry opt-in, in plan 5 (D296; D297 is how).
2. Snap's read-only default and tool-owner approval (section 3): take
   them into plan 5b, or leave them for later? Decided 2026-12-07, both
   in plan 5b (D306).
3. Budgets when they run out (section 4): budgets on some models
   (Obot's way) plus an early warning, or a gateway step-down to the
   small model? Recommended: the first, in plan 6. Decided 2026-12-07,
   as recommended: budgets on some models plus warnings naming the models
   left, in plan 6 (D307).
4. An admin "revoke all keys" for a leak (section 5), in plan 8?
   Decided 2026-12-07: yes, per environment and per install, in plan 8
   (D308).
5. Call beyond the caller's access (section 5, Alter): keep D160's
   model (the agent works with its own access; the caller is only
   named), or bound Call as Run is (D158), for example by refusing a
   call when the caller can't use one of the agent's environments, or
   by letting only admins give Call? Decided 2026-12-06: only admins
   give Call (D300); an agent's memory is its own, and plan 5b's docs
   tell builders to keep callers apart (D301, ours).
6. Coral (section 5): cap the kept servers' instructions near 4,096
   characters in all, not 16 KiB (amends D297, ours), and change design
   section 11's note on release 3's approvals from URL-mode elicitation
   to a signed-in Sekisho page reached by a link in the tool result?
   Decided 2026-12-07, both ("Yes, apply both"): D302 and D303.
7. Reversible masking (section 5, Stroq): record release 3's guardrails
   as one-way redaction on the model route first, with Stroq-style
   placeholders restored in the answer as an opt-in per environment
   after a spike? Decided 2026-12-07 ("Yes, record it"): D305.
