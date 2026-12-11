# How Sekisho compares

Sekisho is not the only attempt to govern coding agents across a company. This
page compares it with the three closest projects (ACH, Blue and Obot) and lists
a few narrower tools.

Facts about the other projects were checked on **2026-11-08** from each
project's repository, README, docs and releases. ACH and Blue were also read in
full; Blue was run locally. Sekisho's column describes the approved
[release 1 design](superpowers/specs/2026-11-08-sekisho-release-1-design.md).
As of 2026-12-01 its model gateway, sign-in, catalogs and CLI are built
(plans 1 to 4, with 1b, 1c and 1d), tested end to end against agentgateway
v1.7.0 and a mock provider. The web UI, and calling MCP servers and A2A
agents through the gateway, are not built yet. Where release 1 leaves
something out, the column says which later release adds it.

## At a glance

| | **Sekisho** | **[ACH](https://github.com/ackstorm/ach)** | **[Blue](https://github.com/BlocksOrg/blue)** | **[Obot](https://github.com/obot-platform/obot)** |
|---|---|---|---|---|
| What it is | One open-source platform that drives agentgateway (a patched fork, D310): environments, keys, budgets, catalogs, delivery CLI, admin UI | One Kubernetes platform: gateway, catalog, CLI, console | A launcher that wraps each coding agent and applies org policy | One platform: MCP and LLM gateways, registries, hosted MCP, device agent |
| Status | Release 1 in progress: plans 1 to 4 (with 1b, 1c and 1d) built; plan 5 written | v1.1.9 (2026-11-07), API `v1alpha1` | v0.2.0 (2026-09-20); nothing merged to `main` since 2026-09-22 | v0.28.0 (2026-11-07), active since 2024-09 |
| Community | — | Mostly one maintainer (44 of the last 50 commits) | 3 people plus a bot account; 5 stars | 1.2k stars, 253 forks |
| Licence | Apache-2.0; no licence key, user cap or phone-home | Apache-2.0 core plus a commercial `ee/` licence (still a draft) | MIT, with a CLA that allows relicensing | MIT for all editions; a licence key gates more than 100 users or devices, and support |
| Main language | Rust (server and CLI), React + TypeScript (UI); agentgateway is Rust | Go, plus LiteLLM (Python) | Rust and Next.js | Go |
| Runs on | Docker Compose to try; Kubernetes with Helm for production; PostgreSQL, agentgateway, Dex | Kubernetes only: Postgres, Valkey, Dex, LiteLLM | Docker Compose to try; Helm or OpenTofu for production; Postgres and S3 | Docker to try, Kubernetes for production; PostgreSQL |
| Where policy lives | Admin UI, or Git mode: environments in Git, UI edits become pull requests; catalogs from Git | Kubernetes resources (GitOps); console can draft Environments | Web dashboard plus `blue.yaml` | Admin UI plus Git-backed catalogs |

## Capabilities

Sekisho entries describe release 1 unless a later release is named.

| | **Sekisho** | **ACH** | **Blue** | **Obot** |
|---|---|---|---|---|
| Unit of policy | Environment per team: models, MCP servers, A2A agents, skills, plugins, prompts, instructions, toolkits, budgets | Environment per team | One org policy; packages can target specific people | Profiles mapping users and groups to MCP servers, models and budgets |
| Reusable sets of entries | Toolkits: a catalog entry listing MCP servers, A2A agents, skills, plugins, prompts and instructions, kept in Git and applied like any entry; environments list toolkits and deliver each entry once (D181–D186) | None: "Environment composition" is not planned (`ROADMAP.md`, `e07f4a3`); several environments can be installed side by side | Not checked | Access rules can grant a whole MCP catalog or skill repository; vMCPs bundle MCP servers only; users ask for one bundle per skill and get shared servers twice (#8370) |
| Coding tools reached | Claude Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Pi, Qwen Code, Kilo CLI; more adapters after release 1 | Claude Code, Codex, Gemini CLI, OpenCode, Pi | Claude Code, Codex, Kimi Code, OpenCode | Any client that can point at its gateways; skills installed for Claude Code and `~/.agents` |
| Skills and plugins | Skills, plugins (commands, agents, hooks), prompts, instructions and local MCP servers; lock file with content hashes and hidden-Unicode checks | Plugins, skills, prompts, artifacts | Skills, plugins, hooks, subagents, helper binaries; SHA-256 pinned | Skills registry from Git; CLI installs skills. No plugin distribution found |
| MCP servers | One endpoint per environment combining its servers, tool allow-lists, MCP clients sign in to Sekisho, per-user OAuth to remote servers with an encrypted token vault. Hosted servers in release 2 | Proxied per server, with an identity token per backend | Written into each tool's config as direct URLs; no proxy | Full MCP gateway: virtual servers, tunnels to private networks, hosted servers, tool search, OAuth and credential handling, request filters |
| Model gateway | agentgateway: Anthropic, OpenAI, Gemini, Bedrock, Azure and OpenAI-compatible providers, with presets for open-weight hosts such as Scaleway; each environment chooses a provider by model (plan 1d, decided 2026-11-13; until then one provider per API format per environment). Routing and fallbacks in release 2 | LiteLLM, required | Optional, LiteLLM only | Built in: OpenAI, Anthropic, Bedrock, Azure and Responses-compatible providers. Since v0.28.0 (7 Nov 2026) it runs on Bifrost's core, embedded as a Go library in each Obot replica; Obot does access checks, budgets, guardrails and audit itself and never names Bifrost (checked 2026-11-12) |
| Spend limits for people | USD per person (per environment or across all) and pooled per environment | USD per person, Environment and key | Left to LiteLLM | USD spend, tokens or requests, per profile or per person, over a window |
| Spend limits for CI keys | Per environment key, in the install's display currency (spend recorded in USD); any budget can be a hard cap that holds each request's worst case first (D284) | USD per key, post-paid: the request that crosses the line is served | Not covered | Scoped API keys; budgets are set per profile or person, and aren't a hard ceiling |
| Sign-in | Local accounts plus GitHub, GitLab, Google, Entra, LDAP and any OIDC provider, all through Dex, with no registration; no SAML (Dex can't refresh it), as in Obot. Identity providers' groups named by connector (`github/acme:platform`), as in Obot; ACH matches bare names. SCIM in release 2 | Dex in front of your identity provider | Password or one OIDC provider, with SCIM required | Local, GitHub or Google free; Entra, Okta, Keycloak and others after free registration; SCIM from Okta |
| Agents in pods and CI | Agents as service accounts with keys of their own (expiry, suspend, resume, revoke, budgets), and users and groups given Run, Call or Manage access; keys can be narrowed to some models, MCP servers and tools. Pod-token exchange, and Sekisho starting an agent for each session, in release 2 | Environment keys; pod-token exchange (`KeyGrant`) | Not covered | Scoped API keys; experimental Claude Environments sessions on your Kubernetes |
| Revoking a key mid-session | Running streams end within 2 s | Requests re-checked every 60 s | Not covered | Not documented |
| On the developer's machine | The delivered files, plus a local report (in `sekisho status`) of MCP servers and marketplaces Sekisho didn't install. Each tool's enforced settings in release 2; device agent with per-action rules in release 4 | Nothing beyond the hydrated files | Wraps each launch; controls which tool versions may run | Obot Sentry (beta): inventory of tools and MCP servers, hooks, experimental tool-call allow-lists, deployable through MDM |
| Agent settings (default model, approval mode) | Default models per environment in release 1, written by `sekisho use` (D62); sandbox and approval modes in release 2, with enforced settings | Not covered | Managed per tool | Not covered |
| Guardrails and filters | agentgateway's built-in options only. More in release 3 | LiteLLM guardrails (Enterprise licence) | Not covered | Secrets and PII detection, LLM judge, chained MCP filters |
| Audit and observability | Model and MCP calls, access decisions and admin changes, from agentgateway's OpenTelemetry; filter and export. Correlated audit in release 3 | Basic usage stats; traces in the paid edition | Request logs and optional transcript upload | Correlated logs across MCP, models and devices, with scheduled export |
| Admin UI | Admin and user UIs (React + TypeScript) | React console | Dashboard | Admin and user UIs |

## When each one fits

- **ACH**: you run Kubernetes, want the whole thing driven by Kubernetes
  resources, and need dollar budgets per environment and agents running in
  pods. Accept the LiteLLM dependency and a one-maintainer project.
- **Blue**: you mainly want to standardise developer machines (agent settings,
  allowed versions, skills and plugins) without running a gateway. Treat it as
  a pilot: development has slowed and its own roadmap lists unfinished
  pilot blockers.
- **Obot**: you want one maintained, MIT-licensed product that covers MCP,
  models, skills, budgets, audit and devices today, and you are fine with policy
  living mostly in its UI. Above 100 users or devices it needs a paid licence
  key, and enterprise sign-in providers need a free registration that sends
  your name and email to Obot.
- **Sekisho** (once built): you want Obot's shape plus what ACH does better.
  That means:
  - environments as one bundle;
  - plugins and commands delivered to several coding tools;
  - spend budgets per person, environment and key, in the install's display
    currency;
  - keys that can be suspended, and running sessions that end on revocation;
  - A2A agents;
  - policy in Git when you want it.

  All of it is free of licence keys and user caps, in Rust, on agentgateway.

## What this means for Sekisho

Sekisho is aimed at Obot users switching (spec section 1). Release 1 takes
Obot's shape and the ACH features listed below; later releases aim to
include all of ACH's features, plus ideas from APM, the Agentic Identity
Broker and Cupcake.

**Where release 1 should beat Obot:**

1. **Environments as one bundle.** Obot splits models, MCP access and skills
   across separate profile and policy types.
2. **Delivery beyond skills.** Plugins, commands, hooks, prompts and local MCP
   servers, into eight coding tools. Obot's CLI installs skills only.
3. **Spend and keys.** Budgets pooled per environment and per key, in the
   install's display currency over spend recorded in USD; keys that
   can be suspended and resumed; running streams cut within 2 s of a
   revocation.
4. **A2A agents** behind the same gateway, reaching every coding tool as
   tools on the environment's MCP endpoint. Obot has no A2A support and no
   plans for it (checked 2026-11-12).
5. **Git mode** for environments, with UI edits as pull requests. Obot keeps
   budgets and access policies in its database.
6. **No licence key or user cap**, and every sign-in method without
   registration.

**Where Obot stays ahead after release 1**, and when Sekisho catches up:

| Obot feature | Sekisho |
|---|---|
| Hosted MCP servers | Release 2 |
| Model routing and fallbacks | Release 2 |
| SCIM | Release 2 |
| Guardrails and chained filters | Release 3 |
| Correlated audit | Release 3 |
| Device agent | Release 4 |
| Tunnels to private networks | Not planned yet |
| Tool search for large tool sets | Not planned yet |

The release 1 migration docs must say which of these an Obot team gives up
until later releases (spec section 6).

## Narrower tools

These cover one part of the problem and could sit under or beside any of the
above.

| Tool | Covers | Licence | Notes |
|---|---|---|---|
| [Coder AI Gateway](https://coder.com/docs/ai-governance/ai-gateway) (formerly AI Bridge) and Agent Firewall | Model gateway with audit and central sign-in, approved MCP servers, per-process network rules for agents | Part of Coder (AGPL-3.0 core); AI Governance needs a Premium licence | Best fit if your developers already work in Coder workspaces |
| [IBM ContextForge](https://github.com/IBM/mcp-context-forge) | MCP gateway and registry with an admin UI | Apache-2.0 | v1.1.0; MCP only |
| [Microsoft APM](https://github.com/microsoft/apm) | Skills, plugins, hooks and MCP entries for many coding tools, with org policy | MIT | Inspiration for Sekisho's delivery (lock files, content scanning, CI checks, restricted networks); Sekisho implements delivery itself, and leaves out APM's source policy and package dependencies (2026-11-15) |
| [agentgateway](https://github.com/agentgateway/agentgateway) | Model, MCP and A2A gateway with access rules and limits | Apache-2.0 | Sekisho's data plane, with a few fixes of our own (D310) |
| [OneCLI](https://github.com/onecli/onecli) | Sandboxed personal agents for teams, credential injection, approvals for risky actions | Apache-2.0, with enterprise features in `ee/` under a separate licence | Different focus: hosted assistants rather than developers' own coding tools |
| [lend](https://github.com/antoniomika/lend) | Runs local commands and SSH signatures for an agent on a remote VM, each approved on the developer's laptop; secrets stay on the laptop | MIT | v0.0.6, early (2026-11-17). One developer's machine; Sekisho has nothing for local commands, so the two can sit side by side |
| [Docker Sandboxes](https://docs.docker.com/ai/sandboxes/configuration/credentials/) | Agents in local or cloud sandboxes; the sandbox sees placeholders and a host proxy adds real keys as headers for allowed domains; egress denied by default | Part of Docker; organisation policy is a paid add-on | Credential isolation for one machine's sandbox; no budgets, catalogs or per-team policy |
| [fnox](https://github.com/jdx/fnox) | Secrets from password managers and cloud stores; a proxy that swaps placeholders for real values per domain, method and path; short-lived leased credentials | MIT | v1.48.0, Rust. Per-request rules finer than Sekisho's tool allow-lists |
| [Infisical Agent Vault](https://github.com/Infisical/agent-vault) | HTTPS proxy that intercepts TLS and swaps placeholders for real credentials | MIT outside `ee/` | The standalone repo now points users to the version inside Infisical's platform (2026-11-17) |
| [KeyContain](https://keycontain.com) | A key per agent per service, with rules per API operation that allow, ask a person, or refuse | Commercial | Per-operation rules with conditions, a model for release 3's guardrails |

The credential tools above were checked on 2026-11-17, from a Hacker News
thread; [research/agent-credentials.md](research/agent-credentials.md) has
the details and what they mean for Sekisho.
