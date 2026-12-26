# Sekisho architecture

> **Superseded (2026-11-08).** This describes the first idea for Sekisho: a thin
> compiler over agentgateway, Microsoft APM, an identity provider and optional
> tools. It was replaced by the approved
> [release 1 design](superpowers/specs/2026-11-08-sekisho-release-1-design.md):
> a Rust platform shaped like Obot, with ACH's features, built on agentgateway
> (since D310, a patched fork of it). That design changes, among other things, sign-in (Dex plus
> Sekisho's own OAuth server), delivery (built into Sekisho, not APM) and budgets
> (USD for people too). Kept as history; don't build from it.

Sekisho is a thin layer over existing tools. This document records which tool
does which job, what Sekisho must build itself, and the trade-offs of that
choice.

Tool facts below were checked on **2026-11-08** against each project's README,
latest release and (for agentgateway) its published config schema. Re-check
them before relying on them.

## Components

| Job | Tool | Licence | Checked version | Notes |
|---|---|---|---|---|
| Model gateway: routing, access, rate limits, budgets | [agentgateway](https://github.com/agentgateway/agentgateway) | Apache-2.0 | v1.7.0 | Rust, Linux Foundation project. LLM, MCP and A2A in one data plane. JWT and API-key auth, CEL access rules, token rate limits, OpenTelemetry, Kubernetes controller with Gateway API support |
| MCP gateway: one endpoint per environment, tool allow-lists | agentgateway | | | Multiplexes several MCP servers behind one route; `mcpAuthorization` rules filter tools by name and JWT claims |
| Install skills, plugins, MCP entries into agents | [Microsoft APM](https://github.com/microsoft/apm) | MIT | v0.35.0 | `apm.yml` manifest + `apm.lock` with content hashes. Targets include Claude Code, Codex, Gemini, Copilot, Cursor, OpenCode |
| Allowed package sources | APM `apm-policy.yml` | | | Allow/deny lists for sources and MCP transports; enterprise → org → repo, each level can only tighten |
| Sign-in | Your identity provider | | | Any OIDC provider that puts group membership in a token claim |
| Per-user consent and tokens for SaaS MCP servers | [Agentic Identity Broker](https://github.com/zalando-incubator/agentic-identity-broker) | MIT | v0.1.143 | Token vault and consent UI; agentgateway calls it through RFC 8693 token exchange (`backendAuth.oauthTokenExchange`). Optional, later phase |
| Rules on individual tool calls | [Cupcake](https://github.com/eqtylab/cupcake) | Apache-2.0 | v0.5.1 | OPA/Rego policies run from agent hooks (Claude Code, Cursor, OpenCode). No release since 2025-12; treat as optional |
| Traces and cost | OpenTelemetry → Langfuse or Grafana | | | agentgateway emits OpenTelemetry metrics, logs and traces |

### Alternatives considered

- **Bifrost** (Go, Apache-2.0): a stronger pure LLM gateway with budgets nested
  by team and customer, but its MCP gateway, SSO and clustering are paid
  Enterprise features. Swap it in for the model route if those are not needed.
- **IBM ContextForge** (Python, Apache-2.0, v1.1.0): MCP gateway and registry
  with an admin UI. Useful if you want a browsable MCP catalog in front of
  agentgateway.
- **LiteLLM**: what ACH uses. Not chosen, because it is a Python proxy with a
  large dependency surface, and its PyPI releases were compromised twice in
  2026 (1.82.7/1.82.8 in March, 1.107.0 in October; the October incident also
  hit its Docker/GHCR images for about 2.5 hours).

## What Sekisho builds

1. **The environment format and compiler** (`sekisho compile`). One YAML file
   per environment compiles into an APM package and agentgateway routes. This
   is the core of Sekisho and has no off-the-shelf replacement. See
   [environment-spec.md](environment-spec.md).
2. **The CLI** (`sekisho login`, `sekisho token`, `sekisho use <env>`). Signs the
   developer in with the identity provider's device flow, caches the token,
   prints a fresh one on demand (Claude Code calls it as its `apiKeyHelper`),
   and points each agent's model base URL at the environment's gateway route.
3. **A CI check** that runs `sekisho compile` and `apm audit --ci` on every pull
   request to the environments repo, so a merge is the deploy.

Possibly later:

- A job that copies identity-provider groups into gateway teams, if group claims
  in tokens turn out to be insufficient.
- Self-service CI keys (create, suspend, revoke) on top of agentgateway's
  API-key support.
- A status view that shows, per environment, whether its compiled config is
  live and healthy (ACH's `Available=True`).

## Known gaps

- **Dollar budgets only apply to API keys.** agentgateway attaches `budgets`
  (USD or tokens, rolling window, Block or Audit) to API keys. Signed-in people
  get **token rate limits** keyed on a CEL expression instead. So "$250 a month
  for this team" works for CI keys, but for people it becomes a token allowance.
- **Local rate limits are per gateway replica.** The schema states that
  `localRateLimit` buckets are local to one proxy instance. With several
  replicas, a limit applies per replica; shared limits need `remoteRateLimit`
  and a rate-limit service.
- **APM does not manage agent settings** such as default model or approval mode.
  The Sekisho CLI sets only the model base URL and credential helper. Anything
  more needs MDM or managed settings.
- **No single console.** Admins use agentgateway's UI, Git and the
  observability stack; developers use the CLI.

## How this compares with ACH

| ACH part | Sekisho equivalent |
|---|---|
| `Environment` custom resource | `environments/<name>.yaml` in Git |
| Plugin, Skill, Prompt, marketplace resources + content service | APM packages and marketplaces |
| `ach-cli env hydrate` | `apm install` + `sekisho use` |
| Forwarder (`/v1`, `/mcp/<n>`, `/a2a/<n>`) + LiteLLM | agentgateway routes per environment |
| Budgets per user, Environment and key | Token limits per user and environment; USD budgets per CI key |
| Dex OAuth server, `pk_`/`ek_` keys | Your identity provider's tokens; agentgateway API keys for CI |
| `KeyGrant` pod-token exchange | agentgateway validates Kubernetes ServiceAccount tokens as JWTs, plus an access rule per environment |
| BackendIdentityPolicy (identity token per MCP backend) | Agentic Identity Broker through token exchange |
| Enterprise observability | OpenTelemetry from agentgateway |

**Better than ACH:** no LiteLLM; each part has a larger community than ACH's
single maintainer; each part can be replaced on its own; the whole core path is
MIT or Apache-2.0.

**Worse than ACH:** several systems to run and upgrade; no single Environment
object with one status; several UIs; identity spread across the identity
provider, gateway and broker; dollar budgets for people are lost (see gaps).

## Build order

1. **Gateway first.** agentgateway in front of the model providers, with SSO
   (`jwtAuth`) and per-user token limits. Provider keys come off laptops and
   spend is capped from day one.
2. **Packages.** An APM repo and `apm-policy.yml` for skills, plugins and MCP
   servers, with MCP entries pointing at the gateway.
3. **Compiler and CLI.** Tie the two together with the environment format.
4. **Identity broker**, when MCP servers need user-delegated SaaS tokens.
5. **Tool-call rules** (Cupcake or plain hooks) last.
