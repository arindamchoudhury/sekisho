# How Sekisho compares

Sekisho is not the only attempt to govern coding agents across a company. This
page compares it with the three closest projects (ACH, Blue and Obot) and lists
a few narrower tools.

Facts about the other projects were checked on **2026-12-26** from their source
and docs: ACH v1.5.2 (`16928ae`), Obot v0.30.0 (`145ca3fe1`) and Blue v0.2.0
(`2a415aa`). None was run for this check; Blue was run locally in November.
Sekisho's column describes the approved
[release 1 design](superpowers/specs/2026-11-08-sekisho-release-1-design.md);
**†** marks what is in release 1 but not built yet.

As of 2026-12-26 the model gateway, sign-in, catalogs, the CLI, the MCP and A2A
gateway, and agents are built (plans 1 to 5, with 1b, 1c, 1d and 5b), and audit
records are being added (plan 6). They are tested end to end against our
patched agentgateway v1.8.1 and mock providers, MCP servers and agents, not yet
real ones. The web UI, packaging, budget alerts, hard caps, the display
currency and a way to read audit records are not built yet. Where release 1
leaves something out, the column says which later release adds it.

## At a glance

| | **Sekisho** | **[ACH](https://github.com/ackstorm/ach)** | **[Blue](https://github.com/BlocksOrg/blue)** | **[Obot](https://github.com/obot-platform/obot)** |
|---|---|---|---|---|
| What it is | One open-source platform that drives agentgateway (a patched fork, D310): environments, keys, budgets, catalogs, delivery CLI, admin UI† | One platform on LiteLLM: gateway, catalog, CLI, console. Kubernetes first; `ach lite` runs it in one container | A launcher that wraps each coding agent and applies org policy | One platform: MCP and LLM gateways, registries, hosted MCP, device agent |
| Status | Release 1 in progress, nothing released: plans 1 to 5 built (with 1b, 1c, 1d and 5b), plan 6 under way, plans 6b, 7 and 8 to come | v1.5.2 (2026-12-23), API `v1alpha1` | v0.2.0 (2026-09-20), still the latest; one merge to `main` since 2026-09-22 | v0.30.0 (2026-12-18), active since 2024-09 |
| Community | None yet: one maintainer; repository private | One maintainer (all of the last 50 commits); 0 stars | 2 people plus two bot accounts; 5 stars | 1.3k stars, 278 forks |
| Licence | Apache-2.0; no licence key, user cap or phone-home | Apache-2.0 core; the Enterprise code (`ee/`) needs a signed agreement, even to evaluate, and its licence text is still a draft | MIT, with a CLA that allows relicensing (a template, not enforced yet) | MIT for all editions; free up to 100 users and 100 devices. A licence key lifts the limits and adds support |
| Main language | Rust (server and CLI), React + TypeScript (UI†); agentgateway is Rust | Go, plus LiteLLM (Python); React console | Rust and Next.js | Go; Svelte UI |
| Runs on | Docker Compose to try†; Kubernetes with Helm for production†; PostgreSQL, agentgateway, Dex | Kubernetes with Helm, or one container (`ach lite`: Compose, a VM, ECS); Postgres, Valkey, Dex, LiteLLM | Docker Compose to try; Helm or OpenTofu for production; Postgres and S3; LiteLLM only in gateway mode | Docker to try, Kubernetes for production; PostgreSQL; or Obot's hosted cloud |
| Where policy lives | Admin UI† or API, or Git mode: environments in Git, changes become pull requests (GitHub first); catalogs from Git. Budgets and owners stay in Sekisho's database | Kubernetes resources (GitOps), or the same YAML in a folder with `ach lite`. The console only shows Environments. Team and personal budgets are set by CLI or API | Web dashboard plus `blue.yaml` | Admin UI and API; MCP servers, skills and vMCPs (with who may use them) can come from Git. Model access, budgets, guardrails and skill access live in its database |

## Capabilities

Sekisho entries describe release 1 unless a later release is named.
† = in release 1 but not built yet (2026-12-26).

| | **Sekisho** | **ACH** | **Blue** | **Obot** |
|---|---|---|---|---|
| Unit of policy | Environment per team: models, MCP servers, A2A agents, skills, plugins, prompts, instructions, toolkits, budgets | Environment, opened to one or more teams: models, MCP servers, A2A agents, guardrails, plugins, skills, prompts, instructions, artifacts and a budget | One org policy; packages can target specific people | No single unit: LLM profiles (models, budgets, guardrails), vMCP profiles (servers and tools), MCP access policies and skill access rules |
| Reusable sets of entries | Toolkits: a catalog entry listing MCP servers, A2A agents, skills, plugins, prompts and instructions, kept in Git and applied like any entry; environments list toolkits and deliver each entry once (D181–D186) | No set that mixes kinds ("Environment composition" is not planned, `ROADMAP.md`, `16928ae`). LiteLLM tags can pull models and MCP servers into an Environment, and agents only with a patched LiteLLM. Several Environments can be installed side by side | No sets of entries. One package can bundle skills, plugins, hooks, subagents and helper binaries; MCP servers are set separately | Access rules can grant a whole MCP catalog or skill repository; vMCPs bundle MCP servers only. One user asks about a vMCP per skill, which repeats shared servers (#8370) |
| Coding tools reached | Claude Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Pi, Qwen Code, Kilo CLI; Antigravity and Kiro in release 2 (D384), more after | Claude Code, Codex, OpenCode, Pi, Antigravity CLI (Gemini CLI dropped in v1.2.0) | Claude Code, Codex, Kimi Code, OpenCode | Any client that can point at its gateways, with setup snippets for several; skills installed for Claude Code and `~/.agents` |
| Skills and plugins | Skills, plugins, prompts, instructions and local MCP servers; lock file with content hashes and hidden-Unicode checks. A plugin's hooks and agents reach Claude Code only; Codex and Copilot CLI get no commands or prompts. Artifacts (any other files, as in ACH) in release 2 | Plugins (hooks and local MCP servers when delivered whole), skills, prompts, instructions, artifacts. Git sources can be pinned to a commit; content scanning is not planned | Skills, plugins, hooks, subagents, helper binaries; SHA-256 pinned | Skills registry from Git; CLI installs skills. No plugin distribution found |
| MCP servers | One endpoint per environment combining its remote servers, tool allow-lists, MCP clients sign in to Sekisho, per-user OAuth to remote servers with an encrypted token vault. Hosted servers in release 2 | One endpoint per server, with an opt-in identity token per backend; MCP clients sign in to ACH. We found no tool allow-list per Environment | Remote URLs or local commands, written into a separate config for each launch; no proxy. A developer's own server of the same name wins | Full MCP gateway: vMCPs (several servers behind one URL, tools chosen per profile), tunnels to private networks, hosted servers, opt-in tool search, OAuth and credential handling, request filters |
| Model gateway | agentgateway: Anthropic, OpenAI, Gemini, Bedrock, Azure and OpenAI-compatible providers, with presets for open-weight hosts such as Scaleway; each environment chooses a provider by model (until plan 1d, one provider per API format). Routing and fallbacks in release 2 | LiteLLM, required (1.108 or later); routing and fallbacks are LiteLLM's | Optional, LiteLLM only; Blue's proxy keeps LiteLLM's keys off developers' machines | Built in, on Bifrost's core (its docs never name it): OpenAI, Anthropic, Bedrock, Vertex and Gemini, Azure, Mistral, OpenRouter, vLLM, Ollama and more; routing rules, weighted splits and fallbacks |
| Spend limits for people | USD per person or agent (per environment or across all) and pooled per environment; post-paid. In the install's display currency† | USD per person, team, Environment and key, and one for the whole install; post-paid | Left to LiteLLM; Blue's built-in setup makes a key per person with no budget | USD, tokens or requests over a rolling or calendar window, per person or one shared pool per profile; post-paid, not a hard ceiling |
| Spend limits for CI keys | USD per environment key, post-paid. In the install's display currency†; any budget can be a hard cap† that holds each request's worst case first (D284) | USD per key, post-paid: the request that crosses the line is served. Keys from a pod-token exchange have no budget of their own; their Environment's budget applies | Not covered | No budget per key: an agent's budget covers all its keys; post-paid |
| Sign-in | Local accounts plus GitHub, GitLab, Google, Entra, LDAP and any OIDC provider, all through Dex, with no registration; no SAML (Dex can't refresh it), as in Obot. Identity providers' groups named by connector (`github/acme:platform`), as in Obot; ACH matches bare names. SCIM in release 2 | Dex in front of your identity provider; groups matched by bare name. No SCIM: leavers are caught when Dex asks the provider again, which SAML and plain OAuth connectors don't do | Password by invitation, or one OIDC provider with SCIM required | One provider at a time: Local, GitHub or Google free; Entra, Okta, OneLogin, Keycloak and others after free registration or with a licence; no SAML; SCIM from Okta, Entra and OneLogin |
| Agents in pods and CI | Agents as service accounts with keys of their own (expiry, suspend, resume, revoke, budgets), and users and groups given Run, Call or Manage access; keys can be narrowed to some models, MCP servers and tools. Pod-token exchange, and Sekisho starting an agent for each session, in release 2 | Environment keys (expiry, suspend, resume, revoke, budget); pod-token exchange (`KeyGrant`), on Kubernetes only. GitHub and GitLab CI tokens are next on its roadmap | Not covered | Agents as service accounts, managed by admins, with several expiring keys (scoped by vMCP, models on or off, skills on or off), budgets, and disable and enable; an agent can act for users who approve it. Experimental Claude Environments sessions on your Kubernetes |
| Revoking a key mid-session | Running model, MCP and A2A streams end within 2 s | New requests refused and running streams ended within about 60 s | In gateway mode, suspending a person or revoking their sessions blocks the next model request; a running answer isn't cut. Nothing without the gateway | Refused on the next request, open MCP sessions included; we found nothing that cuts a running stream |
| On the developer's machine | The delivered files, plus a local report (in `sekisho status`) of MCP servers, and Claude Code plugin marketplaces, that Sekisho didn't install. Each tool's enforced settings in release 2; device agent with per-action rules in release 4 | The hydrated files, plus `ach-cli`: starts a tool on an Environment, reports edited files, updates and context cost, and can turn on Claude Code and Codex usage metrics. No device agent | Wraps each launch and controls which tool versions may run; by default it blocks releases newer than it has tested. Running the tool directly bypasses it | Obot Sentry (beta): inventory of clients, MCP servers, skills and plugins; tool-call allow-lists that fail closed (stable for Claude Code; beta for Codex, Cursor and Kiro); deployable through MDM |
| Agent settings (default model, approval mode) | Default models per environment in release 1, written by `sekisho use` (D62); sandbox and approval modes in release 2, with enforced settings | Default model for OpenCode only, set for the whole install; no approval or sandbox modes | Managed per tool: model and auto-approval in all four; more for Codex | Not managed on developers' machines, apart from what Sentry needs |
| Guardrails and filters | None beyond tool allow-lists; MCP servers' own instructions are dropped by default. Guardrails in release 3 | LiteLLM's guardrails. Per Environment they need LiteLLM's Enterprise licence and cover environment keys only; global ones need no licence | Not covered | Secrets, PII and LLM-judge checks plus outside services; block, redact or log, for models and MCP; chained MCP filters |
| Audit and observability | Model calls, MCP tool and agent calls, most refusals, sign-ins and admin changes, written by Sekisho itself, without prompts or answers. Reading, filters and export†. Correlated audit in release 3 | Audit events as JSON lines on stdout, and model, tool and agent calls through a LiteLLM callback you install; refusals at the gateway aren't audited. Traces and analytics in the paid edition | Request logs in gateway mode (no tokens or cost), policy revisions with their author, optional transcript upload that lets sessions be shared and resumed | Correlated logs across MCP, models and devices, with scheduled export; admin change history covers only agents, their grants and shared OAuth |
| Admin UI | Admin and user UIs (React + TypeScript)† | React console; analytics, traces, organisation and budget pages are in the paid edition | Dashboard | Admin and user UIs |
| A2A agents | Behind the same gateway; every coding tool reaches them as MCP tools | Behind the same gateway, and offered as MCP servers | Not covered | Not supported; the request was closed as not planned until there is more demand (#5075) |
| Admin roles | Admins, plus Run, Call and Manage grants on each agent. An auditor role that reads the audit and nothing else†. No read-only admin | Platform admins only; owner and auditor roles are on its roadmap | Admin and member | Owner, Admin, Power User+, Power User and Standard, plus read-only admin and auditor add-ons |
| Personal model subscriptions (Claude, ChatGPT) | Not supported | Both, through the gateway | Without the gateway, each tool keeps its own sign-in | Both, through the gateway, when an admin allows it; budgets don't count them |
| Limits other than money | Request and token limits in release 2 | Call quotas on MCP servers and A2A agents, per person, team or in total | Left to LiteLLM | Budgets in tokens or requests |

## When each one fits

- **ACH**: you want policy as Kubernetes resources, or as the same YAML in a
  folder, with dollar budgets per person, team, environment and key. Agents in
  pods can swap their Kubernetes token for a key. Accept the LiteLLM dependency
  and a one-maintainer project; traces and organisation analytics need a paid
  agreement.
- **Blue**: you mainly want to standardise developer machines (agent settings,
  allowed versions, skills and plugins) without running a gateway. Treat it as
  a pilot: one commit has reached `main` since 2026-09-22, its roadmap still
  lists two pilot blockers, and by default it blocks the current releases of
  all four tools it supports (2026-12-26).
- **Obot**: you want one maintained, MIT-licensed product that covers MCP,
  models, skills, budgets, audit, agent identities and devices today, and you
  are fine with model access, budgets and guardrails living only in its UI and
  API. Above 100 users or devices it needs a paid licence key, and enterprise
  sign-in providers need a free registration that sends your name and email to
  Obot, or a licence.
- **Sekisho** (once released): you want Obot's shape plus what ACH does better.
  That means:
  - environments as one bundle;
  - plugins and commands delivered to several coding tools;
  - spend budgets per person, environment and key, in the install's display
    currency†;
  - single keys that can be suspended, and running sessions that end within
    seconds of a revocation;
  - A2A agents;
  - environments in Git when you want it.

  All of it is free of licence keys and user caps, in Rust, on agentgateway.
  Nothing is released yet.

## What this means for Sekisho

Sekisho is aimed at Obot users switching (spec section 1). Release 1 takes
Obot's shape and the ACH features listed below; later releases aim to
include all of ACH's features, plus ideas from APM, the Agentic Identity
Broker and Cupcake.

No release is named yet for some of ACH's newer features: team and
install-wide budgets, call quotas, and personal model subscriptions.

**Where release 1 should beat Obot:**

1. **Environments as one bundle.** Obot splits the same policy across LLM
   profiles, vMCP profiles, MCP access policies and skill access rules.
2. **Delivery beyond skills.** Plugins, commands, prompts, instructions and
   local MCP servers, for eight coding tools where each supports them; plugin
   hooks and agents reach Claude Code only. Obot's CLI installs skills only.
3. **Spend and keys.** A budget on each key, hard caps† and the install's
   display currency†; single keys that can be suspended and resumed; running
   streams cut within 2 s of a revocation. Obot has pooled budgets and can
   disable a whole agent, but it has no budget per key, and we found nothing
   that cuts a running stream.
4. **A2A agents** behind the same gateway, reaching every coding tool as
   tools on the environment's MCP endpoint. Obot has no A2A support; the
   request was closed as not planned until there is more demand (#5075).
5. **Git mode** for whole environments, access groups included, with changes
   as pull requests. Obot takes MCP servers, skills and vMCPs with their access
   from Git, but model access, guardrails and skill access stay in its
   database. Budgets stay in the database in both.
6. **No licence key or user cap**, every sign-in method without registration,
   and several identity providers at once. In Obot, local accounts, GitHub and
   Google need no registration either, but only one provider can be active.

**Where Obot stays ahead after release 1**, and when Sekisho catches up:

| Obot feature | Sekisho |
|---|---|
| Hosted MCP servers | Release 2 |
| Model routing and fallbacks | Release 2 |
| SCIM (Okta, Entra, OneLogin) | Release 2 |
| Token and request limits | Release 2 |
| Hosted agent sessions (experimental in Obot, Claude only) | Release 2 |
| Guardrails and chained filters | Release 3 |
| Correlated audit | Release 3 |
| Agents acting for users who approve them | Release 3 |
| Device agent | Release 4 |
| MCP servers made from an OpenAPI schema | Later; no release named |
| Claude and ChatGPT subscriptions through the gateway | Not planned; an open question (D330) |
| Read-only admin role (the auditor role is release 1's, D382) | Not planned yet |
| Tunnels to private networks | Not planned yet |
| Managed cloud | Not planned yet |
| Tool search for large tool sets (opt-in) | Not planned (decided 2026-11-10) |

The release 1 migration docs must say which of these an Obot team gives up
until later releases (spec section 6).

## Narrower tools

These cover one part of the problem and could sit under or beside any of the
above.

| Tool | Covers | Licence | Notes |
|---|---|---|---|
| [Coder AI Gateway](https://coder.com/docs/ai-governance/ai-gateway) (formerly AI Bridge) and Agent Firewall | Model gateway with audit, central sign-in and spend limits per user; approved MCP servers (deprecated); per-process network rules for agents (being phased out) | Part of Coder (AGPL-3.0 core); AI Governance needs a Premium licence | v2.40.4 (2026-12-23). Best fit if you already run Coder |
| [IBM ContextForge](https://github.com/IBM/mcp-context-forge) | Gateway and registry for MCP servers, A2A agents and REST/gRPC APIs, with an admin UI and an OpenAI-compatible model proxy | Apache-2.0 | v1.1.4 (2026-12-22). We found no delivery of skills or plugins to coding tools |
| [Microsoft APM](https://github.com/microsoft/apm) | Skills, plugins, hooks and MCP entries for many coding tools, with org policy | Apache-2.0 since v0.35.1 (MIT before) | v1.0.1 (2026-12-23). Inspiration for Sekisho's delivery (lock files, content scanning, CI checks, restricted networks); Sekisho implements delivery itself, and leaves out APM's source policy and package dependencies (2026-11-15) |
| [agentgateway](https://github.com/agentgateway/agentgateway) | Model, MCP and A2A gateway with access rules, budgets, rate limits and guardrails | Apache-2.0 | Sekisho's data plane, as a patched fork of v1.8.1 with three fixes (D310) |
| [OneCLI](https://github.com/onecli/onecli) | Vault for agents' API keys, model keys and app sign-ins; a gateway adds the key to each request | Apache-2.0 | v3.5.1 (2026-12-23). Works beside coding agents such as Claude Code and Codex; hosted agents were removed in v3.0.0. Members and roles only in its paid cloud |
| [lend](https://github.com/antoniomika/lend) | Runs local commands and SSH signatures for an agent on a remote VM, approved on the developer's laptop unless a rule skips it; keys stay on the laptop, but a command's output goes back to the VM | MIT | v0.0.8 (2026-11-25), early. One developer's machine; Sekisho has nothing for local commands, so the two can sit side by side |
| [Docker Sandboxes](https://docs.docker.com/sandboxes-cli/configuration/credentials/) | Agents in local or cloud sandboxes; the sandbox sees placeholders and a proxy outside it adds real keys as headers for allowed domains; outbound traffic denied unless a rule allows it | Proprietary; organisation policy is a paid add-on | v0.57.0 (2026-12-16). The add-on sets network, file and MCP rules for the organisation or for teams. We found no spend budgets or skills catalog |
| [fnox](https://github.com/jdx/fnox) | Secrets from password managers and cloud stores; a proxy that swaps placeholders for real values per domain, method and path; short-lived leased credentials | MIT | v1.55.0 (2026-12-25), Rust. Per-request rules finer than Sekisho's tool allow-lists |
| [Infisical Agent Vault](https://github.com/Infisical/agent-vault) | HTTPS proxy that intercepts TLS and swaps placeholders for real credentials | MIT outside `ee/` | Standalone v0.40.2 (2026-10-22) is no longer recommended. The version inside Infisical also covers MCP servers, databases and SSH |
| [KeyContain](https://keycontain.com) | A key per agent per service, with rules per API operation that allow, ask a person, or refuse | Commercial | Per-operation rules with conditions; its "ask a person" step is close to release 3's approval of tool calls |
| [LiteLLM](https://github.com/BerriAI/litellm) | Model, MCP and A2A gateway with virtual keys, team budgets and guardrails; a registry for Claude Code plugins | MIT outside `enterprise/` | v1.115.1 (2026-12-25). The gateway under ACH, and under Blue's gateway mode |
| [Preloop](https://github.com/preloop/preloop) | Control plane for coding agents: model gateway with budgets, MCP firewall, approvals, audit, and agents started by issues or pull requests | Apache-2.0; commercial edition for roles, SSO and per-user or per-team budgets | v1.0.2 stable, v1.1.0-rc.13 (2026-12-10); about 100 stars. The nearest of these to Sekisho's scope |

These tools were checked again on 2026-12-26 from their docs, licences and
releases; none was run. The credential tools came from a Hacker News thread;
[research/agent-credentials.md](research/agent-credentials.md) has the details
as of 2026-11-17 and what they mean for Sekisho.
