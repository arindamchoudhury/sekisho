# Sekisho release 1: design

**Status:** approved by the project owner on 2026-11-08; amended with the
market research on 2026-11-09 · **Date:** 2026-11-08

This document describes the first release of Sekisho well enough to plan and
build it. Decisions the project owner made are marked **(decided)**. Choices
made while writing this, which the owner can still change, are marked
**(our call)**. Anything not marked is left to the builder, within the
constraints below.

Background research, all in this repo:
[feature inventory](../../research/feature-inventory.md),
[building on agentgateway](../../research/building-on-agentgateway.md),
[agentgateway spike](../../research/spike-agentgateway.md),
[feasibility study](../../research/feasibility-study.md),
[market research](../../research/market-features.md),
[comparison](../../comparison.md).

---

## 1. Intent

Companies now run coding agents (Claude Code, Codex, Gemini CLI, OpenCode and
others) across many developers. They want one place that decides which models,
MCP servers, skills and plugins each team gets, holds the provider keys, caps
spend, and records what happened.

Obot does much of this today. Sekisho is an open-source alternative aimed at
**Obot users switching** **(decided)**. It matches Obot's shape as a platform
and adds what ACH does better: environments as one bundle per team, delivery
of plugins and commands into many coding tools, environment keys with a full
lifecycle, spend budgets per person, environment and key, A2A agents, and
policy that can live in Git.

Release 1 must be good enough that an Obot admin can switch a real team in an
afternoon. Later releases complete ACH's feature set and add ideas from
Microsoft APM, the Agentic Identity Broker and Cupcake (section 13).

## 2. What success looks like

Release 1 is done when an admin who has used Obot can do all of this in about
an hour on a clean machine, following only Sekisho's docs:

1. Start Sekisho with one Docker Compose command, sign in with the local admin
   account, and connect the company's sign-in method (local accounts, GitHub,
   or their identity provider).
2. Add their existing Obot MCP and skill catalog repositories as sources and see
   the entries appear.
3. Create a `data-team` environment in the UI with two models, two MCP
   servers, a skill, a plugin and a $250-a-month budget.
4. Have a developer run `sekisho login` and `sekisho use data-team`, then start
   Claude Code with all of it working.
5. Watch spend against the budget, browse the audit of model and tool calls,
   revoke the developer's key, and see their running session end.

Measurable targets:

| Target | Value |
|---|---|
| Config change (new or edited environment) live at the gateway | under 5 s |
| Running stream ended after its key is revoked | under 2 s |
| Requests refused after a budget is used up | the next request |
| Latency Sekisho's hooks add per request (median) | under 5 ms |
| Spend recorded per request | equal to agentgateway's catalog price |

**Sekisho is designed for 100 environments (decided, 2027-01-01, D401).** The
targets above must hold at that size, with servers and agents in each
environment, and the scale test adds that many. 1,000 environments is only a
stress check, run now and then to see what breaks first: missing a target
there is worth knowing, but isn't a defect and doesn't by itself justify
work. The measurements at 300, 1,500 and 3,000 environments in this document
were made before this decision and stay as a record.

## 3. Constraints (decided)

- **Rust** for Sekisho's server and CLI.
- **Open source.** Licence: Apache-2.0 **(our call:** matches agentgateway).
  No licence keys, user caps or phone-home.
- **Built on agentgateway** as the data plane. Sekisho is the control plane
  and provides agentgateway's external hooks. Until 2026-12-08 it ran
  agentgateway unmodified. **It now runs a patched fork (decided,
  2026-12-08, D310):** a release tag plus only the fixes Sekisho needs, on
  the branch `sekisho/v1.8.1` of the owner's fork, built by GitHub Actions
  into `ghcr.io/arindamchoudhury/agentgateway-sekisho` and pinned by digest.
  Sekisho's features stay outside the gateway. Fixes stay in the fork: no
  issues or PRs go to agentgateway, which doesn't take AI-written ones
  **(decided, 2026-12-26, D379)**. Each is dropped when a release has it.
- **Shape like Obot:** one command to try it (Docker), Kubernetes with Helm for
  production, PostgreSQL as the database, an admin UI, and catalogs that can
  come from Git. Kubernetes must stay optional.
- **Compatible with Obot's catalog formats** for MCP servers and skills, so
  existing catalogs work on day one.
- The CLI runs on macOS, Linux and Windows.

## 4. Goals for release 1

1. Sign-in with local accounts or any external identity provider, through Dex,
   with groups.
2. Environments: create, edit, export and import them, from the UI or from Git.
   Each names its default models, and can carry labels, such as a cost
   centre, that travel with spend exports.
3. Models and providers, with provider keys held only by Sekisho and
   agentgateway.
4. Driving agentgateway: one set of routes per environment, applied live.
5. Keys: user sessions for people, environment keys for automation, with
   expiry, suspend, resume and revoke, enforced on every request and on
   running streams; keys can be limited to part of their environment.
   Agents run as service accounts with keys of their own, and users and
   groups are given Run, Call or Manage access to them **(decided,
   2026-11-15)**.
6. Spend budgets per person, per environment and per key, in the install's
   currency, with alerts by webhook and spend export in FOCUS format.
7. MCP: a governed endpoint per environment, tool allow-lists, and per-user
   sign-in to remote MCP servers, for clients on the 2026-07-28 MCP
   specification and on earlier ones.
8. A2A agents per environment, reaching every coding tool as tools on the
   environment's MCP endpoint.
9. Catalogs from Git: MCP servers and skills (Obot format), plugins, prompts,
   instructions every session loads (D220) and toolkits that group them
   (D181).
   Every catalog entry and environment has an owner, and an admin can
   quarantine an entry in every environment at once.
10. Delivery: `sekisho use` installs an environment into Claude Code, Codex,
    Gemini CLI, OpenCode, GitHub Copilot CLI, Pi, Qwen Code and Kilo CLI
    **(decided, 2026-11-10)**, with the environment's default model. `sekisho status` also lists MCP servers and
    marketplaces that Sekisho didn't install. `sekisho check` checks catalog
    sources and Git-mode environments in CI, and delivery works where
    developer machines reach only Sekisho and internal mirrors **(decided,
    2026-11-15)**.
11. Basic audit of model calls, MCP tool calls, access decisions and admin
    changes.
12. Admin and user web UI.
13. Docker Compose bundle and Helm chart, and docs for an install without
    internet access **(decided, 2026-11-15)**.

## 5. Not in release 1

| Left out | When |
|---|---|
| Hosted MCP servers (Sekisho running `npx`/`uvx`/container servers centrally), with egress blocked by default and every outbound request audited | Release 2. In release 1, local servers run on the developer's machine through the delivered config |
| Importing Obot's profiles, budgets and access policies | Release 2 (catalogs only in release 1) |
| Rate limits on requests and tokens, per key and per person | Release 2, with importing Obot's budgets, which have token and request limits **(decided, 2026-11-10)**. Release 1 caps spend in money only |
| Workload identity exchange: pod ServiceAccount tokens (ACH's `KeyGrant`), and CI jobs' OIDC tokens (GitHub Actions, GitLab CI), swapped for short-lived keys | Release 2 (CI tokens added 2026-11-10, **decided**). In release 1, CI uses environment keys, a person's or an agent's (section 9.14) |
| Sekisho starting an agent for each session, in an isolated workload running as the agent's service account | Release 2, with hosted MCP servers **(decided, 2026-11-15)**. In release 1 agents run wherever their owners deploy them, and Sekisho relays calls to them (section 9.14) |
| SCIM provisioning | Release 2. Release 1 reads groups from the sign-in token, or from Sekisho for local accounts |
| Sending email (invites, password resets) | Release 2. Release 1 shows one-time setup links for the admin to pass on |
| Artifacts (arbitrary file bundles, as in ACH) | Release 2 |
| Human approval of tool calls, including approval on a phone bound to the exact action (CIBA); signed identity token per backend (ACH's BackendIdentityPolicy); consent flows | Release 3 (CIBA added 2026-11-10, **decided**) |
| Guardrails beyond what agentgateway offers natively; correlated cross-device audit | Release 3 |
| Device agent: inventory and per-action rules on developer machines | Release 4 |
| Model routing rules and fallbacks between providers (agentgateway supports them natively) | Release 2. Release 1 maps each model to one provider |
| xDS control plane | When one Sekisho manages many gateways |
| Antigravity and Kiro as coding tools: Antigravity's CLI with its model calls through Sekisho, Kiro with MCP servers and content only, since it has no custom model endpoint (checked 2026-12-27) | Release 2 **(decided, 2026-12-27, D384)**; design in section 13 |
| More coding tools (Cursor, Windsurf and others). Cursor's CLI can't send its model calls to Sekisho (checked 2026-11-10), so it would get MCP servers and skills but no spend caps | After release 1, one adapter at a time |
| Gemini CLI's own remote-agent files, so it calls A2A agents over A2A directly instead of through their MCP tools (section 9.8) | Release 2 |
| Enforced settings for each coding tool (Claude Code's managed settings, Codex's `requirements.toml`, Copilot's managed settings, Cursor's MCP allow-list), generated from the environment | Release 2, after design work (section 13) |
| Sandbox and approval modes for each coding tool, delivered both as defaults and as enforced settings | Release 2, with enforced settings, which need the same mapping onto each tool's settings **(decided, 2026-11-10)** |
| An MCP Registry API endpoint over each environment's catalog, so Copilot and VS Code can enforce it; reading the official MCP Registry, or a sub-registry, as a catalog source | Release 2 (the source added 2026-11-10, **decided**). Both use the registry's format |
| Accepting ID-JAGs (MCP's Enterprise-Managed Authorization) at Sekisho's OAuth server; per-user tokens to remote MCP servers through ID-JAGs | Release 2; the second after a spike (section 13) |
| Catalog entry lifecycle (draft, approved, deprecated), access requests, and scanners run on catalog sync | Release 2 |
| A diff to review before an updated catalog entry is approved; signature checks on catalog sources (signed commits and tags) and on hosted servers' container images | Release 2, with the entry lifecycle and scanners **(decided, 2026-11-10)**. In release 1 an admin applies each synced update, with no review view (section 9.9) |
| A webhook that lets other security tools suspend a key, user or entry | Release 2 |
| Detecting changed tool definitions on remote MCP servers ("rug pulls"); rules that depend on earlier actions in a session | Release 3 |
| Adoption analytics, tamper-evident audit, and a mapping to the OWASP agentic Top 10, ISO 42001 and NIST | Release 3 |
| Usage per catalog entry, and access nobody uses; a dated inventory export on a schedule, as audit evidence; streaming audit events to a SIEM (OTLP, syslog) | Release 3, with adoption analytics, the compliance mapping and full audit **(decided, 2026-11-10)**. Release 1 exports audit as NDJSON or CSV on demand |
| Data keys wrapped by AWS KMS, Azure Key Vault or Google Cloud KMS | Release 2 **(decided, 2026-11-15)**. Release 1 already seals with data keys that name themselves and can be rotated (section 10) |
| A trusted chat bridge (a Slack or Google Chat bot) acting for the person writing to it, as the Agentic Identity Broker allows | Release 3, with consent flows **(decided, 2026-11-15)**: the bridge, identified by release 2's workload identity, exchanges its token and the person's identity for a session for that person (RFC 8693 `actor_token`), only after the person consented to that bridge and where an admin's rule allows it; charges and audit name both |
| A chat interface | Not built, in any release **(decided, 2026-12-26, D380)**: people use a chat app of their choice. Release 1 has an optional Chat link in the web UI (section 9.12) and a tested guide for connecting one chat app with an environment key, which everyone using that app shares. Release 3 lets a web chat app act for each signed-in person, built with the trusted chat bridge above |
| Local mode: installing a skill, plugin or MCP server entry from Git or a local folder through Sekisho's adapters and safety checks, with no server and no governance, as ACH's `ach-cli local` does | Release 2, with more coding-tool adapters **(decided, 2026-11-15)**. Useful for testing an entry before it goes into a catalog |
| SBOM export (CycloneDX, SPDX) of what each environment delivers: catalog commits, package versions, image digests | Release 3, as one format of the dated inventory export **(decided, 2026-11-15)**. An inventory, not a signed provenance attestation, as APM says of its own |
| A tighten-only policy on package sources and MCP transports, as APM's `apm-policy.yml` | Not planned **(decided, 2026-11-15)**: only admins add catalog sources and environments draw only from catalogs, so the catalog is the allow-list; release 2's entry lifecycle, scanners and signature checks cover the rest. Revisit if catalog administration is ever handed to non-admins |
| Packages that depend on other packages, as APM's `apm.yml` dependencies | Not planned **(decided, 2026-11-15)**: no format Sekisho reads declares them (Agent Skills, Claude Code plugins, Obot's catalog YAML), and environments list every entry. Revisit if Claude Code plugins or Agent Skills add them; Sekisho would resolve them on the server at sync, never on developers' machines |
| Sekisho mirroring npm, PyPI or container registries itself | Not planned **(decided, 2026-11-15)**: Artifactory, Nexus and registry mirrors do it, and Sekisho points local MCP servers at them (section 9.9) |
| Spend forecasts and anomaly flags | Not planned **(decided, 2026-11-10)**: FinOps tools do this from the FOCUS export |
| Tool search over large tool sets; recording which code an AI wrote (Agent Trace) | Not planned **(decided, 2026-11-10)**. Revisit tool search if coding tools stop searching large tool sets themselves, and Agent Trace once the draft format settles |
| Exchange rates fetched automatically: an opt-in daily update of the display currency's rate (for example from the European Central Bank's reference rates), keeping the last good rate when a fetch fails, holding back a large jump for an admin to confirm, and logging every change | After release 1 **(decided, 2026-11-10)**. In release 1 the admin sets the rate by hand (section 9.6) |
| More than one organisation per install | Not planned |

## 6. Anti-goals

Release 1 is a failure, even if it works, if it:

- requires Kubernetes, a licence key, or any call home;
- leaves an Obot admin worse off on a feature their team uses daily, without
  saying so in the migration docs;
- fails open on a security decision (unknown key, unreachable hook, expired
  token) by default;
- writes long-lived secrets into files on developers' machines;
- breaks running sessions when unrelated configuration changes;
- puts Sekisho's own features into agentgateway: its patched fork holds only
  the fixes Sekisho needs (section 3, D310).

## 7. Architecture

```mermaid
flowchart TB
    subgraph clients["Developer machine or CI"]
        CLI["sekisho CLI<br/>login · use · token"]
        AG["Coding agents<br/>Claude Code, Codex, Gemini CLI, OpenCode,<br/>Copilot CLI, Pi, Qwen Code, Kilo CLI"]
    end
    subgraph sekisho["sekisho server (Rust, one binary)"]
        API["HTTP API + web UI"]
        AUTH["OAuth 2.1 server<br/>(federates through Dex)"]
        CTRL["Gateway controller<br/>(writes agentgateway config)"]
        HOOKS["Gateway hooks<br/>ext_authz · ext_proc · rate limit · token exchange"]
        CAT["Catalog sync"]
        TRC["Trace receiver (OTLP, optional)"]
    end
    AGW["agentgateway (patched fork, D310)"]
    PG[("PostgreSQL")]
    DEX["Dex<br/>local accounts + connectors"]
    IDP["External identity providers<br/>GitHub, Google, Entra, LDAP, OIDC"]
    GIT["Git repositories"]
    UP["Model providers, MCP servers, A2A agents"]

    CLI --> AUTH
    CLI --> API
    AUTH --> DEX
    DEX --> IDP
    AG -- "models, MCP, A2A" --> AGW
    AGW -- "hooks (gRPC/HTTP)" --> HOOKS
    AGW -- "OTLP traces" --> TRC
    CTRL -- "config, via gateway agent" --> AGW
    AGW --> UP
    CAT --> GIT
    API & AUTH & CTRL & HOOKS & CAT & TRC --- PG
```

**Components:**

- **sekisho server.** One Rust binary with these parts. It can run as several
  replicas, sharing PostgreSQL and invalidating caches through PostgreSQL
  `LISTEN/NOTIFY`.
  - **HTTP API and web UI:** everything the UI does is available through the
    API.
  - **OAuth 2.1 server:** sign-in for the CLI, the UI and MCP clients,
    federated through Dex.
  - **Gateway controller:** turns environments into agentgateway
    configuration.
  - **Gateway hooks:** the external services agentgateway calls during
    requests. They also write the audit's records of those requests (D355,
    section 9.11).
  - **Catalog sync:** reads catalogs from Git.
  - **A2A tools:** an MCP server, included in each environment's MCP
    endpoint, that relays each call to its A2A agent over A2A (section 9.8).
  - **Trace receiver:** takes agentgateway's OpenTelemetry traces, which
    only add detail to the audit; off unless configured (D349, D355).
- **sekisho CLI.** Part of the one `sekisho` binary. It signs the developer in, installs
  environments into coding tools, and acts as the coding tools' credential
  helper.
- **sekisho gateway agent** **(our call)**. A small mode of the server binary
  (`sekisho gateway-agent`) that runs next to each agentgateway instance. It
  streams configuration from the Sekisho API and writes agentgateway's local
  file atomically. This keeps the config-file approach while letting gateways
  scale on their own, and avoids Kubernetes ConfigMap propagation, which can
  take a minute or more.
- **agentgateway.** The data plane, at a pinned, tested version. Plans 1–4
  were built on v1.7.0 **(decided while planning)**. **v1.8.0** (2026-12-01)
  is the first release with the DNS fix for
  [#2810](https://github.com/agentgateway/agentgateway/issues/2810) (PRs #4302
  and #4304). **Plan 5's first task moves to v1.8.0 at once, before it is 14
  days old (decided, 2026-12-01, D246)**, because it also fixes MCP session
  flaws (section 11). That task keeps DNS answers for at most 5 s, and keeps
  Bedrock on Converse through agentgateway's
  `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE=true`: v1.8.0's native Bedrock
  endpoints need other IAM permissions and change which APIs reach which
  model **(our call, 2026-12-01, D250)**. **The pin is v1.8.1 instead
  (decided, 2026-12-06, D288)**, tagged the same day as v1.8.0. It changes
  none of the MCP, A2A, `extAuthz`, `ext_proc` or token-exchange code, and
  its config schema and price catalog are byte-identical to v1.8.0's, so
  facts read at v1.8.0 hold for it. Plan 5's Task 1 stays on v1.8.0 only
  if v1.8.1's image isn't published. **From 2026-12-08 the image is the
  patched fork's `1.8.1-1` (decided, D310), and from plan 5b's Task 2 its
  `1.8.1-2` (D331):** v1.8.1 with the config watch fix
  (agentgateway/agentgateway#4429), an MCP server's own address in `Host`,
  and upstream #4670 (the hybrid X25519MLKEM768 key exchange offered first).
  **From 2026-12-27 it is `1.8.1-3`**, which also reads an MCP target whole
  from one config (fork commit `3d250d1b`): see the exchange's binding in
  section 9.7. **From 2026-12-29 it is `1.8.1-4`**, with two more fixes:
  - upstream #4912 (`a67194a5`): serde_json 1.0.157, which closes
    RUSTSEC-2026-0650, and jsonwebtoken 12. Before it, nested JSON under
    `$serde_json::private::RawValue` ended the gateway's process, on model
    routes before the caller had signed in. #4912's google-cloud-auth 1.20
    fetches metadata tokens without `HTTP_PROXY` and follows no redirect;
  - **A model request with the JSON parser's reserved key is refused (our
    call, 2026-12-29, D392).** agentgateway keeps the fields it doesn't know
    in one JSON value. With the known ones taken out, that key could come
    first there, and the text under it became fields nobody had checked: a
    request approved for one model went on with a second `model` beside it.
    The gateway answers 400 to a request that holds the key at any depth
    once it is read. An object that starts with it is already read as the
    JSON in its text, the same for the check, the policies and the provider.
    Upstream has no fix (looked 2026-12-29), so this one stays with the fork.
- **Dex.** The sign-in layer behind Sekisho's OAuth server: local accounts and
  every external identity provider (section 9.1). It runs as its own
  container, managed by Sekisho through Dex's gRPC API.
- **PostgreSQL.** The only stateful dependency, shared by Sekisho and Dex
  (separate databases).

**Tech choices:** the web UI is a **React + TypeScript** single-page app
embedded in the server binary **(decided)**. It is the one non-Rust part.
Everything else is Rust: tokio, axum, tonic and prost (gRPC code generated from
agentgateway's own protos at the pinned version), and sqlx with PostgreSQL
migrations **(our call** on the libraries).

## 8. Concepts

| Concept | Meaning |
|---|---|
| **User** | A person, identified by the subject and email Dex reports (a local account or an external identity) |
| **Group** | A value of the groups claim Dex reports at each sign-in, or a Sekisho group, which local accounts and any other user can be added to (section 9.1) |
| **Role** | `admin`, `auditor` (reads the whole audit, and no admin route; D382) or neither in release 1. Admins and auditors are named by group in server config, or marked by an admin |
| **Provider** | A model provider (Anthropic, OpenAI, Bedrock, Azure, Gemini, or a custom OpenAI-compatible endpoint, set up by hand or from a host preset such as Scaleway or Together) with its key, held encrypted by Sekisho |
| **Model** | A provider model exposed through Sekisho, with prices (USD per million input and output tokens) |
| **Catalog source** | A Git repository Sekisho reads catalog entries from, pinned to a commit |
| **Catalog entry** | An MCP server, A2A agent, skill, plugin, prompt, instruction or toolkit that environments can use. It has an owner and is either active or quarantined |
| **Toolkit** | A catalog entry that names a reusable set of other entries (MCP servers with tool allow-lists, A2A agents, skills, plugins, prompts and instructions), such as a FinOps toolkit, so several environments can list one set (section 9.9) |
| **Environment** | One team's bundle: who may use it, which models (and the default ones), MCP servers (with tool allow-lists), A2A agents, skills, plugins, prompts, instructions and toolkits, plus budgets, a notice, labels and an owner |
| **Owner** | The user accountable for an environment, catalog entry or environment key (an agent's keys are owned by the agent). Every one has exactly one |
| **Agent** | A service account: an identity of its own, not a person, with its own keys, environment access, spend and budget. Users and groups are given Run, Call or Manage access to it (section 9.14) |
| **Session** | A signed-in user's short-lived token (Sekisho-issued JWT) and refresh token |
| **Environment key** | A long-lived API key owned by a user or an agent and scoped to one environment, or to part of it, for CI and automation |
| **Budget** | A spending limit over a window, in the install's display currency, on a person (per environment or across all), an agent (likewise), an environment (pooled) or a key |
| **MCP connection** | A user's stored OAuth credentials for one remote MCP server |
| **Audit event** | A record of a model call, MCP call, call to an agent, access decision, account event (D274) or admin change |

## 9. Functional requirements

### 9.1 Sign-in and identity

- **Sign-in methods (decided: local accounts are required):**
  - **Local accounts**, so teams switching from Obot's local accounts can move
    without an identity provider.
  - **GitHub, GitLab, Google, Microsoft Entra, LDAP and Active Directory,
    and any OIDC provider** (Okta, Keycloak, Auth0 and others).
  - **No SAML in release 1 (decided, 2026-11-14, after plan 2's end-to-end
    work).** Dex v2.46.1 gives a sign-in no refresh token when its connector
    can't refresh, and its SAML connector can't, so a SAML sign-in could
    never be checked again at the identity provider; Sekisho, which
    re-checks every refresh at Dex, refuses it. Identity providers connect
    through OIDC instead: every major one (Entra, Okta, OneLogin, Google,
    Keycloak, ADFS) offers it. Obot has no SAML either; ACH lets SAML users
    in and ends their sessions at the first refresh.
  - Several methods can be on at once, for example local accounts plus
    GitHub, with a chooser on the sign-in page. Every method is available
    without registration or a licence key.
- **Dex is Sekisho's built-in sign-in layer (our call).** Sekisho always runs
  [Dex](https://github.com/dexidp/dex) (Apache-2.0, v2.46.1 at the time of
  writing) next to it and uses it as its only upstream identity provider:
  - Dex's connectors provide every method above. Its GitHub connector turns
    organisation and team membership into groups.
  - Local accounts are Dex's password database. Sekisho never stores
    passwords; Dex also offers MFA for local accounts.
  - Sekisho manages Dex through Dex's gRPC API. Admins create, reset and delete
    local accounts and configure connectors from Sekisho's UI, never by editing
    Dex's files.
  - Dex keeps its data in its own database on Sekisho's PostgreSQL server, so
    nothing new needs to be stateful.
  - ACH uses the same pattern (Dex in front, ACH as the OAuth server), so its
    lessons apply.
- **Local account lifecycle:**
  - An admin invites a person by email, and Sekisho shows a one-time setup link
    (no email sending in release 1).
  - The person sets their password on Sekisho's page, and Sekisho passes it to
    Dex.
  - Admins can reset a password, which issues a new setup link, and disable or
    delete an account.
  - The first admin is created at install time from a bootstrap secret.
  - **Details (our calls, 2026-11-12, plan 2).** The bootstrap token
    creates the first admin's local account on Sekisho's `/setup` page and
    works only until then; the admin API takes admins' session tokens, as
    Obot turns its bootstrap token off once an owner exists. An operator
    who has lost every admin runs `sekisho admin-link --email <address>`
    on the server, which prints a one-time setup link for a local admin
    account. Setup links work once and for 7 days, and are stored hashed.
    A link is held from check to use, let go only for its first record
    (D411, section 9.11), so a second submission waits and
    finds it used, and disabling an account deletes its unused links; one
    bootstrap token is checked at a time per replica, a wrong one keeps the
    check busy for a second, and a try meanwhile is answered 429 at once
    (our calls, 2026-11-14, after plan 2's independent review).
    **Passwords (decided, 2026-11-14, following NIST SP 800-63B-4 for a
    password that is the only factor; MFA for local accounts comes with
    plan 8):** at least 15 characters and at most 72 bytes (bcrypt's limit,
    which Dex imposes), and refused when easy to guess: a common or breached
    password, a keyboard pattern, a repetition or sequence, or one built
    from the account's email or name or from Sekisho's name. There are no
    composition rules. Sekisho judges a password with zxcvbn, which must
    estimate more than 10^10 guesses (its top score, 4) with those words as
    context **(our call: a score of 3 let `Password1234567!` and a name
    with a year through)**.
    Sekisho hashes passwords with bcrypt at cost 12 and passes only the
    hash to Dex. Resetting a password removes the old one at once and ends
    the person's sessions.
- **Groups:** groups for GitHub, LDAP and OIDC users come from Dex's
  groups claim. Local accounts have no groups in Dex, so Sekisho keeps group
  membership for them itself, edited in the UI. **Sekisho groups can hold
  any user**, local or not (our call, 2026-11-12, plan 2): a person's
  groups are the identity provider's, from their latest sign-in or refresh,
  plus the Sekisho groups they're in. Sekisho group names follow the rules
  for environment names, so they can't look like a GitHub team
  (`org:team`).
- **An identity provider's groups are named after its connector (decided,
  2026-11-14, after plan 2's independent review):** `github/acme:platform`,
  `gitlab/acme/ops`, that is `<connector>/<group>`. Neither a connector's ID
  nor a Sekisho group's name holds a `/`, so an identity provider's group can
  never stand in for a Sekisho group, or for another connector's group of
  the same name. Before, anyone able to create a GitLab or GitHub group named
  after an admin group became an admin through a connector with no group
  allow-list. Environments' access groups and `SEKISHO_ADMIN_GROUPS` name a
  Sekisho group or `<connector>/<group>`; anything else is refused. Obot
  prefixes each auth provider's groups the same way and refuses groups
  outside the prefix (`pkg/auth/group.go` at `8443600ab`); ACH matches bare
  group names from any connector (`sso_admin.go` at `f3e9348`).
- **Admins and access (our calls, 2026-11-12, plan 2).** Admins are the
  users an admin marks, plus members of the groups named in
  `SEKISHO_ADMIN_GROUPS`; Sekisho reads both live, not from the token, so a
  change applies at the next request. A person may use an environment when
  one of their groups is among its access groups. Admins have no implicit
  access to environments, and an environment with no access groups is
  usable by nobody.
- **Auditors (decided, 2026-12-27, D382; replaces D360's "no auditor
  role in release 1").** A person who reads the whole audit, exports
  included, with the least access that auditing needs: no admin route, not
  even to read. In everything else they are an ordinary person. Like an
  admin, they hold the role by a mark or by a group named in
  `SEKISHO_AUDITOR_GROUPS`, both read live. **Details (our calls):** only
  an admin sets the mark; an agent never is an auditor; the role ends at
  the next request, and cuts an export that is running. Records hold names
  and the states before and after a change, so an auditor needs no list of
  users or environments. It gives the separation of duties that NIST
  SP 800-53 AU-9(6) and PCI DSS 10.3.1 describe. Obot's Auditor also reads
  users, groups, servers and settings; ACH has the role on its roadmap.
- Sekisho is an **OAuth 2.1 authorisation server** for its own clients (UI, CLI,
  MCP clients) and signs its own tokens; Dex sits only behind it.
- Grants: authorisation code with PKCE for the UI and CLI, the RFC 8628 device
  grant for headless machines (`sekisho login --device`), and refresh
  tokens. Each refresh is re-checked with Dex, and through it with the external
  identity provider; if either refuses, all the user's sessions end (Dex
  v2.46.1 can't pass on the identity provider's refusal; see "What Dex
  v2.46.1 lets the check see" below).
- Sekisho issues short-lived access tokens (JWT, 1 hour **(our call)**) signed
  with a key it rotates without a restart. On model routes they are checked
  by Sekisho's `extAuthz` hook, as environment keys are, not by
  agentgateway's `jwtAuth` **(our call, 2026-11-12, plan 2)**: the hook
  holds the keys, and in agentgateway v1.7.0 `jwtAuth`'s `optional` mode
  refuses a `sek_` key sent in the same header, its `permissive` mode adds
  no check, and by default it removes the token the stream hook reads. MCP
  routes are checked the same way (below, D251).
- **Sessions (our calls, 2026-11-12, plan 2).**
  - Access tokens are ES384 JWTs naming the user and the session
    **(decided, 2026-12-12, D327; Ed25519 (EdDSA) until plan 5b's first
    task)**, each key recording its algorithm, the switch made by a
    rotation: the first `serve` after the upgrade rotates out an unretired
    key whose algorithm isn't ES384, as a forced rotation does, so the
    ES384 key signs a minute later and the Ed25519 key stays published 65
    minutes after that. **How (our
    calls, 2026-12-14, D343):** `jsonwebtoken` with `p384`, 12.0.0 and
    0.14.0 since 2026-12-30 (11.1.0 and 0.13.1 before);
    the algorithm comes from the stored key, never from a token's header;
    ES384 cost about 1.7 ms to sign and 1.1 ms to verify against 40 µs for
    EdDSA (11.1.0 and 0.13.1; beside them on a busy machine, the new versions
    signed in a third to a half of the time and verified in about 70%), so the hooks keep a bounded cache of verified tokens (10,000
    entries); every replica must be upgraded before the first ES384 key
    exists, since an older binary can't read it; and an agent that pinned
    `EdDSA` for caller tokens must change at the switch (the docs say so).
    Signing keys are kept sealed in PostgreSQL and rotate every 30 days, and
    on demand by an admin. A new key is published a minute before it signs,
    so every replica knows it first; a retired key stays published for an
    hour and five minutes, until its last token has expired.
  - Refresh tokens rotate on every use and are stored hashed. A session ends
    after 30 days without a refresh, as in ACH, and **at the latest 7 days
    after sign-in (decided, 2026-12-21, D353; M4 of the agents-standards
    comparison):** an absolute lifetime, settable from 1 hour to 30 days,
    fixed at sign-in and never moved by a refresh, so the idle limit is the
    shorter of 30 days and the absolute end (SP 800-63B-4 §2.1.3, ASVS
    7.3.2). It bounds MCP clients' refresh tokens and `--as` tokens too.
    Dex's `expiry.refreshTokens.absoluteLifetime` must be at least as long,
    and a Dex refusal means "sign in again". **How (our call, plan 6
    2026-12-21, amended 2026-12-26 before it was built, D366):**
    `sessions.absolute_expires_at` is a session's only end: while the limit
    can't pass 30 days, it is the idle limit too. An unused session gets no
    shorter limit of its own **(decided, 2026-12-26, D353)**. Sessions that exist at the
    upgrade get `created_at` plus 7 days, so some end at once (the docs say
    so). An access token's expiry never passes it, nor does the lifetime
    the client is told, so the hooks enforce it on every request. A task of
    its own ends sessions past it every minute, which cuts streams and calls
    still running within about a minute; each is recorded as `session.ended`
    with `absolute_limit`, and no key or connected account is touched. An
    admin sets the limit in whole hours, for sessions opened afterwards.
    Dex's `absoluteLifetime` and `validIfNotUsedFor` stay unset, which is no
    limit: Dex counts from the last sign-in, and the daily check of key
    owners uses the same Dex token, so a value there would also make their
    keys, and the agents' keys they made, invalid and delete their connected
    accounts. A refresh token presented
    again after its rotation ends the session, unless it comes within 10 s
    (two processes refreshing at once), when it is only refused. A reused
    code ends the session it issued (RFC 6749 section 4.1.2), even one still
    being issued. Ended sessions, and used or expired setup links,
    are purged after a week, hourly, with expired authorisation requests,
    codes and device codes (our calls, 2026-11-14, after plan 2's
    independent review; Obot purges its expired sessions hourly too).
  - Dex keeps one refresh token per user and client (its offline sessions,
    checked in v2.46.1's source), so a second sign-in would cut the first
    session off at its next refresh. Sekisho therefore keeps **one Dex
    refresh token per user**, shared by all their sessions, and replays it
    under a row lock, on a task the client can't cancel, as ACH learned to.
    Dex refusing it ends every session of the user; Dex unreachable answers
    503 and the session stays.
  - **Lost answers and lock order (our calls, 2026-11-14, after plan 2's
    independent review).** Dex may rotate its token and then lose the answer
    (a dropped connection, or Sekisho's 10 s wait running out), and later
    refuse the old token. So Sekisho asks again at once with the same token:
    within Dex's reuse interval Dex hands back the token it rotated to,
    without asking the identity provider. Sekisho's Dex runs with
    `reuseInterval: 30s` (Dex's default is off), longer than the wait; Dex's
    refresh tokens never leave Sekisho, so the longer window gives nothing
    away. A refresh holds its session's row while Dex answers, and
    disabling, offboarding and refusals lock the person's row before their
    sessions, so a refresh stores what Dex said about the person only after
    letting its session go; a refusal recorded meanwhile, by a later check or a
    connector's deletion, stands (D398). As a backstop for any such wait, every
    database connection ends a transaction left idle for 60 s and a lock
    waited on for 30 s (migrations excepted), and the pool's size is
    `SEKISHO_DATABASE_MAX_CONNECTIONS`, 20 by default (our call,
    2026-11-14); ACH fixes its pool at 10 with no limits.
  - **A refusal waits for sign-ins in flight (our call, 2027-01-01, D398).**
    Dex v2.46.1 deletes a person's old refresh token during the code exchange,
    before it answers, and gives a replaced token the same `invalid_grant` as a
    revoked one; RFC 6749 section 5.2 gives `invalid_grant` no finer meaning.
    So a refresh, or the daily check, that met Dex's refusal while
    that person's sign-in hadn't stored its token yet ended all their sessions,
    made their keys `invalid` and removed their connected accounts. Now every
    sign-in writes a row in `dex_exchanges` before it asks Dex and deletes it
    after the new token is stored. On a refusal, the re-check waits for the
    rows there at that moment (Dex hasn't said whose they are), each for 15 s
    at most, by PostgreSQL's clock, then reads the token again. With none
    there, a real refusal waits for nothing. A refresh holds its session's row,
    so it waits 5 s at most and then answers 503, as it does when more than 20 s
    have passed before Dex could be asked. Recording the refusal compares: if
    the token was stored again, or the person signed in or was confirmed since
    the refused one was shown to Dex, nothing ends; the daily check asks Dex
    once more, and a refresh answers 503 and its token still works. ACH
    (`9881c9c`) and Obot (`ad06e34`, for its MCP grants) compare too; ACH has
    the same gap before the save, but there a plain `invalid_grant` ends no
    session. Here it stays a refusal (the owner, 2026-11-12, below). Not
    covered: a sign-in that fails after Dex replaced the token (an answer lost
    or over 10 s, a database error, a replica that stopped), which still costs
    the person their older sessions; one that takes over 15 s; two sign-ins of
    one person at once, stored in the other order than Dex made them; and
    replicas of an older version.
  - Environment keys never refresh, so a person the identity provider
    dropped would keep working keys. A **daily check at Dex** replays the
    Dex refresh token of every user who owns an active environment key, as
    ACH's sweep does, or who made an agent's key that is still active (D336);
    a refusal ends their sessions and makes their keys, and the agents' keys
    they made, `invalid` (section 9.5) until they sign in again, within 7 days (D409).
    Every connector
    Sekisho offers asks the identity provider again at a refresh (SAML's
    couldn't, which is why release 1 has none). Deleting a connector treats
    the people who signed in through it as refused there: their sessions end
    and their keys are `invalid` until they sign in another way, within 7 days
    (D409; our call, 2026-11-14). Deleting it again does this too when Dex no longer has the
    connector but some of them still have access, because the first deletion
    got no answer or failed after Dex's (our call, 2026-12-25).
  - **What Dex v2.46.1 lets the check see (decided, 2026-11-12, after plan
    2's Dex tests).** Dex v2.46.1 answers a connector's refusal at refresh
    (a deleted local password, a person the identity provider dropped) with
    HTTP 500 and no description, the same answer as for its own failures.
    Sekisho treats every 500 as Dex being unavailable, as ACH does: it never
    ends a session or makes a key invalid. Only a 400 `invalid_grant` is a
    refusal, so with v2.46.1 the daily check catches only dead Dex tokens
    (revoked, replaced or expired), and a person who leaves is removed by
    offboarding in Sekisho. Dex's `master` returns `invalid_grant` for an
    upstream refusal (dexidp/dex#5132, with the connectors' #5142 and
    #5144); once a Dex release has it, the check catches leavers with no
    change to Sekisho. A 401 from Dex (a wrong client secret) is also
    unavailable, never the person's refusal.
  - A user is matched by Dex's subject, or, for a local account, by the Dex
    user ID Sekisho gave it (from Dex's `federated:id` claims). Sign-in
    never links accounts by email, as in Obot, so a GitHub user with a
    local admin's email doesn't become that admin. Emails aren't unique
    among users.
  - Dex's experimental `sessions_enabled` stays off: Sekisho ends a
    person's Dex sign-in by revoking their Dex refresh token
    (`RevokeRefresh`, which needs no flag), so only `api_connectors_crud`
    is turned on.
  - Sekisho registers itself as a client of Dex through Dex's gRPC API at
    start-up, with a secret it keeps sealed, so Dex's config file holds no
    Sekisho secret.
  - Browsers reach Dex at its issuer URL; Sekisho reaches it over the
    private network, by HTTP and gRPC. Dex's gRPC port is never published
    (plan 8's chart adds mutual TLS).
  - Authorisation codes last 60 s and need PKCE with `S256`. Device codes
    last 10 minutes, with 5 s polling, and user codes are 8 letters from 20
    consonants, as in ACH. The CLI's client, `sekisho-cli`, is
    pre-registered with loopback redirects (`127.0.0.1` and `[::1]`, any
    port) and the device grant; the web UI's client comes with plan 7, and
    MCP clients with plan 5.
  - **Limits per client address (decided, 2027-01-01, D404, issue #63).**
    New device codes: 200, then 1 every 3 s, every request. The token
    endpoint: 300, then 1 a second, failures only, so polling as told
    (`authorization_pending`), success and 5xx are free however large the
    office. Wrong user codes: 30, then 1 every 30 s, at the code page and
    at its confirmation. An IPv6 address counts as its /64, for
    registration too, as refusals collapse (D359). Per replica, in memory,
    by the limiter of D253.
    How **(our calls)**:
    - The slot is taken before the work and given back unless the request
      failed, so parallel guesses don't overshoot, and more than 300 token
      requests of one address in the same moment get 429 too. A client that
      hangs up gets it back. The work isn't finished without the client
      instead: that would rotate a refresh token nobody receives.
    - A 429 is neither recorded, an exception to D359, nor logged: the
      refusals that used up the limit are recorded.
    - Free 5xx answers include the 503 for a client metadata document that
      can't be fetched, so these fetches aren't limited here, as they aren't
      at `/oauth/authorize`. `/oauth/revoke` has no limit either.
    - The code is typed before sign-in, so the address is all there is to
      count by. Past the limit right codes are refused too, or a guess would
      still show that it is right. 50 guesses in a code's 10 minutes are
      2^-28.9 for one waiting code; RFC 8628 section 5.1's example aims at
      2^-32, which no limit reaches with 1,000 codes waiting. What a guess
      wins is a victim's device signed in to the guesser's own account.
      There is no total per replica: about 30 addresses could use up 1 a
      second and keep everyone from signing in a device.
    - 429 carries `slow_down` for a device's poll, since RFC 8628 section 3.5
      makes clients stop at any other error, and `temporarily_unavailable`
      elsewhere, which the MCP TypeScript SDK and rmcp take as passing.
    - ACH limits none of these (`9f72ecb4`). Obot has one limit of 100 a
      second per address (`ad06e3400`). Auth0 limits new codes to 5 a second
      per address.
- Authorisation responses carry `iss` (RFC 9207) **(decided)**. Clients on
  the 2026-07-28 MCP specification must check it, and the specification asks
  authorisation servers to send it. The CLI refuses an answer without it, as
  section 2.4 asks, since Sekisho's metadata says it is sent.
- **MCP clients sign in themselves.** Each environment's MCP endpoint
  publishes protected-resource metadata (RFC 9728), which the gateway
  answers for any well-formed name, pointing at Sekisho, which serves
  authorisation-server metadata (RFC 8414), at the root and, when
  `SEKISHO_PUBLIC_URL` has a path, also at the path-inserted URL of RFC
  8414 section 3.1 (our call, 2026-11-14). So Claude Code and other MCP
  clients can sign in natively. Clients register in one of three ways, in the
  order the 2026-07-28 MCP specification tries them:
  - **Pre-registered clients** **(decided)**. Sekisho ships a client
    registration for each release 1 coding tool. Where a tool's MCP config
    accepts a client ID, `sekisho use` writes it there **(our call)**; other
    tools fall back to the next two. Which tools accept one is part of
    risk 3.
  - **Client ID Metadata Documents** (CIMD), which the MCP specification
    prefers from its 2025-11-25 revision **(our call)**. The metadata URL comes
    from the client, so Sekisho fetches it only over `https`, never from a
    private, link-local or loopback address, with a size limit and a timeout.
  - **Dynamic client registration**, rate-limited.

  Redirect URIs are limited to loopback unless an admin allows a host.
- **How MCP sign-in works (our calls, 2026-12-01, plan 5; revised that
  day** after reading ACH `97dabcd`, Obot `508b6443d` and the MCP
  2026-07-28 specification,
  `.private/research/mcp-a2a-ach-obot-standards.md`**):**
  - **`extAuthz` signs in MCP requests, not agentgateway's
    `mcpAuthentication` (D251)**, which can't also take `sek_` keys, as
    `jwtAuth` can't. Its 401 carries `WWW-Authenticate` with
    `resource_metadata`, built from the path alone, so known and unknown
    environments answer alike. ACH answers any well-formed name too. As
    MCP requires, a request whose `Origin` isn't the gateway's is
    refused, also alike for both **(D282)**.
  - **An MCP client's token works on one environment's MCP endpoint and
    nowhere else (D252).** The client must name the endpoint as `resource`
    (RFC 8707), and it becomes the token's `aud`. Until plan 5 every
    access token had `aud: sekisho`, so any client that could register
    would have had one for the admin API. The API, the model routes and
    the A2A routes refuse these tokens. MCP requires a server to take
    only tokens issued for it, so the endpoint also refuses the CLI's
    tokens. It takes its own tokens and environment keys, and the CLI
    can exchange its token for the endpoint's own (D281). Access to the
    environment is checked again at the code exchange and at each
    refresh, as in Obot.
  - **Registration (D253).** Each release 1 tool has a pre-registered
    client, `sekisho-<tool>`. A CIMD document is at most 5 KiB, fetched
    within 5 s over `https`, never from a private address and without
    redirects, and cached for 5 minutes to 24 hours. Admins can limit
    which hosts they come from. Dynamic registration, which MCP has
    deprecated, stays for clients that support nothing better. It takes
    public clients only, with limits like ACH's, which come from real
    rollouts: 1 request per 10 s per address, an IPv6 one's /64 since
    D404 (bursts of 80), and 1 valid request per 5 s per replica
    (bursts of 300). There is no limit on the total, which anyone
    could fill to lock everyone out. Unused
    clients are removed after 24 hours, and admins can turn
    registration off. Redirects match exactly, except for a loopback
    port (RFC 8252). A pre-registered client lists the exact URIs its
    tool uses. Admins can allow `https` hosts.
  - **A client's address (D277)** comes from `X-Forwarded-For` only
    through proxies in `SEKISHO_TRUSTED_PROXIES` (none by default),
    reading from the right. ACH uses the first value, which a client can
    fake. Obot uses the last, which is right behind only one proxy.
  - **Every MCP sign-in has a consent page (D254)**, pre-registered
    clients included, because other programs can use their public IDs. It
    names the client, the redirect's host, the environment and the
    person, and warns when every redirect is local. **Approval comes
    first,** as MCP requires and Obot does. Then a second page lists the
    servers that need a personal sign-in, with the scopes Sekisho will
    ask for. The client gets its code only after that page.
- Groups come from a configurable claim at each sign-in. Access changes apply
  at the next sign-in or refresh. With Dex in front, the claim is configured
  per connector in Dex (`claimMapping`), and Sekisho reads Dex's `groups`
  claim (our call, 2026-11-12, plan 2). Changes to Sekisho groups and admin
  marks apply at once.
- Offboarding: an admin can end all of a person's sessions (in Sekisho and in
  Dex) and revoke all their environment keys in one action. The same action
  hands the environments and catalog entries the person owns over to a new
  owner the admin chooses **(decided)**. Nothing is left without an owner:
  Sekisho won't complete the offboarding until each item has a new one
  **(our call)**. **Details (our calls, 2026-11-12, plan 2):** the action
  also disables the person; everything they own goes to one new owner, an
  enabled user other than them; Sekisho's part completes even when Dex is
  down, and the answer says whether Dex's refresh token was revoked. Users
  are disabled, never deleted, in release 1, so owners and spend history
  keep their person. Deleting a local account deletes its Dex password and
  disables the user.

### 9.2 Environments

- **Fields:** name, description, notice, owner, labels, access groups, models,
  default models, MCP servers (each with an optional tool allow-list), A2A
  agents, skills, plugins, prompts, instructions (in order; section 9.9,
  "Instructions"), toolkits and budgets. An environment
  delivers its own entries and every entry of its toolkits, each once
  (section 9.9, "Toolkits"). Catalog entries are referenced
  by name, or by `name@source`. The owner defaults to the user who created the
  environment **(our call)**. A bare name must be unique among its kind's
  entries; when two sources share it, the environment says which with
  `name@source`. Skills and local MCP servers never share one, since
  their names are unique across the install (section 9.9, D217). A saved reference stays bound to the entry it named, so a
  source added later can't change what an environment delivers **(our
  call, 2026-11-17)**.
  An MCP server an environment lists can also narrow the OAuth scopes its
  entry allows: `{server, tools, scopes}`. Toolkits can't, so to narrow a
  toolkit's server the environment lists it too **(our call, 2026-12-01,
  D271)**.
- **Default models (decided, 2026-11-10).** Without one, each coding tool
  starts on its own default model, which the environment may not allow, so
  its first request is refused. An environment therefore has a default model
  for each API format it serves (Anthropic, OpenAI, Gemini), chosen from its
  own models. Where it names none, the first of its models in that format is
  the default, so environments made before this field, and the first-hour
  story (section 2), need nothing extra **(our call)**. From plan 1d, when an
  environment chooses a provider by model (section 9.3), "in that format"
  means a model that format can reach **(our call, 2026-11-13)**: for the
  OpenAI format, a model that both Chat Completions and the Responses API
  reach, since Codex sends Responses and agentgateway can't translate
  Responses to Anthropic Messages **(our call, 2026-11-15)**. It may also name a
  small model, for
  tools that call one in the background, as Claude Code does; without one,
  the default model is used for that too **(our call)**. `sekisho use` writes
  both (section 9.10). A default model named for a format must be one of
  the environment's models that the format reaches, and the small model one
  of its models; the API answers each format's default as named or as it
  falls back, with none for a format no listed model reaches **(our call,
  2026-11-17)**.
- **Labels (decided, 2026-11-10).** Free-form key–value pairs, such as
  `cost-centre: 4711`. Spend exports carry them, so FinOps tools can show
  spend by cost centre without a report in Sekisho (section 9.6). Their
  syntax and limits are settled in plan 3 **(our call)**: at most 32 per
  environment; a key is 1–63 lowercase letters, digits, `.`, `_` or `-`,
  starting and ending with a letter or digit, and keys starting with
  `sekisho` are reserved for the dimensions Sekisho adds itself (section
  9.6); a value is 1–256 characters with no control characters and no
  space at either end; in YAML a number or `true` is read as its text, so
  `cost-centre: 4711` works **(our call, 2026-11-17**, so labels fit AWS's
  and Azure's tag limits and FOCUS's `Tags`**)**.
- **Format:** the API's JSON is defined in plan 1, and the YAML format (for Git
  mode and export) in plan 3. Both are versioned `sekisho/v1alpha1`. The early
  `environment-spec.md` draft belongs to the superseded compiler design and is
  not the format. The YAML has the JSON's fields, snake_case, plus
  `kind: Environment`, so `sekisho check` can find environment files. The
  owner and budgets stay in Sekisho's API, also in Git mode: owners because
  Git can't name Sekisho users reliably (as for catalog entries, section
  9.9), budgets because they change often and also belong to people and
  keys **(our call, 2026-11-17)**.
- **Editing:** in the UI, or as YAML through the API.
- **Git mode (optional, per install):** environments live in a Git repository.
  The UI shows them read-only, and its "edit" button opens a pull request
  against that repository with the changed YAML (GitHub in release 1
  **(our call)**). Sekisho applies the repository's default branch when it
  changes. How it works **(our call, 2026-11-17)**; neither ACH nor Obot
  opens pull requests (ACH's GitOps is Kubernetes objects applied by Argo
  CD or Flux, which win over drafts made in its UI):
  - the repository is a catalog source of kind `environments`, one per
    install, read like any source (section 9.9) and checked for a new
    commit every minute;
  - every new commit is applied at once, with no apply step: the pull
    request was the review. Each file is validated as a save would be; a
    file that fails keeps its environment as it was, and the sync result
    says why;
  - a sync never deletes an environment. One whose file is gone is listed
    in the sync result, and an admin deletes it through the API, with its
    keys and budgets, which only that delete removes;
  - an environment new in Git is owned by the admin who turned Git mode
    on, until an admin names another owner;
  - "edit" sends the changed YAML to Sekisho, which opens the pull request
    through GitHub's REST API (version `2026-03-10`) with a token Sekisho
    holds, needing contents and pull-request write on that repository, and
    names the admin who proposed it in the pull request. GitHub Enterprise
    Server works through its API URL;
  - while Git mode is on, the API refuses to create or replace
    environments, and to delete one that is in the repository; an
    environment's owner still changes through the API.
- **Validation before saving:** every referenced model and catalog entry
  exists, every skill and plugin is pinned to a commit or tag, names are
  unique, and budgets are valid. Errors are shown per field. Every entry
  comes from a synced commit, so it is pinned; a quarantined entry, or one
  gone from its source, can't be added, though an environment that already
  lists it keeps it **(our call, 2026-11-17)**.
- **Status:** each environment shows whether its gateway configuration is live,
  and why not when it isn't.

### 9.3 Models and providers

- Admins add providers with their keys. Keys are encrypted at rest and only ever
  sent to agentgateway's configuration.
- Each model carries prices. agentgateway's price catalog for known models is
  the default; admins can override or add models. An OpenAI-compatible
  provider's models must have prices **(our call)**: the catalog has none
  for them, so their spend would be recorded as zero. From plan 1d, a
  provider with a catalog key (from a host preset, or set by hand) is
  priced by the catalog for the models agentgateway knows under that key,
  so only its other models need prices **(our call, 2026-11-13)**.
- **Prices (decided, 2026-11-11; plan 1c).** Recorded spend stays close to
  the provider's bill. An admin's price for a model has four parts, each in
  USD per million tokens: input, output, cache read and cache write
  (`input_price`, `output_price`, `cache_read_price`, `cache_write_price`).
  The admin's prices win over agentgateway's catalog, whatever model name
  the provider reports back: agentgateway prices by the reported name first,
  so a price for `gpt-4o` would otherwise lose to the catalog's price for
  `gpt-4o-2024-08-06`. Where an admin sets only input and output, the
  provider's usual ratios fill in the cache prices: Anthropic-format models
  (Anthropic, and Claude on Bedrock and Azure) read cache at 0.1 times the
  input price and write it at 1.25 times; OpenAI-format models read at 0.5
  times and write at the input price; Gemini-format models read at 0.25
  times and write at the input price **(our call)**. Gemini 4 models read
  at 0.05 times and write at 1.25 times, from plan 6b **(decided,
  2026-12-12, D328)**: Google's AI Studio changelog of 2026-12-11 gives
  those rates from 2027-01-12 (0.05 already today), so 0.25 overcharges
  their reads five times. Gemini 4 means a model ID starting with
  `gemini-4`; older Gemini models keep 0.25 and 1 **(our call)**. A
  project that opts out of the new write rate sets the model's cache write
  price by hand; the docs say so **(our call)**. Plan 6b also checks how
  Gemini's usage reports cache writes once they're billed: agentgateway
  v1.8.1 reads only `cachedContentTokenCount`, so written tokens are
  charged as plain input until the fork or upstream reads a write count
  **(our call)**. From plan 1d, when
  providers no longer have a route format, these follow the model: Claude
  on Bedrock (an ID containing `anthropic.claude`) and on Azure (a
  deployment name starting with `claude`) takes the Anthropic ratios, and
  every other Bedrock and Azure model the OpenAI ones, matched as
  agentgateway matches them **(our call, 2026-11-15)**. An OpenAI-compatible
  provider's cache prices default to its input price instead: how a rented
  host bills cached tokens can't be assumed, and one that reports cached
  tokens but bills them in full would otherwise be undercharged by half
  **(our call, 2026-11-13)**. Prices don't vary by time of day. DeepSeek
  halves its prices off-peak and agentgateway's catalog holds the off-peak
  price, so an admin who wants an upper bound sets the peak price; the docs
  say so **(our call, 2026-11-13)**. Cache prices are
  optional and only accepted with input and output prices **(our call)**.
  A model without an admin price is priced by agentgateway's catalog, as
  before. To price estimates (section 9.6) for such a model, Sekisho keeps
  its own copy of agentgateway's catalog, updated whenever the agentgateway
  pin moves **(our call)**.
- **Long-context and service-tier rates (decided, 2026-12-03, D285; plan
  6b).** Many providers charge more for a request whose context passes a
  threshold, or that runs in a faster service tier. agentgateway v1.8.0's
  catalog gives 132 models context tiers (`contextOver`): Claude Haiku 5.5
  costs five times its base rates over 100,000 tokens, GPT-5.5 twice its
  input rate over 272,000. It also gives service tiers, such as Claude Opus
  5.5's fast mode at twice its rates. agentgateway prices the whole request
  at the tier's rates (`effective_rates`), and from v1.8.0 reads
  Anthropic's fast mode from `usage.speed`. Flat admin prices missed both,
  so a long or fast request was charged the base rate; plan 1c's review had
  set this aside as our call. Now an admin's prices follow the catalog's
  tiers by default: where the catalog knows the model under the provider's
  catalog key, each tier's rates are the admin's prices times the
  catalog's ratio for that part, and a part the tier leaves out keeps the
  admin's price, so a negotiated discount carries over to the tiers. An
  admin may instead give a model tiers of its own, in agentgateway's shape
  (`contextOver`, `serviceTier` and the four prices), which replace the
  catalog's for that model. A request's context is counted as agentgateway
  counts it **(our call, 2026-12-03)**. Obot prices tiers through Bifrost
  (`tieredInputRate`, read at `7424fe114`); ACH leaves pricing to LiteLLM.
  Research: `.private/research/agent-harness-policies.md`.
- Admins rotate a provider's key, or change its base URL, in place
  (`PATCH /api/v1/providers/{name}`). Its models and environments keep using
  it, and the gateway configuration is re-rendered. A provider's name and
  kind never change **(our call)**. A change to where a provider's requests
  go (its base URL, Bedrock region or Azure endpoint) must carry its
  credential again, so a stored secret can't be redirected to another
  server, as in Obot **(our call, 2026-11-10)**.
- **Bedrock and Azure providers (decided, 2026-11-10; plan 1b).**
  - Until plan 1d, a Bedrock provider serves either the Anthropic route
    (Claude Code) or the OpenAI route (Codex and others), chosen per
    provider when it is added; agentgateway translates both into Bedrock's
    Converse API. To use Bedrock for both, an admin adds two providers with
    the same credentials.
  - Until plan 1d, an Azure provider serves the OpenAI route, from an Azure
    OpenAI or a Foundry resource, or the Anthropic route, for Claude models
    on Foundry, chosen per provider like Bedrock's (decided, 2026-11-10).
  - **From plan 1d, one Bedrock or Azure provider serves every coding tool**
    **(decided, 2026-11-13)**. The route choice existed only because of the
    one-provider-per-format limit, which plan 1d lifts (below).
    agentgateway picks the cloud's API per model, as it already does:
    Bedrock's Converse or its OpenAI- and Anthropic-compatible Mantle
    endpoint, and Foundry's Anthropic API for Claude deployments, which
    the Responses API can't reach (section 9.4). Claude on
    Foundry needs an Entra credential (the gateway's cloud identity or a
    service principal), since Foundry takes Claude API keys only in a header
    agentgateway's Azure provider can't send, and its models are deployment
    names starting with `claude`. An Azure provider is set up
    by the endpoint URL the Azure portal shows
    (`https://<resource>.openai.azure.com`, or a Foundry project's
    `https://<resource>.services.ai.azure.com/api/projects/<project>`), as in
    Obot **(our call)**.
  - Credentials: an API key, as for every provider; for Bedrock, IAM access
    keys, which agentgateway signs requests with; or the gateway's own cloud
    identity (an IAM role, or an Azure managed or workload identity), so
    Sekisho stores no secret at all. For Azure, an Entra service principal
    (tenant ID, client ID and client secret) works too, as in Obot (decided,
    2026-11-10).
  - The gateway's cloud identity, AWS access keys and Entra service
    principals only go to AWS or Azure hosts: a base URL for such a provider must be on AWS's or Azure's own
    domains. Otherwise agentgateway would send the gateway's temporary
    credentials (an AWS session token, an Entra token) wherever the URL
    points; Obot limits its own identity the same way **(our call)**.
  - **Provider addresses (decided, 2026-11-10).** A provider's base URL is
    checked when it is saved, as in Obot: its host is resolved; loopback and
    private network addresses are allowed only when the provider's
    `allow_private_network` setting is on; link-local, unspecified and cloud
    metadata addresses never are (the ranges: section 10, "Which addresses").
    The check runs only at save time, since
    agentgateway makes the connection, so plan 8's Helm chart also blocks
    cloud metadata addresses from agentgateway. A base URL with a user
    name, password, query or fragment is refused, since agentgateway
    v1.7.0 refuses such a `baseUrl` when it loads the config file, which
    would hold back every environment's changes **(our call, 2026-11-15)**.
  - Refusing built-in-provider models that agentgateway's catalog can't price
    is plan 6b's (D367). Azure deployment names are rarely in that catalog, so
    until then admins give Azure models their prices.
  - A provider's API format, like its name and kind, never changes after it
    is added; keys go to every provider as `Authorization: Bearer`, which
    both clouds accept; Azure is reached through its `v1` API **(our call)**.
    From plan 1d a provider no longer has a route format; an
    OpenAI-compatible provider's list of the APIs its host speaks can be
    edited, since hosts add APIs over time **(our call, 2026-11-13)**.
- Environments list the models they allow. A request for any other model is
  refused before it reaches the provider.
- **One provider per API format per environment, until plan 1d** **(decided
  while planning)**. An environment may use one Anthropic-format, one
  OpenAI-format and one Gemini-format provider, and saving one that mixes two
  providers of the same format is refused. The reason: an agentgateway
  route's `ai` backend sends all its traffic to one provider (or a
  load-balanced group), and can't choose a provider by the requested model.
- **Each environment chooses a provider by model, from plan 1d** **(decided,
  2026-11-13)**. Risk 9's spike (section 12) showed that agentgateway
  v1.7.0's top-level `llm:` block, which chooses a provider per model, can be
  scoped to environments, and the owner decided to lift the limit in release
  1, in a short plan 1d after plan 2, so that a team can use Claude and a
  rented open-weight model side by side. An environment may then list
  models from any providers. How it is built is in section 9.4. Model names
  stay unique across Sekisho and are the IDs providers know, so release 1
  serves each model ID from one host; the same ID from two hosts waits for
  model aliases with release 2's model routing **(our call; amended
  2026-11-15)**. The first form said a team could give each host's copy a
  name of its own, which needs agentgateway's model override, and that
  changes the model name every charge reports. Each default model (section
  9.2) must be one its format can reach: a Gemini-format default still comes
  from a Gemini provider, since agentgateway translates no Gemini requests
  **(our call)**. Model routing between providers (fallbacks, weights) stays
  in release 2.
- **Open-weight models (decided, 2026-11-13).** Release 1 also serves
  open-weight models that teams rent from hosts such as Scaleway, Together or
  Fireworks, beside Claude and GPT, with the same keys, budgets and records.
  Self-hosted servers (vLLM, Ollama and others) keep working as
  OpenAI-compatible providers with `allow_private_network`. Research:
  `.private/research/open-weight-providers.md`.
  - **An OpenAI-compatible provider says which APIs its host speaks**
    **(our call, 2026-11-13)**: OpenAI Chat Completions always, and the
    Anthropic Messages API and the OpenAI Responses API where the host
    serves them. From plan 1d every coding tool can reach its models:
    agentgateway passes a request through when the host speaks the client's
    API, and otherwise translates it (Anthropic Messages and Responses to
    Chat Completions, and back). Scaleway, which serves only Chat
    Completions, is added once and reaches Claude Code too. Gemini requests
    go only to Gemini providers.
  - **Host presets (decided, 2026-11-13).** Sekisho ships a short list of
    known hosts: agentgateway's presets for open-weight hosts (Together,
    Fireworks, DeepInfra, Groq, Baseten, Cerebras, Hugging Face, OpenRouter,
    DeepSeek, Mistral and Ollama) plus Scaleway. An admin picks a host and
    gives a key; Sekisho fills in the base URL, the APIs the host speaks
    and the catalog key agentgateway prices that host's models under. The
    fields stay editable, since hosts add APIs faster than presets follow,
    and the list is re-checked whenever the agentgateway pin moves
    **(our call)**.
  - **Retired models (our call, 2026-11-13).** Hosts retire open-weight
    models often. Sekisho shows a model that agentgateway's catalog marks
    `deprecated`, and warns on every environment that still uses one (plan
    6b, shown in plan 7's screens).
- **Hosts that refuse `stream_options` (decided, 2026-12-06, D298; plan
  6b).** agentgateway adds `stream_options.include_usage` to every Chat
  Completions stream so the provider reports usage. Hosts that validate
  strictly refuse the field with a 422 (`extra_forbidden`): Mistral
  models deployed serverless on Microsoft Foundry are reported to, at
  Foundry's `/openai/v1` API, which is the API Sekisho's Azure provider
  uses. Every streamed request to such a model would fail. A model can be set to
  leave the field out, per model since one Foundry resource serves
  models that accept it (GPT) beside ones that refuse it. Chosen over
  documenting the limit only or waiting for a report. No agentgateway
  issue asks for a supported way (D379). Research:
  `.private/research/hacker-news-2026-12.md`, section 5.
  - **How (our call, 2026-12-06, D299).** A model's
    `send_stream_options` is `true` by default; `false` is accepted only
    for models of Azure and OpenAI-compatible providers, the kinds that
    send Chat Completions to the host. For such a model, each of its
    `llm.models` entries gets a `finalTransformation` for
    `stream_options` whose expression always fails to evaluate.
    agentgateway applies it to the provider's body after adding the
    field and removes a key whose expression fails
    (`apply_final_transformations`, read at v1.7.0 and v1.8.1). That is
    undocumented, so an e2e test proves the field never reaches the mock
    provider, and every agentgateway bump re-runs it. Usage then comes
    from the host's own last chunk where it sends one unasked (Mistral
    does) or from Sekisho's estimate for a stream with no usage, proven
    by `a98f84d`. A supported agentgateway setting replaces the
    transformation once one exists. ACH (`9e75cfb`) and Obot
    (`ab950ea6e`) have no handling of their own; Bifrost, Obot's engine,
    forces `include_usage` on OpenAI and Azure streams too.

### 9.4 Gateway control

- The controller renders agentgateway's local configuration from the database
  and validates it against agentgateway's published schema for the pinned
  version. The gateway agent next to each agentgateway instance receives it
  and writes the file atomically. agentgateway reloads it live (about 25 ms in
  the spike). In Docker Compose and Kubernetes alike, the agent runs as a
  sidecar sharing a volume with agentgateway.
- **The gateway agent writes each version once (decided 2026-12-08,
  D311).** The patched build (D310) watches its config file again before
  it reloads, so a version written during a reload is loaded as soon as
  that reload ends. This reverses D162: from 2026-11-16 the gateway agent
  wrote the latest config once more after 2 s with no newer version,
  because agentgateway v1.7.0 (and v1.8.1) stops watching its config file
  when the file is replaced, reloads, and only then watches again
  (`util.rs` `watch_files_with_options`, `state_manager.rs`
  `watch_config_file`). There, an atomic write that lands during a reload
  is never loaded, so after a burst of changes the gateway could serve an
  older config until the next change. Plan 1d's scale test hit it at
  about 1,500 environments, where a reload takes about 0.6 s (about 25 ms
  for a small config). The extra write cost one reload per burst, and
  covered only reloads under about 1.7 s. Reported upstream as
  agentgateway/agentgateway#4427. A pin bump keeps the fix (upstream PR
  4429) until a release has it.
- The rendered configuration holds the providers' keys, so Sekisho stores it
  encrypted like them and keeps only the newest version **(our call; the
  newest 10 until D402)**.
  The controller re-renders on every change notification, retries a failed
  publish after about 1 s (its limits: D397, section 9.5), and re-renders every 30 s anyway, so a change whose
  notification was lost still reaches the gateways **(our call)**.
- **Only the newest config is kept (our call, 2027-01-01, D402, issue #65).**
  With ten versions, a provider key that was replaced stayed in the older ones
  until ten more changes. Every save that isn't refused now deletes all
  others in its own transaction (NIST SP 800-57 Part 1 Rev. 5, 8.3.4: copies of
  a secret key are destroyed as soon as they are no longer required).
  - Nothing used them: agents fetch the newest version whatever they have, and
    no command or API goes back to an older one. An admin undoes a change by
    changing it back.
  - Not only when a provider's credential changes: configs also hold A2A
    agents' credentials and Sekisho's own gateway secrets. And deleting with
    the change would miss a config that was built with the old key and is saved
    just after.
  - Also when the config is unchanged, so an upgrade removes the versions the
    release before kept.
  - What remains: backups and the write-ahead log, the space PostgreSQL hasn't
    reused yet (all sealed), and each gateway's config file until its agent
    writes the new one. So the docs say to revoke a replaced key at the
    provider (NIST SP 800-57 Part 1 Rev. 5, 8.3.5; the OWASP Secrets Management
    Cheat Sheet). ACH (`9881c9c`) and Obot (`ad06e3400`) keep no such history.
- **An older config never replaces a newer one (our call, 2027-01-01, D400,
  issue #61).** Each replica reads the store in several queries, renders, and
  saves. Before the first query it takes a mark: the newest version's number
  and how often that version was confirmed. A save is refused if the mark moved
  and the content differs, and the config is built again.
  - A save that finds its config is already the newest version confirms it
    (`confirmed + 1`, migration 0034). Without that, a change undone again
    while a slow replica rendered would go unnoticed, since no new version is
    saved then.
  - Why no snapshot is needed: the save that moved the mark had read all its
    rows before, so a build whose mark is later read each row at least as new.
  - A change that lands during a build doesn't refuse the save by itself: the
    config is still newer than the one published, and the change's own
    notification has it built again. Refusing at every change would let
    constant changes keep every replica from publishing. As it is, a save is
    refused only because another replica's succeeded, so one always gets
    through.
  - After three refusals in a row the replica pauses for 0.5 to 1.5 s, also
    when more changes arrive meanwhile. The mark is compared for equality, so
    a table that was emptied or restored in between refuses too.
  - Others: the same idea as `If-Match` (RFC 9110, 13.1.1) and Kubernetes'
    `resourceVersion`. Istio (`pilot/pkg/xds/discovery.go`, `initPushContext`,
    master on 2027-01-01) warns of the same bug in a comment and never builds
    two at a time; holding the lock while rendering would do that here, but a
    replica that stalls would stop all publishing. ACH (`9881c9c`) has no
    rendered config that we found, and Obot (`ad06e3400`) has each replica
    keep its own.
- A gateway that loses contact with Sekisho keeps serving its last good
  configuration. Its hooks still fail closed (section 9.5).
- **Routes per environment:**

  | Route | Purpose |
  |---|---|
  | `/env/<name>/anthropic` | Anthropic Messages API, for Claude Code and others |
  | `/env/<name>/openai` | OpenAI-compatible API, for Codex, OpenCode and others |
  | `/env/<name>/gemini` | Gemini API, for Gemini CLI and others |
  | `/env/<name>/mcp` | One MCP endpoint combining the environment's MCP servers, and a tool for each of its A2A agents (section 9.8) |
  | `/env/<name>/a2a/<agent>` | Each A2A agent |

- Every route takes an environment key or a session token (on the MCP
  route, only a token for that endpoint, D252), and uses
  `extAuthz` (the token or key, and access). Model routes also check the
  budget there and use the remote rate limit (recording spend). `ext_proc`
  is on every streaming route (sections 9.5 and 9.6). MCP and A2A calls
  cost nothing and don't check budgets. `extAuthz` checks session tokens
  itself, not
  agentgateway's `jwtAuth` (section 9.1), and names the person in its
  answer, so each charge goes to the person and, for a key, to the key.
- **A key reaches only its provider's model endpoints** **(our call)**.
  Until plan 1d this worked as follows; from plan 1d the authorization
  rule below does it (D120), and only the default base path stays.
  Model routes accept only POST, because agentgateway sends the client's
  method upstream. Each format names its model endpoints to agentgateway
  (Anthropic Messages and token counting, OpenAI chat completions and
  Responses, Gemini `generateContent`, `streamGenerateContent` and
  `countTokens`); without them every request is handled as an OpenAI chat
  completion. A built-in provider whose base URL has no path gets the
  provider's default base path, because agentgateway otherwise forwards the
  client's own path, which could name any of the provider's endpoints.
- **How the model routes are built from plan 1d** **(our call, 2026-11-13;
  proved by risk 9's spike)**. The three model routes keep their URLs, but
  one agentgateway `llm:` block mounted at `/env` serves them, with one
  model entry per environment and model, matched on an environment header.
  Its policies run in agentgateway's fixed order, so Sekisho's hooks still
  see the client's own path:
  1. `extAuthz`, told the environment from the path's second segment,
     the model from `llm.requestModel`, which agentgateway reads from the
     body or the Gemini path before any policy runs, and what the body says
     of other models (D393, below);
  2. an authorization rule that admits only POST to the model endpoints
     listed above, so nothing else reaches a provider, and no query but
     Claude Code's `beta=true` and Gemini CLI's `alt=sse`;
  3. the rate limit and `ext_proc`, unchanged;
  4. a transformation that copies the environment into the header and into
     request metadata, rewrites the path to the standard endpoint, and
     removes every client credential header, `Authorization` included.

  **The query rule and the removed headers (our call, 2026-11-15):** a
  Sekisho token in Gemini's `?key=` parameter, plain or percent-encoded,
  would otherwise reach Google on a request passed through (plan 1's minor
  M5). Plan 4 adds any other query a coding tool needs.

  **Sekisho refuses the model itself (our call, 2026-11-15).** The
  `extAuthz` hook knows each environment's models, and which client API
  reaches each:
  - Anthropic Messages and Chat Completions reach every provider kind;
  - the Responses API reaches every kind except Anthropic, and Claude on
    Azure, which Foundry serves only through Messages (agentgateway v1.7.0
    has no Responses-to-Messages translation);
  - the Gemini API reaches only Gemini providers.

  Its answers:
  - a model the environment doesn't list, or a request naming none, gets
    404 `model_not_found`. The answer is the same whether or not Sekisho
    has the model elsewhere, so it never tells which models exist, as
    Obot's 403-or-404 does;
  - a model the client's API can't reach gets 400 `api_not_served`, naming
    the APIs that reach it;
  - any other path, or any method but POST, gets 404 `not_found`, as the
    route's authorization rule also refuses (plan 1d Task 5).

  None of these answers has a `reason` field, unlike the key refusals.

  **A request that names a second model (the policy decided by the owner,
  2026-12-29; the rest our call; D393).** The gateway reads `model` and
  passes on the fields it doesn't know, so a caller could get past the check
  above in two ways, both reproduced on the gateway image `1.8.1-3`:
  - *another spelling*: with `"Model"` beside `"model"`, a provider that
    ignores a key's case runs the later one. Ollama 0.40.26 did, on Chat
    Completions, Messages and Responses, and read `ſtream` as `stream`;
  - *another field*: DeepInfra's and OpenRouter's `models`, `fallbacks` of
    Anthropic and OpenRouter, OpenRouter's `preset`, and tools the provider
    runs with a model of their own (Anthropic's advisor, the image tool of
    OpenAI and Azure, OpenRouter's advisor, subagent, fusion and image
    tools). That providers act on these is from their documentation; no
    live provider was called.

  **The owner's policy: a second model is allowed when the caller may use
  it, and a field that names none is refused; its tokens may be charged at the
  wrong price until spend is changed (plan 6b).** Refusing every such field,
  and only documenting them, were the alternatives. How (our calls):
  - the gateway sends `extAuthz` one more header, `x-sekisho-fields`: base64
    of a JSON object with the top-level keys that match a guarded one in any
    case, `models`, `fallbacks`, `preset`, and the type, model, `svg`,
    `parameters` and `output_format` of each tool that isn't `function`,
    `custom` or `namespace`. A function's schema may have a property named
    `model`, so those are left out, unless the tool itself has a `model`. CEL
    only picks the fields out; every rule is in the hook, in Rust;
  - tools are read wherever a request defines them: `tools`; the `input` items
    of a Responses request (OpenAI's `additional_tools`, `tool_search_output`
    and `configuration_update`); an Anthropic message's `tool_addition` and
    `tool_changes` (inline tools, a beta); and `parameters.tools` of
    OpenRouter's own tools. The review found that the first version read only
    `tools`;
  - the checks run after the ones above and before the budget. Each answers
    400 and is recorded as `access.refused`: first the header and the
    top-level keys, then each field in turn, respelled or hidden, whichever is
    met first; last, whether the named models are allowed.
    `unreadable_fields`, no header or one that can't be read; `respelled_key`, a guarded key in another
    case, also in a tool, its `svg` and OpenRouter `parameters`, and a
    fallback; `second_model_hidden`, a field that may run a model it doesn't
    name; `second_model_not_allowed`, a second model that the environment
    doesn't list from the *same provider* (the name goes there as it is) or
    that the key may not use;
  - hidden are: `fallbacks: "default"`; `preset`; an advisor or image tool
    without its model, which OpenRouter's take in `parameters`, so a `model`
    beside it doesn't count; an SVG image without `svg.model`; OpenRouter's
    fusion without `analysis_models` (its `model` is the request's own by
    default);
  - the expression's cost is bounded. The gateway evaluates it before the hook
    has checked the key, and no timeout stops it; CEL's `filter` and `map` copy
    the list for each item they keep, so the first version took 141 s of CPU
    for 64,000 items (189 bytes gzipped), without a valid key. The second
    review found this. Now a long list (over 3,000 at the top, 500 or 100
    inside) is only searched, and refused as `second_model_hidden` when it has a
    tool to check; so are more than 64 such tools, or 16 in one message. A body
    with over 1,000,000 characters of JSON outside its strings, or an answer
    over 300,000, gives no header. The worst accepted body found took 1.1 s, a
    refused one of 32 MB 3.2 s. A `filter` that appends instead, in the fork,
    would remove the cause (D310);
  - a missing header fails closed: until a gateway has loaded the new config
    after an upgrade, its model calls are refused. It stays a 400, not a 503:
    the hook can't tell an old config from a body the gateway couldn't read,
    and a tool would repeat a bad request;
  - the refusals of an advisor and of `fallbacks` use words that Claude Code
    2.1.355 looks for before it sends a request again without them (read in its
    documentation and its binary; the retry wasn't seen). In a simple call to a
    mock it sent neither;
  - a tool type Sekisho doesn't know passes unless it names a model, since
    coding tools send new ones often;
  - Azure's headers `x-ms-spillover-deployment` and
    `x-ms-oai-image-generation-deployment` name a deployment too, and are
    removed. Azure's image tool asks for the second, so it probably doesn't
    work through Sekisho.

  Not covered, and documented: a model an admin lists that is itself a router
  (`openrouter/auto`), a moderation model's field, OpenRouter's `plugins`,
  Vercel's `providerOptions.gateway.models`, and any field not listed here.
  Spend: Sekisho looks up admin prices for the request's `model` only, never
  for the second. With them all tokens are charged at those; without them
  agentgateway's catalog prices the model that answered, and Anthropic's
  `usage.iterations` line by line, at the first model's prices where it doesn't
  know one. A cut-off answer's estimate always uses the request's `model` and
  leaves the iterations out, and OpenAI's image tokens aren't charged. ACH (`16928ae`) refuses
  `fallbacks`, but not `models`, a tool's model or `Model`; Obot
  (`1a40b1e2b`) checks each fallback, but not the advisor. Research:
  `.private/research/second-model-check.md`.

  These checks come after the key and access checks and before the budget
  check. agentgateway's own OpenAI-shaped 404 for an unknown model stays
  only as a backstop. Shaping Sekisho's refusals in each client's error
  format, as Obot does, is left to plan 4, which runs each tool.

  **Each provider is written once (our call, 2026-11-15)**, with its
  credential, in the `llm:` block's list of providers, and each model entry
  names its provider. A rotated key changes one place in the config,
  however many environments use the provider.

  Each model entry removes the header before the provider. Charges read the
  environment from the metadata, never from the header: a rate-limit
  descriptor whose entry can't be evaluated is dropped silently, which
  charged $0 in the spike. Environment names stay lowercase letters, digits
  and hyphens, which the rule and the rewrite rely on. The MCP and A2A
  routes stay ordinary routes, which win over `/env` by their longer path
  prefix.
- Sekisho sets agentgateway's `SESSION_KEY` and other secrets itself.
- **MCP and A2A routes (our calls, 2026-12-01, plan 5; read in v1.8.0's
  source and checked against its schema, not run until plan 5's Task 2):**
  - **Credentials (D255).** agentgateway copies every client header,
    `Authorization` included, to every MCP server. So each route removes
    all of them once the hooks have run. `extAuthz` gives agentgateway a
    60-second subject token that only Sekisho's private services listener
    accepts. agentgateway exchanges it there for the person's token for
    that one server (RFC 8693, section 9.7), authenticating with its own
    secret. A Sekisho token or key is never accepted there, so no one can
    use the exchange to take their upstream tokens. Nothing is cached, so
    disconnecting applies at the next call. **The exchange is bound to
    the server's URL (our call, 2026-12-06, D292):** agentgateway sends
    the URL in its own config as the RFC 8693 `resource`, and Sekisho
    answers only when it equals the server's current URL exactly. So a
    gateway still on an old config (it keeps its last one while Sekisho
    is away) never gets a token for a server that has moved, or whose
    target name now belongs to another entry. **Found 2026-12-26:** up to
    the fork's `1.8.1-2`, a request that crosses a config change can mix
    the two configs: a moved server's new token goes to its new host at the
    old path, and a server added at that moment, when its name sorts before
    another's, can make a call reach the wrong server with that server's
    own token. Fixed in `1.8.1-3`, pinned since 2026-12-27: each target is
    read again, by name, from one config, and a call whose target or group
    is gone is refused.
  - **MCP and A2A routes always fail closed (our call, 2026-12-06,
    D293).** They render `extAuthz` with `failureMode: deny` and
    `ext_proc` with `failClosed`, whatever `SEKISHO_HOOKS_FAIL_OPEN` says,
    never cache `extAuthz` answers, and set every exchange's cache to
    `maxEntries: 0` (agentgateway caches exchanged tokens by default).
    Session binding, the answer to a server's refusal and the cards'
    access check all need the hooks.
  - **Only servers the caller can use are contacted (D256).** `extAuthz`
    names them in its answer, and each target has a condition on that
    list. A server that isn't connected is left out, and one that fails
    (`failureMode: failOpen`) doesn't break the others. Without
    `extAuthz`'s answer, no remote server or agent is reached, even when an
    admin has set `extAuthz` to fail open.
  - **Names (D257).** Every route has a fixed name. agentgateway names
    others by their position and ties MCP sessions to that name, so adding
    one environment could end other teams' sessions. Tool names always
    start with their server's name, which is its entry name, or
    `<name>-<source>` when two servers share one. `sekisho` is Sekisho's
    own.
  - **Tool rules only allow (D258).** A server with a tool allow-list
    serves those tools and no prompts, resources or tasks.
  - **The services listener (D270)**, `SEKISHO_SERVICES_LISTEN` (9082),
    serves the exchange and Sekisho's MCP server. Like the hooks, only
    agentgateway may reach it.
- Configuration changes must never end running streams (confirmed in the
  spike).
- **agentgateway's own formats stay in two places** **(our call)**: the
  configuration the gateway controller renders, and the MCP hook (`ext_mcp`)
  wherever Sekisho uses it (risk 1's fallback, release 3's approvals). The other hooks implement Envoy's standard protocols
  (`ext_authz`, the rate-limit service, `ext_proc`) or RFC 8693 token
  exchange. Gateway-specific details, such as rate-limit descriptors, live in
  the rendered configuration, not in the hook code. Where a standard hook and
  an agentgateway-only one would both do, Sekisho uses the standard one.
  Release 1 supports only agentgateway; this keeps a second data plane
  possible (risk 13).

### 9.5 Keys and revocation

- **People** use their session token through the CLI's credential helper
  (`sekisho token`). The token is never written into coding-tool config files.
- **Environment keys** are created by a user for one environment they can
  access. Each key has a name, an expiry (D405, below) and an optional
  budget.
  Keys can be suspended, resumed and revoked. The secret is shown once and
  stored hashed. Tokens look like `sek_<id>_<secret>` **(decided)**; `sk_` was
  avoided because OpenAI and Stripe keys already use `sk-` and `sk_`. The effective state is one of active, suspended, expired,
  revoked, or invalid (the owner lost access to the environment).
  **Audit keys**, for a program such as a SIEM, are another kind that
  reads the audit and nothing else, `sekaudit_<id>_<secret>` (D383,
  section 9.11).
  **Details (our calls, 2026-11-12, plan 2):**
  - A key is invalid while its owner is disabled, was refused at Dex's daily
    check (section 9.1; with Dex v2.46.1 only for a dead Dex token), or has
    none of the environment's access groups. An
    invalid key is refused like a suspended one, and it works again if
    access returns within 7 days; after that it is revoked (D408, D409,
    below). Revoked, expired and suspended rank above invalid.
  - Keys are created by their owner, the signed-in user, for an environment
    they can use; admins list, suspend, resume and revoke anyone's keys.
    An admin's suspension holds against the key's owner: only an admin
    resumes it (our call, 2026-11-14, after plan 2's independent review).
  - A running stream ends when its session ends, its user is disabled or its
    user may no longer use the environment the path names (2027-01-01, issue
    #62; until then only a new request was refused), but not when its 1-hour
    token expires mid-stream.
  - **Keys don't use their owner's connected accounts unless the owner
    allows it when making the key (decided, 2026-12-01, D249).** Anyone
    with such a key acts as its owner on the MCP servers they connected,
    within the environment's tools and scopes. The choice shows wherever
    the key does and can't be changed later. Other keys still reach
    servers that need no personal sign-in, and agents. In ACH, keys
    always act as their owner; in Obot, only on servers the key lists.
- **How long a person's key lasts (decided, 2027-01-01, D405, D406, issue
  #69).** Research, with sources: `.private/research/key-life-and-last-use.md`.
  - **The limit (D405):** 365 days unless an admin sets another, from 1 to
    365, or no limit, which must be chosen. A new key with no end or a later
    one is refused, naming the limit. An agent's key keeps its own 90 days.
    GitHub's fine-grained tokens have 366 days by default and GitLab's
    limit is 365; Sekisho's audit keys stop at 365 too (D383).
  - **Keys that exist (D406):** when the limit is set or lowered, a key that
    ends later, or never, ends that many days from the change, and the
    answer and the record say how many were shortened. The upgrade does the
    same with 365 days. Nothing stops at once. Raising or lifting the limit
    gives no end back. If old keys kept their end, as at Azure DevOps, the
    forgotten key that #69 is about would work for ever; GitLab revokes such
    tokens after 3 hours. No vendor was found that does exactly this.
  - **How (our calls):** an end up to 5 minutes past the limit becomes the
    limit, since the caller's clock may be ahead. Making a key and changing
    the limit wait for each other, so no key slips past a new limit.
  - ACH (`9f72ecb`) and Obot (`ad06e3400`) have no such limit, and their
    keys don't expire unless asked to.
- **When a key was last used (decided, 2027-01-01, D407, issue #70).** Lists
  of keys show the UTC day, for people's keys and agents'.
  - Each replica remembers the keys it saw today and saves new ones in the
    background about once a minute, in one statement that changes a row only
    when its day is older. So a key is written at most once a day, a request
    never waits for it, and a failed save is logged and tried again. ACH and
    Obot write it inside the check of the key, where a failed write refuses
    the request.
  - A use is a request for which Sekisho accepted the key, on the gateway and
    on the routes machines read, even if a budget or a limit then refused it.
  - A replica that is killed loses about a minute of first uses. No day means
    "none recorded since the upgrade", not "never used", and nothing is
    revoked because of it.
  - GitLab went from a day to 10 minutes, since a day hides the misuse of a
    stolen key. In Sekisho the records of calls have the exact times.
- **A key without access for 7 days is revoked for good (decided,
  2027-01-01, D408 for agents' keys, D409 for people's, issue #70).** Until
  then, a key whose owner or maker got access back months later came back to
  life with its old secret.
  - Access must stop at once, and does (`invalid`). The 7 days only say how
    long an old secret can come back. Since the key doesn't work meanwhile, a
    longer wait helps nobody but whoever copied it. No standard or vendor was
    found with a number: 45 and 90 days (CIS, PCI DSS) are for unused
    accounts, and the 30 days Entra and Google give are for undoing a
    deletion.
  - Every reason for `invalid` counts, a disabled agent too. Suspending a key
    doesn't stop the clock, or resuming it later would bring it back.
  - **How (our calls):** a check an hour after each start and then every hour
    (as for retention: after restoring an old backup, an admin can give
    access back first), by one replica at a time, notes when it first found a key without access,
    forgets that when access is back, and revokes after 7 days, recorded with
    the reason `no_access`. An expired key isn't checked. Access that came
    back for less than an hour may go unnoticed. What can't be read changes
    nothing, and Dex being unreachable isn't lost access.
  - ACH and Obot bring the old secret back whenever access returns.
- **Every request** goes through Sekisho's `extAuthz`. It checks the session or
  key, environment access and the budget pre-check, from an in-memory cache
  kept current through PostgreSQL notifications. Each route names its
  environment to the hook in a header its configuration sets
  (`x-sekisho-env`), overwriting any copy the client sends **(our call)**.
  Until plan 1d the header held each route's own literal; from plan 1d,
  agentgateway's CEL takes it from the request's raw path, which
  agentgateway matches without percent-decoding or resolving dot segments,
  so the hook and the model router see the same environment (section 9.4).
- **Changes arrive although a connection dies (our call, 2027-01-01, D397,
  issues #78 and #79).** Research, with sources:
  `.private/research/silent-database-connections.md`.
  - Each listener has a connection of its own, outside the pool (two per
    replica). After 5 s without a notification it is pinged, with a 5 s
    limit; when that fails, or the connection is lost, a new listener
    connects (5 s limit, a pause of 0.5 to 1.5 s between tries) and every
    kind of change is reported, so everything reloads. #78 asked for a check
    every 10 to 15 s with a short limit: asking sooner and waiting longer
    finds a dead connection as soon, with fewer false alarms.
  - The cache's reload has a connection of its own too, and the publisher
    another (so four per replica outside the pool): behind busy requests, a
    revocation would wait with them, and a slow publish must not hold one up.
    After any failure the next try gets a new connection. One that works
    stays open, since PostgreSQL may have no room for another.
  - A reload, and the publisher's reads and its save, each get 5 s for a
    connection and then a limit for the work: 5 s, doubled each time it runs
    out, and three times what the work took after a success, between 5 s and
    5 min. A fixed limit would keep a large install from ever reloading. The
    price: after slow work, a connection that dies in the middle of the next
    is noticed only when the raised limit ends. A failure is tried again
    after 0.5 to 1.5 s. That pause doesn't grow, unlike the usual advice
    (Google SRE, Amazon): a revocation waits on it, and each replica has one
    such loop, not one per client. #29 may change the publisher's. PostgreSQL
    ends the reload's and the save's transaction 1 s after that limit
    (`transaction_timeout`), so an abandoned save lets go of the lock all
    replicas share.
  - The pool checks a connection for at most 1 s before use, half of the 2 s
    agentgateway gives a hook, and for at most 10 s on its return, when
    nobody waits; sqlx's own checks have no limit (sqlx#4349).
  - The 30 s reload stays. A replica that can't refresh keeps serving from
    its last copy without a time limit, as before. While it can't reach the
    database at all:
    - a new model request gets the gateway's own 403 after 2 s, since the
      budget read waits up to 30 s for a connection; Sekisho's 503 comes only
      when connecting fails at once. With `SEKISHO_HOOKS_FAIL_OPEN=authz` it
      goes on without a budget check;
    - calls to MCP servers without personal sign-in, and running model and
      MCP streams, go on, checked against the copy. Calls to servers with
      personal sign-in fail at the token exchange. A client just starting may
      fail at `initialize` (a server with `keep_instructions`) or wait about
      30 s for `tools/list`;
    - an A2A call that names a task or context is refused, and so is one to
      an agent told who calls once the signing key kept for 30 s is gone. Any
      other reaches the agent, and its answer ends at the first ID it names.

    There, a revoked session goes on until its access token expires (1 h by
    default), and a revoked key until its own expiry, or for ever if it has
    none. D399 below decides what an install can do about it.
  - Only a direct connection to PostgreSQL is recommended: PgBouncer refuses
    the limits Sekisho sets as it connects, and a pooler in transaction mode
    brings no notifications.
  - Others: ACH (`9881c9ca`) listens on a connection of its own, without a
    check, and retries a failed refresh only at the next change or after
    5 min. Obot's storage library pings its listener after 60 s, River after
    5 s.
- **A replica whose copy is too old can refuse (decided, 2027-01-01, D399,
  issue #84; not built yet).** By default a replica that can't refresh its
  copy of the keys, people and access keeps serving, as today. A setting, off
  by default, makes it refuse with a 503 once the copy is older than a limit,
  and the copy's age is shown in the log and by an alert. Consul, Envoy and
  Entra also leave this choice to the install. **The details (our call):**
  - The age counts from when the last successful read began, on a monotonic
    clock.
  - Each check reads the age itself, not the task that reloads, so a reload
    task that died (issue #89) is covered too when the limit is set.
  - Past the limit, new model, MCP and A2A requests, Sekisho's own MCP tools
    and running streams all end with a 503, never the 401 or 403 of a
    revocation. Without the streams the limit wouldn't be firm.
  - The limit holds with `SEKISHO_HOOKS_FAIL_OPEN=authz` too: agentgateway
    takes an explicit 503 as a refusal. Issue #85 has the same effect on the
    budget check, so the two are settled together.
  - At least 5 min; the docs suggest 15. One reload may take 5 min on a slow
    database, and the tries that failed before it add to the age, so a short
    limit would stop an install that still works.
  - The log's warning at each failed reload says how old the copy is, with
    or without the limit.
  - The alert comes after plan 6's Task 15. Alerts are queued in PostgreSQL,
    so a replica that is cut off can't send its own: another one sends it
    when that replica's row in `replicas` is no longer renewed. It can't tell
    a cut-off replica from a killed one, and says so. When no replica reaches
    the database there is no alert, only the log.
  - Left out: the age as a metric (issue #92), and readiness (issue #91). If
    a replica without the database reported not ready, an outage could take
    out every replica although the limit is off.
- **Agents run as service accounts with keys of their own (decided,
  2026-11-15),** not on a person's key: section 9.14. This reverses the
  earlier call (same day) that environment keys owned by people were enough.
- **Keys can be narrower than their environment (decided, 2026-11-15).**
  Any environment key, a person's or an agent's, can be limited to some of
  its environment's models, MCP servers and tools, as Obot's API keys are
  limited to chosen MCP servers. **How (our call, 2026-11-15):**
  - a person's key with no limits reaches its whole environment, as
    today; an agent's key starts with its environment's read-only tools
    only (D306, section 9.14);
  - **how plan 5b builds the limits (our calls, 2026-12-14, D337, D338):**
    models, MCP and A2A entries and tools are stored as IDs and the server's
    own tool names, fixed when the key is made (to change them, rotate). No
    list means no limit and an empty list means nothing, never "all" (LiteLLM
    treats an empty list as everything, which ACH measured). A removed
    entry matches nothing. Errors: a model outside the list is
    404 `model_not_found`, an A2A agent 404 "no such agent", a tool -32602
    from the gateway. For MCP, `extAuthz` sends `x-sekisho-mcp-tools`
    (`,*,` for no limit, `<target>/*` and `<target>/<tool>` tokens, or `,,`
    for only `sekisho`), and one `require` rule on every inner route reads
    it, so the config doesn't grow with keys; an edit that would make the
    header past 64 KiB is refused. Tasks, prompts and resources of a server
    whose tools are limited stay blocked (D258);
  - a limit is a list of names, and the key reaches what is in both the
    list and the environment, so dropping something from the environment
    drops it from every key; a name the environment doesn't have is
    refused when the key is created or edited;
  - `extAuthz` checks the model and the MCP server; the tool allow-list
    reaches `mcpAuthorization` from `extAuthz`'s answer, as the person's
    identity does (plan 5b);
  - people's sign-in sessions are never narrowed: they reach their
    environments in full.
- **Revoking every key at once (decided, 2026-12-07, D308).** After a
  leak, an admin can revoke every key of one environment, or every key
  of the install, in one action. Each key is revoked as it would be one
  by one, so its stream ends within 2 seconds and audit records each key
  and the action that revoked it. People's sessions aren't keys and stay
  signed in; offboarding (section 9.1) already ends one person's.
  Plan 8 builds it. Found in OpenCode's credential leak (HN 50133401;
  research `.private/research/hacker-news-2026-12.md`, section 5). ACH
  (`d74fb3c`) revokes every key one person owns (`ach-cli admin`
  with `--owner`), and Obot (`ab950ea6e`) an agent's keys when the
  agent is deleted; neither by environment or install.
- **Running streams:** Sekisho's `ext_proc` hook watches streamed responses and
  ends a stream within 2 seconds of its key or session being revoked, or of
  its caller losing the environment (issue #62). In the
  spike it took about 1 s, and the model stopped generating too.
- **MCP streams (our calls, 2026-12-01, plan 5):**
  - agentgateway's MCP session IDs don't say whose they are. So the
    stream hook adds a MAC over the environment, the person and the ID,
    and answers 404 when it doesn't match **(D263)**. The MCP
    specification asks servers to bind sessions to users. Obot does this
    with a database record; a MAC needs none, and works on any replica;
  - agentgateway sends a keep-alive every second on MCP streams, so an
    idle one also ends within 2 s of a revocation. Quarantine ends the
    streams that use the quarantined server, and so does removing the
    server from the environment. A change that takes the environment from
    the caller ends theirs (issue #62). No other change of config ends a
    stream **(D264)**.
- **Failure behaviour:** if Sekisho's hooks can't be reached, requests are
  refused (fail-closed). Admins can choose fail-open per hook, with a warning in
  the UI. Remote MCP servers and A2A agents stay unreachable even then,
  since only `extAuthz`'s answer lets a request reach them (section 9.4,
  D256).

### 9.6 Budgets

- Budgets are spending limits over a window (day, week, month; calendar or
  rolling) and can be set on:
  - a person, either within one environment or across all of them;
  - an agent, likewise (section 9.14);
  - an environment, pooled across everyone using it;
  - an environment key.

  Any of them can be limited to some models (D307, below).
- **Currency (decided, 2026-11-10).** Sekisho records prices and spend in USD,
  the currency providers and agentgateway's catalog price in. Each install
  has one display currency (USD by default), and an admin sets its exchange
  rate by hand; Sekisho fetches no rates. Budgets are entered and shown in
  the display currency, so a €500 monthly budget stays €500. Spend is
  converted with the current rate whenever it is checked against a budget or
  shown: in the UI, in `sekisho status`, in budget refusals and in alert
  webhooks. Updating the rate keeps each budget's amount in the display
  currency and moves its USD equivalent. Changing the display currency
  itself, and rounding, are settled by D368, below. Fetching rates
  automatically, as an opt-in daily update, comes after release 1
  (section 5). **Settled while writing plan 6 (our call, 2026-12-21,
  D368; plan 6b builds it):** one exact stored rate "1 USD = r", with no
  derived inverse; a budget's USD limit is the floor of its display
  amount over the rate; shown amounts are rounded once, half up, to the
  ISO 4217 minor unit, after summing in micro-USD (Council Regulation
  1103/97's rule); converted figures are labelled with the rate and its
  date; exports stay USD; a change of rate or currency is recorded with a
  preview of the budgets it would push over.
- **Self-hosted models (our call, 2026-11-13).** Budgets stay in USD in
  release 1. Open-weight models rented from a host are billed per token, so
  USD budgets cover them. A self-hosted model isn't, so an admin gives it a
  notional price per million tokens; at a price of 0 no USD budget ever
  stops its use. Budgets on tokens or requests, as in Obot, come with
  release 2's rate limits on requests and tokens (section 13).
- Spend counters live in PostgreSQL (atomic updates), so every Sekisho replica
  sees the same totals. No other store is added.
- **Charging:** Sekisho implements the Envoy rate-limit service, and uses it only
  to record spend. agentgateway reports each request's catalog cost after it
  finishes (`cost: llm.cost.total`), and Sekisho adds it to every budget that
  applies; from plan 1c, what a request costs follows the rule below. The service always answers OK. This was proven in the spike.
  Each charge names the key `extAuthz` verified (`extauthz.key`, from the
  hook's answer): by the time agentgateway builds the descriptor, its
  `Authorization` header holds the provider key. Each charge also carries a
  per-install charge secret derived from the gateway token, and the service
  records nothing without it, so only agentgateway's rendered configuration
  can charge budgets **(our call)**. agentgateway gives the call 10 s and
  then drops it, so the service answers at once and records the spend on a
  task of its own, where a slow database can't cut a charge short
  **(our call, 2026-11-11, from plan 1's second review)**.
  agentgateway v1.7.0 sends that report only once the provider's usage
  arrives, and never for a stream that ends before it (found in plan 1c's
  end-to-end tests). So the service also records each request's start from
  agentgateway's first call: its key, model and prompt count. When the
  stream hook's tally of a stream ends with no report within 5 s, the
  service charges the estimate itself, and refuses a report that comes
  after it, so each request is still charged once **(our call, 2026-11-11,
  plan 1c Task 7)**.
- **What a request costs (decided, 2026-11-11; plan 1c).** agentgateway
  reports each request's model and token counts as well as its catalog cost.
  - A request whose model has an admin price is priced by Sekisho from the
    token counts the provider reported, with the admin's four prices and,
    from plan 6b, their long-context and service-tier rates (section 9.3,
    D285).
  - A request whose model has none is charged agentgateway's catalog cost,
    which also covers the catalog's special pricing (long-context premiums,
    service tiers) **(our call)**.
  - **A stream that ends early is charged an estimate**, as LiteLLM does:
    the client closed it (Esc, a dropped connection) or Sekisho cut it after
    a key was revoked, before the provider sent its usage. Before plan 1c
    such a stream was charged nothing, so a client could take an answer free
    by closing the stream just before its end. The estimate uses every count
    the provider did report; the prompt is counted by agentgateway's
    tokenizer before the request is sent (`tokenize`), and the answer is
    counted from the text that reached the client, with the same method
    (`o200k`, scaled up for Claude as agentgateway scales it). It is priced
    like a complete request: the admin's prices, or else Sekisho's copy of
    agentgateway's catalog. Either way it takes the long-context rate its
    prompt reaches, and the service tier the provider reported, if any
    (section 9.3, D285); plan 1c's copy kept only the base rates, so
    estimates for long requests ran low **(our call, 2026-12-03, D286;
    plan 6b)**. Reasoning the client never sees (such as
    OpenAI's hidden reasoning tokens) can't be counted from the relayed
    text, so those estimates run low **(our call)**. The provider's own
    usage events in the relayed stream count too: its prompt and cache
    counts, and its final output count when the stream got that far. A
    stream that ended before any answer reached the client (agentgateway's
    own error, such as an unreachable provider) is charged nothing, like a
    provider error **(our call, 2026-11-11, from plan 1c's review)**.
  - **An answer that comes whole without its usage is charged an estimate
    too (our call, 2027-01-02, D410, issue #68).** Until then only a
    stream's text was counted, so a whole JSON answer without `usage` was
    charged for its prompt alone. The stream hook now keeps such an answer
    and counts its text when it ends: the same fields that a stream of it
    counts, in each API format, reasoning and tool arguments included. Usage
    is optional in OpenAI's and Gemini's schemas. What Sekisho does with it:
    - the provider's counts come first: agentgateway's, from its report or
      with the answer's headers, then those in the body, if all of it fits
      in the 1 MiB that is kept. When the headers came with an output
      count above 0, and for an error, the answer is neither kept nor read;
    - an output count of 0 is one only of an answer without text, as for
      streams, so the answer's end decides it. Without text, it is charged
      agentgateway's counts, and its catalog cost where there is no admin
      price: an answer that only writes the prompt's cache has such a count;
    - the provider answered if agentgateway reported a 2xx status, also
      when the stream hook was cut off before it saw the headers;
    - at most the first 1 MiB of the body is kept (agentgateway buffers up
      to 32 MiB), as of a streamed line. What is beyond it isn't counted:
      as text, 1 MiB is over 200,000 tokens of English, more than a model
      writes in one answer. An answer that is cut short, or longer, is read
      as far as it came;
    - not read: Gemini's stream as a JSON array (`streamGenerateContent`
      without `alt=sse`), by D210;
    - known limit: when the report of an answer without output reaches
      another replica than the one that relayed it, the relaying one charges
      it without agentgateway's catalog cost, at Sekisho's copy of the
      catalog;
    - agentgateway decompresses an answer before the hook sees it and
      compresses it again after. A body that isn't JSON is charged its
      prompt alone.

    LiteLLM and Obot record such an answer as free, and ACH reads LiteLLM's
    figures; New API estimates it, for Chat Completions without the tool
    calls, and keeps the whole body in memory. Research:
    `.private/research/whole-answer-estimates.md`.
  - Each request is charged exactly once, however it ends **(our call)**.
  - Each estimated charge is logged with its key, model and token counts;
    budgets show no separate "estimated" figure in release 1 **(our call)**.
  - A request whose model has no price anywhere is still charged nothing
    until plan 6b refuses such models, but each one is logged as a warning
    **(our call)**.
- **Refusing (decided while planning):** the budget check before each request
  happens in Sekisho's `extAuthz` hook, not in the rate-limit service. The
  reason: refusals from `extAuthz` reach the client with their body, while the
  rate-limit service's 429 arrived with an empty body in the spike.
- **Overshoot:** by default a request that crosses a budget completes, so
  spend can exceed a budget by up to one request per concurrent stream. The
  UI and docs say so. ACH's budgets are LiteLLM's, "post-paid" in its docs
  (`97dabcd`), and Obot's budget "isn't a hard ceiling" (`7424fe114`).
  One uncached full-context Claude Opus 5.5 request costs up to $6.56 at
  the catalog's prices, so a small CI budget can end several requests over.
- **Hard caps (decided, 2026-12-03, D284; plan 6b, after a spike).** An
  admin can make a budget a hard cap (`hard: true`). `extAuthz` then holds
  each request's worst case against the budget before admitting it, and
  refuses with 402 `budget_exhausted` a request whose hold doesn't fit what
  is left; when the request ends, its charge replaces the hold. Post-paid
  stays the default, because a hard cap refuses a budget's last requests
  even when they would have fit: it suits a CI key or a trial, where going
  over is worse than stopping early. The idea is the "ext" harness's
  (UT Austin, 2026-12-01), whose proxy reserves each call's prompt at the
  highest rate that applies plus the largest answer allowed, and kept a
  $0.30 cap in all its runs. Research:
  `.private/research/agent-harness-policies.md`. In detail **(our call,
  2026-12-03)**:
  - the worst case is the prompt plus the largest answer the request
    allows (`max_tokens`, `max_completion_tokens`, `max_output_tokens` or
    Gemini's `generationConfig.maxOutputTokens`; without one, the catalog's
    output limit for the model), at the highest rate that applies, the
    long-context and service-tier rates of section 9.3 (D285) included;
  - the prompt is first bounded by the body's size from `Content-Length`
    (a token is at least one byte), then narrowed to agentgateway's own
    count (`tokenize`) when the rate-limit service records the request's
    start, before it goes upstream (D80); the service still refuses
    nothing, and refusals stay in `extAuthz`. The spike proves that order on
    agentgateway v1.8.0, what a request without `Content-Length` gets, and
    the cost against the hooks' 5 ms median; `extAuthz` reading the whole
    body (`includeRequestBody`) is the fallback, since v1.8.0 sends a
    partial body's size as `-1`;
  - holds sit beside the spend counters in PostgreSQL and are taken in the
    same transaction as the check, so every replica sees them. A hold whose
    charge never comes (a lost stream, a replica that stopped) expires
    after the hour a stream counts as stalled;
  - running requests are never cut off when a budget runs out, as before.
- **When a budget is used up**, the client gets HTTP 402 from `extAuthz` with a
  message naming the budget and when it resets, and the header
  `x-should-retry: false` **(decided, 2026-11-28, D234)**. 429 was the
  first design; plan 4's Task 12 found that on 429 most coding tools retry
  for minutes (Qwen Code past 4 min, Gemini CLI 3.5, Claude Code 3,
  OpenCode and Kilo CLI about 70 s) and Codex drops the message. With 402
  and the header, all eight stop within 10 s and show it (the harness-evals
  spike later found that Codex retries five times first, with none of the
  retries reaching the provider, and the e2e test allows 30 s; the
  documentation says so, 2026-12-14); 422 (ACH's,
  LiteLLM's default) loses the message in OpenCode and Kilo CLI. Obot
  answers an over-plan workspace with 402 too.
- Users see their own spend, limits and reset dates in the UI and in
  `sekisho status`. Admins see spend by person, environment, key and
  coding tool (below).
- **Cache rebuilds (decided, 2026-11-17, D180; plan 6b).** Prompt caching keeps a
  long coding session cheap only while the cache stays warm. Anthropic's
  cache lasts 5 minutes after its last use, or 1 hour if asked for. After a
  longer break, the next request writes the whole context to the cache
  again at 1.25× the input price (2× for the 1-hour cache), where reading it
  would cost 0.1×. Tokendoctor, a Claude Code plugin shown on Hacker News
  that day, found this to be one of the commonest waste patterns in Claude
  Code use. Sekisho sees it at the gateway for every coding tool and every
  team. Admins see the report by person, environment, key and model over a
  chosen window; people see their own:
  - cache-read and cache-write spend, and the share of input read from the
    cache;
  - **estimated cache rebuilds:** requests that wrote to the cache and read
    nothing from it, after the same key and model were idle for longer than
    the cache lasts, each with what it cost beyond reading those tokens
    from the cache **(our call)**.

  Prompts aren't recorded (9.11), so a rebuild is inferred from token
  counts and timing alone, and is shown as an estimate. It undercounts
  when two sessions share one key, because one keeps the key busy while the
  other's cache expires **(our call)**. A provider that doesn't report cache
  counts shows no figure, never a zero, as ACH's reports do **(our call)**.
  Plan 6b settles how long a cache is taken to last (5 minutes, or 1 hour
  when the provider reports a 1-hour write) and the smallest write that
  counts **(our call)**. The report reads the audit's records of model calls
  (9.11). Today Sekisho keeps only budget totals.
- **The coding tool behind each call (decided, 2026-11-22, D226; plans
  4, 6 and 6b).** The same model can do very differently in different harnesses,
  and Sekisho sees one team, model and budget across all eight tools. So
  each model call records which coding tool made it, and its version, for
  reports only. Plan 4's `use` and `sekisho run` send a header of
  Sekisho's own naming the tool. Plan 6 records it, with the version read
  from the User-Agent, and plan 6b's reports group by it: what each tool costs
  per person, environment and model, its cache rebuilds (above), its
  refusals, and which versions are in use. A User-Agent alone can't be
  trusted: through any gateway but Anthropic's, Qwen Code sends
  `claude-cli/<its own version>` so that proxies allowing only Claude Code
  let it in. ACH sorts User-Agents by substring (`claude`, `opencode`,
  `codex`); Obot and LiteLLM keep them raw. Both would count Qwen Code as
  Claude Code. Research: `.private/research/coding-tool-attribution.md`.
  In detail **(our call, 2026-11-22)**:
  - the header is `x-sekisho-tool`, its value plan 4's adapter name
    (`claude-code`, `codex`, `gemini-cli`, `qwen-code`, `opencode`,
    `kilo-cli`, `pi`, `copilot-cli`). `use` writes it where the tool takes
    headers (Claude Code's `ANTHROPIC_CUSTOM_HEADERS`, Codex's
    `http_headers`, Qwen Code's `customHeaders`, the `headers` of
    OpenCode, Kilo CLI and Pi). `sekisho run`'s proxy sets it, replacing
    any copy, for Gemini CLI, which reaches Sekisho only through the run,
    and for Copilot CLI, which sends no custom headers (amended
    2026-11-25 while building it: the proxy rather than
    `GEMINI_CLI_CUSTOM_HEADERS`, so a value of the person's needn't be
    merged). The gateway removes it before the provider, as it removes
    its other `x-sekisho-*` headers. The `extAuthz` hook gets only the
    headers its `includeRequestHeaders` names, so plan 6 adds this one and
    the User-Agent there **(D227)**;
  - `extAuthz` checks the value against those eight names (anything else
    is `other`, none `unknown`), and reads the version from the User-Agent
    by that tool's rule: at most 32 characters of `[0-9A-Za-z.+-]`, else
    none. It takes a session ID from the headers that carry one (Claude
    Code's `x-claude-code-session-id`, Codex's `session-id`), never from a
    body. These reach the charges as metadata beside `key` and `person`,
    each read with a default, since a charge entry that can't be read
    drops the charge. The tool never decides access, budgets or prices,
    because any client can send any header **(D228)**;
  - the audit also keeps the raw User-Agent, cut to 256 printable ASCII
    characters, for forensics, as ACH and Obot do. Reports never show it,
    since Codex's carries the OS and terminal. Exports name the fields as
    OpenTelemetry does (`user_agent.original`, `user_agent.name`,
    `user_agent.version`) **(D229)**;
  - plan 6b's views: spend, cache rebuilds and refusals by tool, and a
    "tool versions in use" page listing each tool's versions with who uses
    them and when each was last seen, an inventory long before release 4's
    device agent. MCP calls get their tool from the same header,
    which plan 5 adds to the MCP endpoint's config where the tool takes
    headers, not from MCP's `clientInfo`, which older clients send only
    when a session starts **(our call, 2026-12-01, D273, amends D230)**.
    Claude
    Code's request class (`main`, `subagent`, `compaction`, `auxiliary`),
    sent only with `CLAUDE_CODE_GATEWAY_HINT_HEADERS=1`, waits for D225's
    spike, which checks that agentgateway handles those headers for every
    provider kind **(D230)**. Once it is recorded, plan 6b's reports count
    compactions per session beside cache rebuilds, so compaction thrashing
    shows: the "ext" post found Claude Code ending sessions after three
    refills in a row **(our call, 2026-12-03, D287)**.
- **Budget alerts by webhook (decided).** A budget can send an alert when
  spend first crosses a threshold in a window:
  - thresholds are 50%, 80% and 100% by default, editable per budget
    **(our call)**;
  - each alert is an HTTP POST of a small JSON body (budget, scope, spend,
    limit, threshold, reset date) to webhook endpoints the admin sets,
    each for the whole install or one environment **(our call)**;
  - **how they are sent (our call, plan 6 2026-12-21, D362; replaces a
    per-install secret and retries "for up to an hour"):** by Standard
    Webhooks: `webhook-id`, `webhook-timestamp` and a `webhook-signature`
    `v1` HMAC-SHA256 under a 32-byte `whsec_` secret **per endpoint**,
    with a 24-hour overlap when it is rotated; written to a PostgreSQL
    outbox in the transaction of the charge or quarantine that caused it;
    retried with backoff and jitter for about 24 hours; a redirect is a
    failure, 410 disables the endpoint, `Retry-After` is honoured up to 8
    hours; a delivery log without bodies, kept as long as usage records;
    test and redeliver; a disabled endpoint gets nothing, and nothing old
    when it is enabled again; sent only through `sekisho-outbound`, always
    over `https://`, to private hosts only when an admin allows it;
  - **formats and repeats (our call, D363; `teams` added 2026-12-28):**
    each endpoint has a `format`: `standard`; `chat`, a body with `text`
    alone, for Slack, Mattermost and Google Chat; names in it are defused,
    so that none calls a channel or passes for a link (our call,
    2026-12-28); or `teams`, an Adaptive Card, the body Microsoft documents
    for Teams' workflow webhooks. One alert per budget, window and
    threshold, with a severity; a per-person
    budget's alert names the person, in any format, only when the endpoint
    opts in;
  - alerts are recorded in the audit log and shown next to the budget.

  Sekisho doesn't send email in release 1 (section 5). A chat tool's
  webhook takes the alerts through the `chat` or `teams` format (D363); it
  could not take the signed JSON body as it was, which this text used to
  say.
- **Thresholds and alerts are built in plan 6, display currency and
  FOCUS in plan 6b (our call, 2026-12-21, D367):** plan 6 (audit,
  refusals, sessions, alerts and webhooks, export, traces) and plan 6b
  (money and spend) split the old plan 6.
- **Budgets on some models, and a warning before the end (decided,
  2026-12-07, D307).** A budget can name models: it then counts and
  refuses only requests for those, so capping the large models leaves
  people the cheaper ones once that cap is reached. A budget that names
  none covers every model, as before. Budget alerts (above) warn before
  the limit and, for a budget that names models, say which of the
  environment's models it leaves usable. The gateway never switches a
  request to another model itself: the 402 (D234) says the budget ran
  out, and the person or the tool chooses. Plan 6b builds it. Chosen over
  a gateway step-down to the small model, which changes answers without
  anyone choosing, loses the prompt cache and overlaps release 2's
  routing. Found in the Goldman Sachs thread (HN 50415628; research
  `.private/research/hacker-news-2026-12.md`, section 4). Obot's budgets
  belong to a model profile and can name models (`ab950ea6e`); ACH's,
  through LiteLLM, cover every model (`d74fb3c`).
- **Spend export in FOCUS format (decided).** Besides CSV and JSON, admins can
  export spend as [FOCUS](https://focus.finops.org/) (the FinOps Open Cost and
  Usage Specification), so FinOps tools can allocate it with the rest of the
  company's cloud spend. Environment, person and key travel as FOCUS tags,
  as do the environment's labels (section 9.2). Each spend record keeps the
  labels its environment had when the spend was recorded, so relabelling an
  environment doesn't move past spend, as with cloud cost-allocation tags
  **(our call)**. CSV and JSON exports carry the labels too.
  Release 1 targets FOCUS 1.5, the latest ratified version when plan 6 was
  written (D352; plan 6b builds it). It adds columns for the model,
  cache status and requester, which Sekisho already records. The export
  reports the recorded USD amounts (billing currency USD), and FinOps tools
  convert them as they do cloud bills **(our call)**. **Conformant
  (decided, 2026-12-21, D352):** FOCUS 1.5 says BilledCost must be 0 when
  the exporter doesn't invoice, and must not be estimated; Sekisho
  doesn't invoice, so BilledCost and EffectiveCost are 0, the amounts are
  in ListCost, ContractedCost and `x_` columns, and the docs say which
  column to sum. Plan 6b builds it, reading plan 6's `model_calls`.

### 9.7 MCP servers

- **Remote MCP servers** from the catalog are combined behind each
  environment's `/env/<name>/mcp` endpoint, with the environment's tool
  allow-lists enforced by agentgateway's `mcpAuthorization`. The endpoint
  also carries a tool for each A2A agent the environment lists (section 9.8).
- **Per-user sign-in to remote servers** (GitHub, Slack, Linear and so on):
  - The first time a user calls a server that needs OAuth, Sekisho runs the
    OAuth flow with that server.
  - Sekisho stores the user's tokens encrypted and refreshes them.
  - agentgateway gets the right token per request and per server through
    **token exchange (our call)**. Each remote server's target carries
    `backendAuth.oauthTokenExchange`, pointing at a Sekisho token endpoint.
    That endpoint takes a subject token that `extAuthz` made for this
    request (section 9.4, D255), never the user's own Sekisho token, and
    returns the user's stored token for that server. agentgateway's
    credential provider can't
    do this: it is keyed on a workload's SPIFFE identity, not on the user.
    Risk 1 (section 12) confirms the approach, with the MCP hook's header
    mutation as the fallback.
  - Admins can configure a static OAuth client for servers without dynamic
    registration.
  - **How it works (our calls, 2026-12-01, plan 5):**
    - **Connect links (D259)** work once, for 10 minutes, and only for
      the person they were made for. Opening one signs that person in at
      Dex in the same browser, so a forwarded link can't attach one
      person's account to another's. People get one after approving a client,
      from the `connect` tool on the endpoint, or with `sekisho
      connections` **(D272)**; the web UI's page comes in plan 7.
    - **A connection belongs to a person, a server, its URL and its scope
      cap (D260).** When an applied update moves a server, its old tokens
      are never sent to the new URL. Sekisho's client at a server is the
      admin's, else CIMD, else registered dynamically, in Obot's order.
      As in Obot, each connection keeps the client and endpoints that
      issued it, because a refresh token works only with its own client.
      An admin's client is tied to the issuer given with it, as MCP
      requires, so a server that changes its metadata never gets the
      secret. A sign-in that finishes late can't remove newer access.
    - **Sekisho finds out which servers need sign-in (D261)** by asking
      each applied one, without a credential, to start and to list its
      tools, and again daily. A server whose answer is unclear, whose
      host doesn't resolve or whose address isn't allowed is asked again
      after 1, 5 and then every 30 minutes **(decided, 2026-12-31)**, so a
      short DNS failure doesn't take its tools away for a day. No check in
      advance is reliable, as Obot
      found, since some servers refuse only a call. So a real challenge
      with valid metadata turns sign-in on, and later checks don't turn
      it off. An entry can decide it with `sign_in: auto`, `oauth` or
      `none` **(D278)**. Sekisho then doesn't ask the server, but checks
      its host and address daily **(the owner, 2026-12-31)**, and soon
      after the entry is new or its URL changes. One at an address that
      isn't allowed, or at Sekisho's own, is left out and checked again at
      the same 1, 5 and 30 minutes; the entry's setting counts once it
      passes. A failed lookup is tried again at those times and changes
      nothing, since it says nothing about the address and agentgateway
      resolves the name itself. A new entry is served until its first
      check, usually for under 30 seconds **(our calls, 2026-12-31 and
      2027-01-01)**. A server whose sign-in isn't known yet, or at
      one of Sekisho's own addresses, isn't served. A
      server that takes one header of the person's own, such as a
      personal access token, gets it the same way. One that needs several
      isn't supported in release 1, and Sekisho says so.
    - **A server's 401 or 403 never reaches the client (D262)**, which
      could otherwise start signing in to that server itself, past
      Sekisho. The stream hook answers with a tool error instead, with a
      connect link where one can help. Keys never get a link. Obot
      answers 403 so the client opens its own sign-in, which depends on
      the client's support. Plan 5 recorded which tools have it
      (2026-12-12, Task 17): none of the eight asks for more access after
      a server's 403 `insufficient_scope`, in the headless runs the tests
      drive. The condition for revisiting it, that most do, is not met.
    - **An internal MCP route (decided, 2026-12-07, D309).** On
      agentgateway v1.8.1 the stream hook never sees a server's 401 or
      403, or a failed exchange: they are the gateway's own errors (proved
      in plan 5's Task 2). So each environment's MCP route is two. The
      public one runs both hooks and proxies to a second gateway that
      listens only on `127.0.0.1:3001`, where the tool rules, the
      instructions transform and the targets are. The hook then sees a
      refusal as an ordinary upstream answer. The public route passes
      `extAuthz`'s answer on as `x-sekisho-*` headers, overwriting any a
      client sent, and no remote server receives them. Anything sharing
      the gateway's network namespace could call the internal port, so
      deployments give agentgateway its own. A server or agent at a
      loopback address is left out of the config, and Sekisho's MCP server
      refuses a request without a subject token. A rewrite in the gateway
      config alone was proved too, but Sekisho would never learn of the
      refusal: no connect link, no sign-in state, no wanted scopes. ACH
      (`d74fb3c`) and Obot (`ab950ea6e`) rewrite challenges in their own
      proxies, which see every answer.
    - **A failed exchange is a tool error too (our call, 2026-12-06,
      D295).** When agentgateway can't get the person's token for a call,
      it answers 400, 500 or 502 itself, in plain text. The stream hook
      turns that into the same tool error, naming the server from the
      tool's prefix. A token that has expired with no refresh token means
      signing in again.
    - **A 401 just after connecting doesn't end the sign-in (our call,
      2026-12-09, D312).** After a person connects a server, the gateway
      takes a few seconds to get the new config (about 5 s at 3,000
      environments), and a call made in that gap goes without a token. The
      server's 401 then says nothing about the token the person just gave,
      yet it marked the connection as needing sign-in. A connection made
      or changed less than 30 s ago is no longer marked by a 401; the
      person still gets the message and the link. The cost: a token that
      really was refused within 30 s of connecting is marked only by the
      next 401 after that.
    - **Sekisho checks a connection itself (decided, 2026-12-06, D289).**
      When a session starts or lists its tools, a server that refuses its
      token is just left out of the list, so the person would never learn
      why. Every session also reaches Sekisho's own MCP server, which then
      calls each of the person's connected servers with the stored token,
      at most once per connection every 10 minutes. A 401 marks the
      connection as needing sign-in, so the server leaves the list and the
      `connect` tool offers a link.
    - **No sign-in past Sekisho (decided, 2026-12-06, D291).** A server
      can ask a client to open a URL (URL-mode elicitation): a sign-in
      Sekisho never sees, which D262 exists to prevent. Sekisho removes
      that capability from what clients declare, and replaces any URL-mode
      request that still arrives with a tool error that names no URL. Form
      questions pass unchanged.
    - **A request that can be read two ways is refused (our call, 2026-12-29,
      D391).** The gateway builds `serde_json` with `raw_value`, so where it
      reads any JSON it takes an object that starts with the key
      `$serde_json::private::RawValue` for the JSON in the text under it. It
      also takes an array where an object of known fields belongs. In both
      ways a client could declare `url` past D291, or give a call an ID the
      guard didn't see. The guard answers such a request with 400 and -32600
      and records `invalid_request`: that key anywhere, since taking `_meta`
      or `url` out of an object can leave it first, or `params`, `_meta`, the
      capabilities or `elicitation` that are no object. No client sends these,
      and it is what D370 does for answers. JSON nested too deep, with a
      number out of range or half a surrogate pair gets the same answer; the
      gateway refused it before. A reader of our own that takes the key as any
      other was built and dropped: it is as blind to the text under it. What
      isn't JSON still goes on, for the gateway to refuse.
    - **Too big to read, so not passed on; headings can't be forged (our calls, 2026-12-14, D333, plan 5's review).** Sekisho reads each
      answer from a server before the client gets it, so an answer, or one
      event of a stream, that grows past 4 MiB before it ends is cut off
      there: a URL-mode request could hide behind padding, which D291
      would then miss. The call gets an answer of Sekisho's instead (D370;
      first it was only a 502). A server's kept text puts a space before
      each line of its own that starts with `[`, so it can't write a
      heading that reads as another server's. A connection counts for its
      own catalog entry only, not for another entry at the same URL.
    - **What can't be read isn't passed on, and no redirect is (our calls,
      D370, 2026-12-23).** Sekisho's parser fails on some messages a client
      reads, such as an object whose first name `serde_json` keeps for
      itself, so a URL-mode request in one reached the client, past D291.
      agentgateway also forwards a server's error status, body and redirect
      as they are. So Sekisho reads each answer as a client does (past a
      byte order mark, bytes that aren't UTF-8 replaced) and doesn't pass on
      one it can't parse, and it answers a redirect from a server or an
      agent with 502. An A2A answer whose headers show it can't be read gets
      502 too: any `Content-Encoding` but `identity` in any of the headers so
      named, two content types or one that isn't text. For MCP only an error
      status can be like that, because agentgateway decompresses a 2xx answer
      and writes it anew. What is found in the body ends the answer there, since
      its status has already gone out: earlier events still go on, then the
      call gets a tool error (or JSON-RPC error) to try again. A silent cut
      was rejected, because the client would only see a broken connection.
      - **Error statuses.** The MCP route asks for `accept-encoding:
        identity`, as the agent route does. The server's status and headers
        go on (but for the refusals Sekisho answers itself, D262), since they
        tell a client what to do next (404 start a new session, 405 no GET
        stream, 429 with `Retry-After`); only a body that can't be read is
        replaced, by the call's answer or, where no call waits, by
        `not_passed_on`. The first version gave a compressed error 502 and
        lost the status (second review). A 400, 500 or 502 in `text/plain`
        is one of those refusals, whoever sent it: agentgateway says so that
        it couldn't get a token. The body is read whatever its content type. JSON by its type has to parse; other text
        passes unless it starts like JSON, and an empty body always passes.
        Unreadable are a UTF-16 mark, a NUL, an escape sequence that picks a
        charset (a terminal's colours are fine), and any charset not known to
        be ASCII with more added. ISO-8859-*, Windows-125* and KOI8-* are
        read: Apache's own error pages say ISO-8859-1, and a request can't
        look like anything else in them. GBK, Big5 and Shift_JIS are not: a
        byte that is `\` in ASCII can be half a character there.
      - **A repeated key (our call, 2027-01-01, D403, issue #72).** An MCP
        answer that has the same key twice in one object, at any depth,
        counts as one that can't be read: the guard took the last value and
        a client may take the first (RFC 8259 section 4 calls the result
        unpredictable; I-JSON, RFC 7493, forbids it). Any key counts, not
        only those the guard acts on: a list of those would have to follow
        every protocol version, and a client acts on keys the guard doesn't.
        It costs honest servers almost nothing. The gateway reads a 2xx
        answer into its own types and writes it anew, so a repeat never
        gets past it there (read in the fork at `3bb4f713`, and its parser,
        rmcp 3.9.0, run on its own); only the body of an error status
        arrives as the server sent it. The parser is the one A2A uses, but
        MCP keeps its own limits: a batch is read, and nesting as deep as
        `serde_json` reads (about 125) instead of 64. The key
        `$serde_json::private::RawValue` is refused wherever it stands, as
        in a request (D391), not only as the first. So is
        `$serde_json::private::Number`: a client whose `serde_json` has
        `arbitrary_precision` reads the text under it as a number, so -32042
        could hide there (found in the review). A request may hold that one,
        since the gateway reads it as any other key. Envoy's MCP filter has
        such a check at any depth too, for requests, off by default; Obot
        refuses some keys in another case, and ACH has none.
      - **MCP tasks.** A task's state carries what an answer does: input it
        waits for, and the error or result it ended in. Claude Code declares
        tasks, so D291 covers `tasks/get` (answered with the refusal) and
        `notifications/tasks`. A notice that asks for a URL is dropped and
        its stream goes on: no one waits for an answer to it, and the
        client's next `tasks/get` says why. A batch is looked into as well.
      - **A2A answers.** An unrecorded context can be claimed by another
        person, so an A2A event with data that can't be read ends the
        answer, as a JSON answer does (D332). Answers are parsed as strictly
        as requests (no repeated key, no array), a missing content type is
        read as JSON, and an ID is recorded in either version's shapes, in
        the message of a status and in an error's `data`, under every
        spelling of its key. An `id` is a task's beside a context, a `status`
        that is an object or `kind: task`, but not beside `jsonrpc`, where
        it is the request's. An answer that names more than 1,000 IDs, or an
        error with more than 1,000 entries of `data`, counts as unreadable
        (third review): each ID is a write before the answer goes on, and
        the list let an agent hold a worker for minutes. A respelled key in
        an answer is recorded, not
        refused as in a request: agents do write `context_id`, and there is
        nothing to guess when all of them count. Still open: IDs in an
        answer of another type (`text/plain`), in a list, a history or
        another place (`metadata`, artifacts, parts), or over 1,024 bytes
        (`docs/a2a-agents.md`, Limits).

      Reading such a message more leniently was rejected: whatever parser
      Sekisho uses, a client may read more.
    - **Server URLs without a query (our call, 2026-12-06, D294).**
      agentgateway v1.8 keeps only the path of a target's URL, so a remote
      MCP server whose URL has a query, user info or a fragment is refused
      at sync, by `sekisho check` and when rendering.
    - **Servers' instructions are dropped by default (decided,
      2026-12-06, D296).** A server's `initialize` (and `server/discover`)
      answer carries `instructions`, text for the model. agentgateway
      v1.8 forwards it from every server, joined under `[server]`
      headings, and its only setting replaces the line before them. So
      any remote server an environment lists puts text of its choosing
      into every session, unreviewed: Notion's official server was found
      adding upsell text (Hacker News 50658093, 2026-11-26). Sekisho's
      endpoint delivers no server's instructions unless its catalog entry
      says `instructions: keep`, which admins review with the entry.
      Local servers talk to the tool directly, so this covers remote
      servers only. Tool descriptions still pass; checking them for
      changes waits for release 3 (section 5). ACH (`889ebdc`) leaves
      instructions to LiteLLM, and Obot (`ab950ea6e`) passes them,
      though its MCP response hooks could rewrite them.
    - **How (our call, 2026-12-06, D297).** Every environment's internal MCP route
      gets an `mcpGuardrails` expression processor on the `initialize`
      and `server/discover` responses, which agentgateway runs once on
      the merged answer. Its `transform` replaces `instructions` with
      text Sekisho writes, so agentgateway's merged text is never
      forwarded: splitting it at the headings isn't safe, since a dropped
      server can write a heading of its own and pose as one that was kept.
      The text is empty unless the environment lists a server whose entry
      says `keep`. For those, it is each server's instructions as
      Sekisho's MCP server last read them in that person's connection
      check (D289), under the server's tool prefix, at most 4,096
      characters in all (D302, below), and a server whose text has hidden characters
      (plan 3's check) gets none. `extAuthz` passes the text to the
      transform, base64-encoded in its answer, for those two requests
      only. A person's first session may lack a server's text until
      the check has run. Plan 5's Task 2 proves the transform and what it
      can read; if it can't read `extAuthz`'s answer, Sekisho serves
      agentgateway's `ext_mcp` hook instead. Either fails closed (D293).
    - **Kept text fits what clients keep (decided, 2026-12-07, D302;
      amends D297's caps of 4 KiB each and 16 KiB in all).** Clients add
      a server's instructions to every turn and cut them: Claude Code
      2.1.292 kept the first 2,048 characters and 2.1.296 and later keep
      4,096, Codex copies the text into every tool, and Pi shows the model
      its first line or none (Coral's source, `withcoral/coral`
      `287b3abb`, `crates/coral-mcp/src/instructions.rs`; not checked
      here). So the text Sekisho writes is at most 4,096 characters in
      all, counted in UTF-16 code units as a JavaScript client counts a
      string, headings included. Servers are filled in target order; a
      server whose text doesn't fit whole is left out, and a last line
      names it, so nothing is cut mid-sentence. A single server's text
      over the limit is kept as none, with a warning. Plan 4's e2e pins
      Claude Code 2.1.325, past the 2,048 cut. Coral itself never passes
      on upstream servers' instructions and holds its own to 2,048
      characters; ACH (`9e75cfb`) and Obot (`ab950ea6e`) set no limit.
    - **Kept text and conversations (our call, 2026-12-10, D316-D318).**
      D316: a kept server's text is also refused (kept as none) when it
      holds any zero-width, bidirectional or tag character anywhere, the
      strict check an instruction's text gets (D221), not only the critical findings of the
      Unicode scan: the text is in every turn of the model's context.
      D317: Sekisho's own conversation (an agent tool's `conversation_id`)
      exists and is shown only when the agent gave a task or context ID, and
      a message continues the agent's task only when the task's last state
      was `input-required`; otherwise it starts a new task in the same
      context. D318: so that `x-sekisho-instructions` can be composed from
      the method and the caller's rows, the public MCP route's `extAuthz`
      is given the first 32 KiB of the request's body (partial allowed).
  - **Scope caps (our call, 2026-11-17;** from the
    [credentials research](../../research/agent-credentials.md)**).** Any
    agent using the environment's endpoint can do whatever a stored token
    allows, within the tool allow-list, so admins can cap what the token
    allows:
    - a remote server's catalog entry may list the OAuth scopes Sekisho may
      request, and an environment may narrow that list for its own use;
      scopes are matched as exact strings;
    - Sekisho picks scopes as the 2026-07-28 specification's scope
      selection strategy says (the server's challenge, else its
      `scopes_supported`), keeps only those in the cap, and adds
      `offline_access` when the authorization server offers it;
    - a step-up (`403 insufficient_scope`) asks for the earlier scopes
      plus the challenged ones, as the specification says, but only
      within the cap. A challenged scope outside the cap gets no sign-in
      prompt: the call fails with an error naming the scope and the cap,
      and audit records it;
    - a token granted beyond the cap (by the token response's `scope`)
      isn't stored, and is revoked where the server supports revocation;
    - tokens are stored per user, server, URL and cap (D260), so an
      environment never uses a token granted under a wider cap, and a
      token never goes to a server that has moved. Narrowing a cap retires the
      tokens beyond it, and the user signs in again;
    - an entry without a cap behaves as the specification says and is
      shown as uncapped in the web UI. A server that ignores scopes can't
      be capped this way, and only its tool allow-list limits it.

    Neither ACH nor Obot caps scopes (read at ACH `f3e9348` and Obot
    `5e471f101`):
    - ACH keeps no per-user tokens for remote servers and leaves consent to
      the server's own OAuth broker;
    - Obot requests what the server challenges, or all of
      `scopes_supported` when nothing is challenged, and keeps every scope
      across sign-ins.

    Plan 5 builds the cap, including the catalog entry's field.
  - Users can see and disconnect their MCP connections.
- **Local (stdio) MCP servers** from the catalog are not run by Sekisho in
  release 1. `sekisho use` writes them into the coding tool's own MCP config,
  so they run on the developer's machine.
- **Both MCP protocol generations (decided).** The 2026-07-28 specification
  drops the `initialize` handshake and sessions. agentgateway v1.7.0 already
  negotiates it (its `crates/agentgateway/src/mcp/README.md`, read, not run):
  - a new client's `server/discover` goes to every server in the
    environment;
  - if all of them support the new protocol, the answers are merged;
  - if any doesn't, the error makes the client fall back to `initialize`,
    with sessions as before;
  - older clients always use the older protocol.

  Sekisho adds nothing to the MCP path for this beyond `iss` and the client
  registration order (section 9.1). Risk 12 tests both kinds of client.
  agentgateway turns off caching of proxied MCP results, so the new
  specification's cache hints can't leak one user's tool list to another.

### 9.8 A2A agents

- A2A agents are catalog entries with an endpoint. Each environment that lists
  one gets a route to it, with the same access checks as everything else,
  for clients that speak A2A themselves.
- **Every coding tool reaches them through MCP (decided, 2026-11-12).** Of
  the eight release 1 tools, only Gemini CLI has an A2A client, and it
  speaks A2A v0.3. So each A2A agent an environment lists also appears as a
  tool on the environment's MCP endpoint (section 9.7), as in ACH:
  - the tool takes a message and an optional conversation id;
  - Sekisho relays it to the agent over A2A, passes the agent's progress back
    as MCP progress notifications, and returns the agent's answer with the
    conversation id, so the model can continue the conversation;
  - `sekisho use` writes nothing extra: the MCP endpoint it already writes
    (section 9.10) carries the tools;
  - agentgateway has no A2A-to-MCP bridge, so Sekisho serves these tools
    itself, and needs an A2A client of its own;
  - quarantining the agent removes its tool with its route (section 9.9).
- **Sekisho serves the reviewed card (decided, 2026-11-17;** proposal 1 of
  the [A2A research](../../research/a2a.md)**).** Each catalog sync fetches
  the agent's card and pins it with the commit, so a changed card is an
  update an admin applies like any other (section 9.9), and descriptions
  reach models only once reviewed. Clients get that pinned copy from
  Sekisho (plan 5, with agentgateway's `directResponse`), with Sekisho's
  interface URLs and Sekisho's own `securitySchemes`, never the agent's,
  and without the agent's signatures, which the rewrite would break anyway.
  This also avoids agentgateway v1.7.0's doubled card paths (#3500, fixed
  only after v1.7.0 by #4329), keeps discovery working while the agent is
  down, and serves agents without a standard card path (#3018). The
  agent's MCP tool is described from the same card. How a sync fetches it
  **(our call, 2026-11-17, D283)**:
  - from the entry's `card_url`, or else `<url>/.well-known/agent-card.json`
    (the v1.0 path), trying `<url>/.well-known/agent.json` (v0.2) only when
    that answers 404;
  - through the address check for outside URLs (section 10), at most
    1 MiB, a JSON object with a `name` and either v1.0's
    `supportedInterfaces` or v0.3's `url`; the protocol versions and
    bindings it lists are kept for plan 5 and the UI;
  - an agent unreachable at its first sync is refused and listed; later, a
    failed fetch keeps the pinned card and is listed;
  - signatures aren't checked in release 1; signing the served card with
    Sekisho's key can come later.
- **How the tools work (our call, 2026-11-12,** from the
  [A2A research](../../research/a2a.md) and section 11**):**
  - **Each agent's tool has a name of its own** on the endpoint. ACH can
    call every agent's tool `send_message` only because each agent there is
    a separate MCP server. Plan 5 picks the names.
  - **The tool goes through the same checks as the A2A route:** access, the
    caller's identity and the record of the call happen once, in one place.
    ACH does this by having the tool call its own A2A route.
  - **Long tasks fit the coding tools' limits** (section 11). While the
    agent works, Sekisho sends progress at least every 20 seconds (D268), even
    when the agent reports nothing. A client that declares the MCP tasks
    extension (today only Claude Code) can be answered with an MCP task,
    which it polls until the answer is ready. Other clients get a plain
    call. Plan 5 settles when to answer with a task, and how a plain call
    ends when the agent outlasts the client's limit, for example by
    returning the task id with a second tool that fetches the answer.
  - **A dropped stream doesn't lose the answer:** Sekisho's A2A client
    resubscribes to the task or fetches it with `GetTask`. ACH can't, because
    LiteLLM sends these calls to v1.0 agents under the v0.3 names they
    refuse.
  - **Answers keep non-text parts:** data parts come back as JSON, and files
    as MCP resource links or embedded resources. ACH returns only text.
- **Agents with a service account (decided, 2026-11-15):** an A2A entry
  linked to a Sekisho agent serves its tool and route only to callers given
  Call access to that agent, in environments that list the entry; the agent
  works on its own identity and budget, and receives a signed token naming
  the caller with every call (section 9.14).
- Writing Gemini CLI's own remote-agent files, so it calls agents over A2A
  directly, comes after release 1 (section 13).
- **Caller identity is opt-in per agent (decided, 2026-12-01, D247),**
  for agents not linked to a Sekisho agent; linked ones always get it
  (D160). An agent's catalog entry turns it on (`caller_identity: true`),
  which admins review when they apply it. The agent's owner may be another
  company, so people aren't named to every agent. An agent without it sees
  one caller, so Sekisho refuses its list-tasks method. An end-to-end test
  shows the token reaching the agent. **How (our call, D266):** a 120 s
  ES384 token in `x-sekisho-caller` (D327; EdDSA until plan 5b), so `Authorization` stays free for the
  agent's own credential. It uses the session-token keys and JWKS, has
  `typ: sekisho-caller+jwt` and the entry's URL as `aud`, and holds the
  user ID, the environment and a key's ID, but no email, name or groups.
  Sekisho never takes one as a session token, even if an agent's URL
  equals an MCP resource. Plan 5b reuses it for linked agents.
- **Task IDs belong to the person who started them (decided, 2026-12-06,
  D290).** An agent that doesn't learn who calls sees everyone as one
  caller, so anyone who knew a task's ID could read, cancel or follow it.
  Sekisho records the task and context IDs each answer carries, with the
  person and environment, and refuses a `GetTask`, `CancelTask`,
  resubscribe, or a message continuing a task or context, that names an
  ID that isn't the caller's. The caller gets the same error as for an
  unknown task, and the agent never sees the request. This holds for
  every agent, since one that gets caller identity may not check it.
- **Push notifications are refused (decided, 2026-12-01, D248):** every
  push method, and a push configuration inside a send request. The served
  card doesn't offer push, and release 1 has no setting for it. Agents
  post updates straight to a URL the client chose, past Sekisho's checks,
  and it could be an internal address. No release 1 tool is known to use
  push.
- **How A2A works (our calls, 2026-12-01, plan 5):**
  - **Only JSON-RPC, v1.0 and v0.3 (D265)**, and only an allow-list of
    methods. An agent without a JSON-RPC interface on its entry's own
    origin gets neither a route nor a tool, and its entry says why. So
    does one at Sekisho's own addresses: it would loop, and a caller
    token made for it could be tried on Sekisho. ACH refuses such
    audiences for that reason. The body is parsed strictly. A repeated key is refused, because the agent
    could read the other copy, and so is a push key in any spelling
    protobuf's JSON accepts. The served card copies only named fields.
    **Spelling and encoding (our calls, D332, 2026-12-14, plan 5's
    independent review).** Sekisho reads only the exact spelling of the
    keys it needs (`method`, `params`, `id`, `name`, `message`,
    `configuration`, `taskId`, `contextId`, `referenceTaskIds`), but an
    agent's parser may fold case (Go's `encoding/json`, .NET) or accept
    protobuf's `task_id`, so it could be told an ID or method Sekisho never
    saw, past D290 and the push refusal. A request that spells one of them
    another way (any case, with underscores) is refused as `respelled_key`.
    The route also asks the agent for an uncompressed answer
    (`accept-encoding: identity`), and an answer with another
    `Content-Encoding`, or one that says it is JSON and isn't, ends with
    502, because its IDs could not be recorded and the caller would be
    unable to use their own task. D370 (section 9.7) extends this to events
    of a stream, repeated keys, arrays and unclear content types, and has
    every spelling of an ID in an *answer* recorded.
  - **An admin can give an agent a credential (D267),** one header, stored
    sealed, such as ach-agent's shared secret. Catalogs never hold one.
  - **Tools (D268):** `ask_<agent>` takes a message and an optional
    conversation ID. `agent_result` fetches an answer later. A plain call
    stops after 270 s, before Codex's limit of 5 minutes, and says how to
    fetch the answer. Clients that declare MCP tasks get a task after
    10 s. Progress is sent at least every 20 s. Conversation IDs are
    Sekisho's own, bound to the person, agent and environment, and work
    from any replica. After a dropped stream, Sekisho resubscribes, then
    polls `GetTask` until a permanent error, and never sends the message
    twice. Without a status message, the artifacts are the answer, with
    the chunks of each one joined.
  - **Tasks, in detail (our call, 2026-12-10, D319-D321).** D319: a call
    becomes an MCP task only for a client that declares
    `io.modelcontextprotocol/tasks` on that request, and only once the agent
    has named its task and 10 s have passed without an answer; the task's ID
    is the conversation ID (nothing new is stored, any replica answers),
    `pollIntervalMs` is 5000 and `ttlMs` is what remains of the
    conversation's 30 days (each poll renews it). It applies to `ask_<agent>`
    and `agent_result`. Each task request goes through `admit` with its A2A
    body. `tasks/cancel` sends `CancelTask`, since the person asked for it;
    `tasks/update` is refused, since a task asks for no input. D320: how the
    agent's states show: submitted and working are `working`; completed,
    input-required, auth-required, failed and rejected end the MCP task as
    `completed` with the result a plain call gives (an error result for the
    last three; the extension counts an `isError` result as completed);
    canceled is `cancelled`; an agent that can't be reached for one poll is
    `working` with a note; an answer that is no good, or an agent or person
    that is gone, is `failed`. A task that isn't the caller's, never was, or
    expired is the same error ("There is no such task."). D321: the inner
    MCP route sets `timeout.backendRequestTimeout` to 300 s. agentgateway
    gives an MCP backend 10 s by default, which cut off any call whose reply
    headers weren't sent within 10 s, so a plain call could never wait the
    270 s of D268 and a call could never become a task after 10 s.
  - **What an A2A route answers (our call, 2026-12-10, D313).** A task or
    context that isn't the caller's gets JSON-RPC error `-32001` with the
    request's id, at HTTP status 404, whether another person made it,
    nobody did, or it expired; some SDKs read the status and raise an HTTP
    error, which is the cost. An agent that doesn't exist, isn't listed,
    has no usable interface or is quarantined gets one 404, `no such
    agent`, after the credential and environment are checked.
  - **Who may call an A2A route (our call, 2026-12-10, D314).** An
    environment key, or a `sekisho token` or session token of a person who
    may use the environment. A token an MCP client got for the MCP
    endpoint is refused, since it is bound to that endpoint. No model or
    budget is checked.
  - **An A2A entry's page and credential API (our call, 2026-12-10,
    D315).** The entry page has an `a2a` object (`callable`, `version`,
    `reason`, `credential_header`), so an admin sees why an agent has no
    route. An admin sets or removes its credential with `PUT` or `DELETE`
    on the entry's `/credential`; the value is never answered, and a
    second `PUT` replaces the first.
  - **Sekisho's A2A client is its own (D269)**, for both versions:
    `a2a-client-lf`'s build runs a vendored `protoc`. The tool and the
    route share the same check (D106), applied to the exact bytes sent.

### 9.9 Catalogs

- A **catalog source** is a Git repository plus a ref, read with optional
  credentials that Sekisho holds. Sources sync on a schedule (hourly by default)
  and on demand. Each sync is pinned to a commit, and environments use the
  pinned version until an admin applies an update.
- **Supported formats:**

  | Kind | Format |
  |---|---|
  | MCP servers | Obot's catalog YAML (remote and local servers), plus a Sekisho format for fields Obot lacks |
  | Skills | Agent Skills directories (`SKILL.md`), as used by Obot's skill sources |
  | Plugins | Claude Code plugin directories and marketplaces (`.claude-plugin/marketplace.json`), including those Microsoft APM packs (`apm pack`) |
  | Prompts | Markdown files |
  | Instructions | Markdown files, one per instruction (below, "Instructions") |
  | A2A agents | Sekisho format |
  | Toolkits | Sekisho format |

- **How sources sync (our call, 2026-11-17;** after reading ACH `f3e9348`,
  Obot `5e471f101` and APM `v0.35.1`**):**
  - each source has one kind, as Obot keeps MCP catalogs and skill
    repositories apart: `catalog` (Obot's YAML and Sekisho's format, MCP
    servers, A2A agents and toolkits), `skills`, `plugins`, `prompts`,
    `instructions`, or `environments` (Git mode, section 9.2). A source
    is an `https` URL, a ref (a branch or tag; the remote's default
    branch when none) and an optional folder;
  - a source's first sync is applied at once, so pasted Obot catalogs show
    their entries straight away (section 2). Later syncs wait for an admin
    to apply them, the whole source at once. Obot applies every new commit
    itself; ACH pins a commit only when a resource names one;
  - an entry refused by a sync keeps the version environments have, and an
    entry gone from its source keeps its last version, marked removed, so
    no sync changes a running environment by itself;
  - Sekisho runs the server's `git`, hardened as ACH does: only `https`
    (`protocol.allow=never`, `protocol.https.allow=always`), the token in
    an `http.extraHeader` set through the environment, never the URL or the
    arguments; no submodules, no redirects, no prompts; the host checked
    as in section 10 and pinned with `http.curloptResolve`; at most 100 MiB
    checked out (Obot's default) and 5 minutes. Obot clones with go-git;
    a pure-Rust Git client would add far more dependencies than the `git`
    package in the image;
  - Sekisho keeps every file of the skills, plugins, prompts and
    instructions it syncs in PostgreSQL, once per SHA-256, so delivery
    never reaches the Git host (restricted networks, below). A file may be
    10 MiB and an entry 50 MiB in 5,000 files; symlinks, and paths that
    leave the entry's folder, are refused, as in ACH and Obot;
  - entry names are 1–64 lowercase letters, digits and single hyphens, the
    Agent Skills rule Obot applies to skills; an Obot entry's name is its
    `entryKey`, or its display name made into one;
  - a skill's name, and a local MCP server's name, is unique across the
    whole install, not only within its source **(decided, 2026-11-21,
    D217)**. These are the two kinds whose names reach a coding tool with
    no namespace: a skill's name is flat in Gemini CLI, Qwen Code,
    OpenCode, Kilo CLI and Pi (each settles a shared name silently by
    precedence), and a local server's name is a key in each tool's MCP
    config that also prefixes its tools' names. Prompts can carry a
    namespace in a subfolder, plugins have their marketplace, and
    toolkits, A2A agents and remote MCP servers are named by Sekisho
    itself. It is checked at sync: a skill, or an MCP server whose
    version runs locally, that takes a name another source's applied
    entry of that kind already holds is refused like any refused entry,
    the reason naming that source; the entry applied first keeps the
    name. The skills and servers inside a plugin are the plugin's, not
    catalog entries, and are left to delivery's clash check **(our call,
    2026-11-21, D218)**. ACH renames a clashing skill `<plugin>-<name>`
    or `<env>-<name>` on the developer's machine; Obot's names repeat
    freely and the last install wins; APM leaves two plugins with one
    skill name colliding (microsoft/apm#1120). Sekisho moves the clash to
    the admin's sync, where it is fixed once, and a skill keeps one name
    in every tool;
  - a text file with a character that APM calls critical (bidirectional
    overrides and isolates, Unicode tag characters, supplementary variation
    selectors) is refused; APM's warnings (zero-width and similar
    characters) are listed with the sync result;
  - catalog entries carry no secrets: a configuration value marked
    sensitive is refused, since delivered config files hold none (section
    6). Obot moves such values into its own credential store instead;
  - a marketplace's plugins come from its own repository; a plugin whose
    `source` is another repository is refused, with a reason that says to
    add that repository as a source of its own, so every commit Sekisho
    reads is one an admin chose. ACH follows such sources, resolving a
    branch to a commit at each sync;
  - a plugin's manifest is `.claude-plugin/plugin.json`, or `plugin.json`
    at its root, where `apm pack` writes it;
  - outside fetches at sync (container registries, agent cards) go through
    the same address check as Git, with each source's
    `allow_private_network`, and the request goes to the checked address;
  - a source syncs hourly (`SEKISHO_CATALOG_SYNC_INTERVAL`), only when its
    ref has moved, and on demand; one replica syncs a source at a time.
- **Toolkits (decided, 2026-11-17).** A toolkit is a reusable set of
  catalog entries, such as a FinOps toolkit of MCP servers, A2A agents,
  skills, plugins, prompts and instructions, that several environments can
  list. It is a catalog entry itself, read from Git, so a change to it is a
  new version an admin applies like any other, and it has an owner and can be
  quarantined. Toolkits hold catalog entries only, never models: models,
  default models, access, budgets, keys, labels and the notice stay on
  environments. ACH has no such set (its roadmap lists Environment
  composition as not planned, `e07f4a3`); Obot grants a whole MCP catalog
  or skill repository by an access rule, and its users ask for one bundle
  per skill (obot-platform/obot#8370). In detail **(our call,
  2026-11-17)**:
  - a toolkit is written in Sekisho's catalog format (`kind: Toolkit`) in a
    `catalog` source, with a name, a description and lists of MCP servers
    (each with an optional tool allow-list), A2A agents, skills, plugins,
    prompts and instructions; there is no source kind of its own;
  - its references are `name`, or `name@source`. A bare name means the
    entry of that kind and name in the toolkit's own source, when it has
    one; otherwise it follows the environments' rules (section 9.2) and
    must be unique among the other sources **(decided, 2026-11-18,
    D187)**: source names are each install's own, so a toolkit published
    in one repository can't know them, and a sibling it names must not
    break when another source holds the same name. References are bound
    to entries when a sync records the toolkit's version, and that
    version keeps them, so a source added later changes nothing. A
    reference that names no entry, or names one ambiguously, refuses
    that version, which leaves environments on the version they have.
    Environments keep the strict rule: an admin writes them for one
    install;
  - toolkits don't contain toolkits;
  - an environment delivers its own entries and its toolkits' entries,
    each once, so two toolkits that share a server don't give a coding
    tool that server twice (what obot-platform/obot#8370 asks about). When
    an MCP server comes with different tool allow-lists, the tools allowed
    are their union, as grants are additive in ACH and Obot alike; no
    allow-list allows every tool;
  - each entry is delivered at its applied version, and a quarantined
    entry leaves every environment as before. Quarantining a toolkit drops
    what only that toolkit brings; entries an environment lists itself, or
    gets from another toolkit, stay;
  - a source whose entries a toolkit lists can't be deleted, as for
    environments.
- **Instructions (decided, 2026-11-22, D220).** An instruction is a short
  text that every session of an environment loads, such as "run `make
  check`, not `cargo test`" or "never edit `migrations/` by hand". Release
  1 has an `instructions` catalog kind, which environments and toolkits
  list, and `sekisho use` delivers each instruction as a file of
  Sekisho's own that each tool loads (section 9.10). Today a team's
  standards live in each repository's `AGENTS.md`, and each tool reads a
  different file; no vendor offers team instructions across tools on a
  developer's machine. Cursor's Team Rules are server-side and for Cursor
  only, and Copilot CLI ignores GitHub's organization instructions
  (github/copilot-cli#1406). ACH added an `Instruction` kind on 2026-11-21
  (`7df2427`); Obot has none. Research and sources:
  `.private/research/instruction-files.md`. In detail **(our call,
  2026-11-22, D221)**:
  - instructions have a kind of their own, not a flag on prompts: a prompt
    is a command the person runs, and an instruction is always loaded
    (ACH split its `Prompt` kind the same way);
  - an `instructions` source holds Markdown files, one instruction each,
    named by the file; plain UTF-8, no frontmatter; synced, pinned,
    applied, owned and quarantined like any entry;
  - at most 4 KiB per instruction and 16 KiB per environment, toolkits
    included. Codex spends 32 KiB on all of a repository's `AGENTS.md`
    files, and studies of context files find that long or generated ones
    cost more without helping. Gloaguen et al. (arXiv:2602.11988) find
    human-written files useful mainly for non-standard practices.
    `docs/catalogs.md` tells authors to keep instructions few, specific
    and human-written, and to put long material in skills, which load on
    demand. ACH allows 23,900 bytes, with no reason recorded;
  - any zero-width, bidirectional or tag character refuses the
    instruction, at sync and again at `use`: D168 refuses bidirectional
    and tag characters in any entry but only warns on zero-width ones,
    and in always-loaded text they steer agents unseen in review (Pillar
    Security's "Rules File Backdoor", MITRE ATLAS AML.CS0041);
  - an environment's instructions keep their order, its own first, then
    each toolkit's in the order listed; one listed twice is delivered
    once.
- **Import from Obot:** the admin pastes Obot catalog repository URLs, and
  Sekisho adds them as sources. If the repositories contain Obot virtual MCP
  server definitions, Sekisho offers to create one environment per virtual
  server. Fidelity is best-effort, and differences are listed. In detail
  **(our call, 2026-11-17)**:
  - the URL forms Obot accepts work: `https://github.com/<org>/<repo>`
    with an optional branch after it, and any host's `…/<repo>.git` with an
    optional branch;
  - Obot's `npx`, `uvx`, `containerized` and `remote` runtimes are read;
    `openapi`, `composite`, remote URL templates and tunnels are refused
    with a reason; fields only Obot's hosting uses (egress rules,
    resources, start-up timeouts, `minObotVersion` and `maxObotVersion`,
    Obot headers) are ignored and listed;
  - each `type: vmcp` item becomes an offer: an environment with its
    components' MCP servers and each component's enabled tools as the
    allow-list. Tool prefixes, renamed tools, profiles, configuration
    policies and single-user servers have no Sekisho equivalent and are
    listed as differences.
- Sekisho reads catalogs that admins point it at; it doesn't ship or mirror
  Obot's public catalog, which has no licence file.
- **Exact versions for local MCP servers (decided, 2026-11-12).** A commit
  pins the catalog entry, not the code it runs. An entry that says
  `npx -y some-server` fetches whatever is newest on each developer's
  machine. That is how the 2025 `postmark-mcp` attack reached its users: one
  line added in a new release
  ([RedMonk on MCP and A2A registries](https://redmonk.com/kholterhoff/2026/10/19/mcp-a2a-registries-agents/),
  2026-10-19). So every local MCP server names an exact version of what it
  runs:
  - local servers use Obot's three runtimes: an npm package (`npx`), a Python
    package (`uvx`) or a container image. Sekisho's own format adds no other
    **(our call)**;
  - an npm package names one version (`name@1.2.3`), never a range, a tag
    such as `latest`, or a Git, URL or file source. A Python package names
    one with `==` or `@`, never a range or a Git or URL source **(our call)**;
  - a container image is delivered by digest. A tag is resolved to its digest
    at sync, with optional registry credentials that Sekisho holds, and the
    digest is pinned with the commit **(our call)**. Obot's own catalog uses
    tags (23 version tags and 2 `latest` among its 25 images, checked
    2026-11-12), so its entries still import;
  - an entry without an exact version is refused at sync, listed in the sync
    result with the reason, and can't be added to an environment. An update
    that drops the pin leaves environments on the version they have **(our
    call)**;
  - the same check applies to MCP servers that plugins declare, when they
    launch through `npx`, `uvx` or `docker` **(our call)**, and through the
    other package runners: `bunx`, `pnpm dlx`, `yarn dlx`, `npm exec` (or
    `npm x`), `uv tool run` and `pipx run`, each naming one exact version.
    A server started by a shell command line (`sh -c`, `bash -lc`,
    `cmd /c`, `powershell -Command`) is refused, since Sekisho can't check
    what it runs. Programs are known by their file name. Any other program
    runs the plugin's own files, unchecked **(decided, 2026-11-18, D188)**;
  - `sekisho use` writes the exact version or digest into the tool's config,
    and the lock file records it (section 9.10).

  Pinning a package doesn't pin its dependencies: `npx` and `uvx` resolve
  them at install time within the package's own ranges, unless an npm
  package ships `npm-shrinkwrap.json`. Plan 3 checks whether npm's
  `--before` and uv's `--exclude-newer` can hold the whole tree to the date
  an admin applied the entry. Image digests pin everything. Checked while
  writing plan 3 (2026-11-17; read in npm v11.21.1's and uv's docs and
  source, not run): both can. `npx` takes any npm setting and passes
  `before` to the resolver for the package and its dependencies, and `uvx`
  takes `--exclude-newer` into its resolver. Both apply only to packages
  read from a registry, which the exact-version rule already requires. So
  each applied entry records when it was applied, and `sekisho use` passes
  that time as `npx --before=<time>` or `uvx --exclude-newer <time>` (plan
  4, which proves it end to end) **(our call)**. Registry credentials for
  resolving image tags are set per registry host and kept sealed **(our
  call)**.
- **Owners (decided).** Every catalog entry has an owner: the person to ask
  about it and to tell when it is quarantined. The owner is kept in Sekisho
  and set in the UI or API, not read from the source, because a Git
  repository can't name Sekisho users reliably **(our call)**. It defaults to
  the admin who added the entry's source.
- **Quarantine, the kill switch (decided).** An admin can quarantine one
  catalog entry, with a reason. It then leaves every environment at once:
  - remote MCP servers and A2A agents (with the agents' MCP tools) drop out
    of the gateway configuration, within the 5 s target for config changes
    (section 2);
  - environments that list the entry keep listing it, marked quarantined, so
    lifting the quarantine restores them unchanged **(our call)**;
  - skills, plugins, prompts, instructions and local MCP servers already on
    developers' machines can't be reached from the server. `sekisho status` warns about
    them, and the next `sekisho use` removes them **(our call)**;
  - the owner and the admins are told through the same alert webhooks as
    budgets (section 9.6) **(our call)**.

  Quarantine and its lifting are audited. A quarantined entry can't be added
  to an environment. Neither ACH nor Obot has a quarantine. Plan 3 stores
  each quarantine and its lifting, with who, when and why; plan 5 drops
  quarantined MCP servers and agents from the gateway as it renders them;
  plan 6 turns the stored history into audit events and sends the alerts
  **(our call, 2026-11-17)**.
- **Publishing and browsing (decided, 2026-11-30, D238).** Admins
  publish catalog entries, and every signed-in person can browse what is
  published. Until now only admins saw the catalog: people saw only what
  their environments delivered, while `POST /api/v1/check/references`
  let them confirm a guessed name (plan 4's review, minor 7).
  - publishing is visibility only: apply still decides what environments
    deliver, and an entry that isn't published can still be listed in an
    environment. An admin publishes one entry at a time, at one of its
    versions **(decided, D239)**;
  - Sekisho numbers each new content of an entry (a new digest) 1, 2,
    3, …, and shows the source's own version beside it where the format
    has one, such as a plugin's `plugin.json` or a local MCP server's
    exact package version **(decided, D240)**;
  - every signed-in person browses published entries: name, kind, source,
    description, owner, published versions, and which of their own
    environments list it. Environment keys don't browse **(decided,
    D241)**;
  - people can read the files of every published version. Pending
    revisions, unpublished entries and quarantine reasons stay with
    admins and the entry's owner **(decided, D242)**;
  - only a version an admin has applied, now or earlier, can be
    published, so people never read content no environment could get. A
    published version stays put when a newer one is applied, and the
    admin pages flag an entry whose applied version is newer than its
    published one. Unpublishing hides the entry again. Only admins
    publish in release 1, not owners. A quarantined or removed entry stays
    listed, marked so, without its files; a published toolkit names its
    members, published or not, without their files. Publishing and
    unpublishing are audited (plan 6) **(our call, D243)**.

  Neither ACH (`7c29b8d`: people browse environments, never entries) nor
  Obot (`aa885305a`: synced entries are visible through access policies
  per registry or skill source, with no publish step and no version
  numbers) has this. Plan 7 builds it: the store, the API, and the admin
  and user pages **(our call, D243)**.
- **Checked in CI (decided, 2026-11-15).** `sekisho check <folder>` runs the
  rules a sync applies to a catalog source (the formats above, exact
  versions for local MCP servers) and, for Git mode, the validation an
  environment's YAML gets on save (section 9.2), without a server. A pull
  request then fails before Sekisho would refuse it at sync, as Obot's
  `obot mcp validate-catalog` and APM's `apm audit --ci` do. Checking that
  referenced entries exist needs the install, so `--server` adds that with
  the caller's session or environment key **(our call)**. Both run the
  sync's own library, and `--server` asks a route any signed-in person or
  key may call, `POST /api/v1/check/references` **(our call,
  2026-11-19, D212)**.
- **Restricted networks (decided, 2026-11-15).** An install works where
  developer machines reach only Sekisho and internal mirrors, as Obot
  documents for its own:
  - catalog sources can be internal Git mirrors;
  - the CLI fetches skills, plugins, prompts and instructions from
    Sekisho, which holds the pinned copy of each, never from their Git hosts (section 9.10);
  - an admin can set install-wide npm and Python package registries, which
    `sekisho use` writes into each local MCP server's environment
    (`NPM_CONFIG_REGISTRY`; `UV_DEFAULT_INDEX` and `PIP_INDEX_URL`, uv
    having deprecated `UV_INDEX_URL`), as Obot sets them on each server
    **(our call)**;
  - container images are pulled by digest from the registry their entry
    names, so a restricted install's entries name an internal registry, or
    its machines use a registry mirror.

  Sekisho doesn't mirror packages itself (section 5).
- **Plugins packed with Microsoft APM (decided, 2026-11-15).** A team that
  writes its agents, skills, commands and hooks with APM publishes them
  through Sekisho by committing what `apm pack` makes by default: a Claude
  Code plugin bundle (`plugin.json` with `agents/`, `skills/`, `commands/`,
  `instructions/` and `hooks/`, its dependencies' files included and
  checked against APM's lock file), and a marketplace listing when its
  `apm.yml` has a `marketplace:` block. Sekisho reads it as any other
  plugin; it doesn't read APM's own source layout (`.apm/`, `apm.yml`) or
  the portable Agent Plugins format (`apm pack --format agent-plugin`).
  What APM leaves out of a bundle, its dependencies' MCP servers and hook
  settings, comes into Sekisho as catalog entries of its own. Plan 3
  decides whether a sync checks the per-file SHA-256 hashes APM embeds in
  the bundle's `apm.lock.yaml` (read in APM `v0.35.1`'s docs, not yet
  tried). It does **(our call, 2026-11-17)**: a plugin whose
  `apm.lock.yaml` has `pack.bundle_files` is checked as `apm install`
  checks a bundle (APM's `verify_bundle_integrity`, read at `f574a62c`):
  every listed file present with its SHA-256 (with or without a `sha256:`
  prefix), no file outside the list but `apm.lock.yaml` and `plugin.json`,
  no symlink, no listed path that leaves the plugin. A plugin that fails
  is refused, since a bundle edited after `apm pack` no longer matches
  what APM checked against its lock file. A plugin without the lock file
  is read without the check.

### 9.10 Delivery to coding tools

- **Commands:**

  | Command | What it does |
  |---|---|
  | `sekisho login [url]` | Sign in (browser, or `--device` for the device flow; `--no-browser` only prints the link, for a browser on the same machine) |
  | `sekisho env list` | List the environments the user can use |
  | `sekisho use <env> [--target …] [--global]` | Install an environment |
  | `sekisho status` | Show what's installed, whether it's current, the user's spend, quarantined entries still installed, and unmanaged config |
  | `sekisho uninstall <env>` | Remove an environment |
  | `sekisho token` | Print a fresh token (the credential helper) |
  | `sekisho run <tool> [-- args]` | Start a coding tool behind a loopback proxy that keeps its token fresh, for tools that can't run a command for their key **(decided, 2026-11-19, D191)** |
  | `sekisho mcp <env>` | Run the local bridge to the environment's MCP endpoint, which coding tools start over SSH and in CI (plan 5, D280) |
  | `sekisho connections` | List, connect and disconnect accounts on remote MCP servers (plan 5, D272) |
  | `sekisho keys …` | Manage environment keys |
  | `sekisho agents …` | List the agents one holds a level on, their keys, and ask for tools for them (plan 5b, section 9.14) |
  | `sekisho grants …` | Approve or refuse the tools asked for agents, for entries' owners and admins (plan 5b, D340) |
  | `sekisho audit export` | Save audit records to a file (plan 6, D381) |
  | `sekisho check [path]` | Check catalog sources and Git-mode environments, offline or with `--server` (section 9.9) |
  | `sekisho logout` | Sign out |

- **What `sekisho use` writes for each target:**
  - the model base URL for the environment and the credential helper;
  - the environment's default model for the tool's API format, and its small
    model where the tool calls one in the background (section 9.2), so the
    tool never starts on a model the environment refuses **(decided,
    2026-11-10)**. A tool that speaks several formats, such as OpenCode, gets
    every format's default, and the first in the environment's model list
    becomes its starting model **(our call)**. For Claude Code, every model
    setting it reads (its main model, its Opus, Sonnet and Haiku defaults and
    its subagent model) is written from the environment's default and small
    models, since a host such as Scaleway knows no Claude names
    **(our call, 2026-11-13)**;
  - the environment's MCP endpoint, with no token in the file (the client signs
    in itself), or, over SSH and in CI, a local MCP server that runs
    `sekisho mcp <env>` (below, D279);
  - local MCP servers;
  - skills;
  - plugins (commands, agents, hooks, and the `instructions/` folder that
    APM's plugin bundles carry), namespaced by plugin, each translated by
    the tool's adapter **(decided, 2026-11-15)**, plugins' instructions
    as below;
  - prompts, as the tool's commands;
  - instructions (section 9.9, D220), as below;
  - the `x-sekisho-tool` header naming the tool, where the tool takes
    headers (section 9.6, D227).
- **Signing in to the MCP endpoint over SSH (decided, 2026-12-01,
  D279),** with no port forwarded. A tool's own sign-in returns to
  `localhost`, which over SSH is the wrong machine. ACH has people paste
  the callback URL or use `ssh -L`. Obot's sign-in helper also listens
  on a local port, and its FAQ suggests `mcp-remote` for clients that
  can't sign in. **How (our calls, 2026-12-01):**
  - **A local bridge (D280).** The tool starts `sekisho mcp <env>` as a
    local MCP server, and it forwards to the endpoint. All eight tools
    can be given local servers and then start as usual. Sending MCP
    through `sekisho run` instead would also make Claude Code and Codex
    start through it, and need a changing address in every tool's MCP
    config. The endpoint's address always comes from Sekisho, never
    from the folder. The bridge speaks MCP 2025-11-25 and earlier, so
    MCP tasks and servers that speak only 2026-07-28 need the tool's
    own sign-in. It starts an expired session again by itself and says
    that the tool list changed, so most tools can show a newly connected
    server without a restart.
    It never repeats a call that may have run.
  - **When it's used.** `sekisho use` picks it over SSH and in CI, and
    keeps that choice, except in CI. `--mcp-sign-in` changes it. A tool
    that can't finish its own sign-in always uses it.
  - **What each tool is given (our calls, 2026-12-11, plan 5 Task 16;**
    read at each tool's pin, `.private/research/mcp-delivery-per-tool.md`;
    ACH `a9d0384` and Obot `93411b823` write no client ID, have no bridge
    and detect no SSH**):**
    - the delivery document's `mcp` is there exactly when the environment
      has a remote MCP server or an A2A agent: `url`, and `client_ids`,
      each tool's pre-registered client by the tool's name. The CLI still
      reads an older document's single `client_id`, for every tool
      **(D324)**;
    - a project's `.mcp.json` is read by Claude Code and Copilot CLI alike,
      so both adapters write one value there: with the tools' own sign-in,
      the URL with no client ID or header, so each registers itself (CIMD)
      and the gateway can't tell the two apart; through the bridge,
      `sekisho mcp <env>` without `--tool`. A value of one tool's would
      make the other's install undo it, and Copilot CLI reads Claude Code's
      `oauth.clientId` as its own, whose redirect it can't use. Elsewhere
      each tool gets its own client and `x-sekisho-tool` **(D322)**;
    - the bridge's variables are passed by name, never by value: tools that
      hand servers their whole environment (Claude Code, Qwen Code,
      OpenCode, Kilo CLI, Pi) get nothing written; Codex gets `env_vars`,
      which skips an unset name; Gemini CLI gets the names in
      `security.environmentVariableRedaction.allowed`, since it always hides
      `*KEY*` variables from MCP servers (every variable in GitHub
      Actions) and expands `env` references from what it hid; Copilot CLI,
      which hands servers a few variables of its own, gets `${NAME}` for
      each set as `use` ran, and the docs say to run `use` again
      **(D323)**;
    - `GET /api/v1/me/environments/{name}/connections` lists an
      environment's servers that sign people in with the person's
      connection, for `sekisho connections` and for `use` and `status`,
      which name servers still to connect and never wait. A key's choice
      of the bridge is recorded in the lock but never reused, and never
      replaces a choice kept before; `--mcp-sign-in auto` decides again
      and keeps the result **(D325)**.
  - **In CI (D276)** the bridge uses `SEKISHO_KEY`, which no file
    holds. Without it, a key couldn't reach the MCP endpoint, so D249
    would have no use. ACH writes its key into each tool's config.
  - **A token for that endpoint alone (D281).** The bridge exchanges the
    CLI's access token at Sekisho (RFC 8693 with `resource`). The new
    token belongs to the same session, works only on that endpoint and
    expires no later. A refresh for the endpoint (RFC 8707) would
    rotate the login's refresh token and ask Dex each time.
- **Instructions on machines (our call, 2026-11-22;** read in ACH
  `fc69e6c`, Obot `1bdd468d5`, APM `6f1e56aae`, and each tool's source or
  docs, `.private/research/instruction-files.md`**):**
  - each instruction is written where its tool loads a file of Sekisho's
    own at every session start, never into a file the person or the
    repository wrote **(D222)**:

    | Tool | Project | Global |
    |---|---|---|
    | Claude Code | `.claude/rules/sekisho-<env>-<name>.md` | `~/.claude/rules/` |
    | Codex | `developer_instructions` in `.codex/config.toml` (allowed in a trusted project's config; sent as a developer message) | `~/.codex/config.toml` |
    | Gemini CLI | `.gemini/sekisho/<env>/<name>.md`, imported by an `@` line in a Sekisho block of `GEMINI.md` | an extension `~/.gemini/extensions/sekisho-<env>/` whose `contextFileName` holds them |
    | Qwen Code | `.qwen/rules/sekisho-<env>-<name>.md` | `~/.qwen/rules/` |
    | OpenCode | `.opencode/sekisho/<env>/<name>.md`, its absolute path in `instructions` of `opencode.json` | the same under the global config |
    | Kilo CLI | the same in `kilo.json` | the same in the global `kilo.json` |
    | Copilot CLI | `.github/instructions/sekisho-<env>-<name>.instructions.md`, `applyTo: "**"` | `~/.copilot/instructions/` |
    | Pi | `.pi/APPEND_SYSTEM.md` | `~/.pi/agent/APPEND_SYSTEM.md` |

    Each file starts with a heading naming its origin ("… (Sekisho
    environment `payments`, instruction `style`)"), so the model and the
    person can tell where it comes from. Codex and Pi hold one value per
    scope, so all of the scope's instructions are joined into it, each
    environment's in a marked section of its own, so environments never
    clash over the one value and text of the person's outside the
    sections stays (Codex's `developer_instructions`, 2026-11-27); a
    project's value replaces the global one there, which `use` and
    `status` say (D214). A `GEMINI.md`, `APPEND_SYSTEM.md` or
    `developer_instructions` the person already has is asked about before
    Sekisho adds to it (D202); Sekisho creates those files where there
    are none. OpenCode needs the absolute path because a relative entry
    is searched only up to the Git root (ACH's finding). Two environments
    delivering one instruction name with different content refuse the
    install (D215, D216); `status` reports instructions behind their
    environment and hand edits, as for any file;
  - Sekisho never writes a root `AGENTS.md`, `CLAUDE.md`,
    `.claude/CLAUDE.md`, `AGENTS.override.md` or
    `.github/copilot-instructions.md`, and never delivers a plugin's
    top-level `AGENTS.md` **(D223)**. These files belong to the
    repository. A `CLAUDE.md` would also stop Claude Code reading the
    repository's `AGENTS.md`, and `AGENTS.override.md` replaces it in
    Codex. ACH stopped writing a plugin's `AGENTS.md` into `CLAUDE.md` in
    v1.2.0 as a security fix, since a plugin author's text would then load
    in every session from a file the person commits. APM, ruler and
    rulesync generate root files, but for the repository's own owner;
  - a plugin's `instructions/` files (APM's `*.instructions.md`) go to
    the same places **(D224)**. One without `applyTo`, or with
    `applyTo: "**"`, reaches every tool. A narrower `applyTo` becomes
    `paths:` for Claude Code and Qwen Code and stays `applyTo` for Copilot
    CLI; the other five tools load no path-scoped files, so it is skipped
    there with the warning (D205). They don't count towards the 16 KiB
    (D221), being the plugin's and reviewed with it, but `use` warns when
    a tool's always-loaded text from Sekisho passes 16 KiB;
  - not used for instructions **(D225)**:
    - MCP server instructions: the MCP schema meant for help using a
      server's tools; Codex shows them as that server's tool namespace
      description, and Pi doesn't read them. Remote servers' own are
      dropped by default on Sekisho's endpoint (section 9.7, D296);
    - session-start hooks: code at every session start, JS or TS plugins
      for OpenCode, Kilo and Pi, and Codex caps hook context at 1,000
      tokens;
    - adding required instructions to each model request at the gateway,
      which no file can match (every tool, always current, and keys used
      without `use`), waits for release 2 after a spike (section 13).
      agentgateway v1.7.0's `prompts` isn't available in the `llm:`
      block, so Sekisho's `ext_proc` would have to buffer and rewrite
      request bodies. Tools would also count their context wrongly, and
      their side calls (titles, classifiers) would get the text too.
- **Targets in release 1 (decided, 2026-11-10):** Claude Code, Codex, Gemini
  CLI, OpenCode, GitHub Copilot CLI, Pi, Qwen Code and Kilo CLI. Each target
  has an adapter that knows that tool's files. Content a tool can't use is
  skipped, with one warning at the end. What the four added tools offer
  (checked 2026-11-10; fresh tokens are risk 8):

  | Tool | Model calls through Sekisho | Fresh token |
  |---|---|---|
  | GitHub Copilot CLI | Its own provider (since April 2026) in Anthropic, OpenAI or OpenAI Responses format, one per session | Runs a command (`COPILOT_PROVIDER_API_KEY_COMMAND`, version 1.0.84 on), but only from an environment variable; `providers.json` takes a fixed key only |
  | Pi | Providers in `models.json` with a `baseUrl`, in Anthropic, OpenAI, OpenAI Responses or Gemini format. MCP of its own since version 0.99 (`.pi/mcp.json`) | `"apiKey": "!command"` runs a command, like Claude Code's `apiKeyHelper` |
  | Qwen Code (a fork of Gemini CLI) | `modelProviders` in `settings.json`, in Anthropic, OpenAI or Gemini format. MCP servers as in Gemini CLI; skills in `.qwen/skills` | Reads its key from an environment variable only (`envKey`) |
  | Kilo CLI (a fork of OpenCode) | OpenCode's config format, in `kilo.json` | As OpenCode, but `{env:…}` and `{file:…}` resolve only in the user's global or managed config, never in a project's own file |
- **Project or global:** by default it installs into the current project
  folder; `--global` installs into the user's tool config. A folder, and
  the global scope, can hold several environments, and they add up:
  `use b` where `a` is installed adds `b`'s MCP servers, skills, plugins
  and prompts beside `a`'s, and each tool takes its models from one of
  them, since a tool session talks to one model route; two environments
  delivering different content under the same name refuse the install,
  and nothing is renamed **(decided, 2026-11-19, D215; this reverses the
  same day's one environment per folder, D190)**. Each tool's *model
  environment* is the first installed for it, or the one
  `use <env> --models` names; only it writes the tool's model settings,
  and model calls are charged to it, while each environment's MCP and A2A
  calls are charged to that environment. A clash is two environments
  writing the same file or key for one tool with different content; the
  same catalog entry at the same digest (one toolkit in both, say) is
  written once and counted for each, so uninstalling one environment
  never removes what another still delivers. Each environment's MCP
  endpoint is `sekisho-<env>`, so two never clash **(our call,
  2026-11-19, D216)**. The same catalog entry at another digest (one
  environment installed before the entry changed) is no clash either:
  the `use` writes the delivered digest, the entry's current version,
  for every environment that holds it, and lists it as updated **(our
  call, 2026-11-21, D219)**. ACH also unions environments, but renames a
  clashing skill `<env>-<name>`, lets the last install win for plugins,
  MCP servers and model settings, and counts nothing, so its uninstall of
  one removes files the other wrote. A project install and a global install of the same tool both
  stay, each with its own lock, and the tool layers them by its own
  precedence: in Claude Code the project's models and same-named MCP
  servers win, but a personal skill wins over a project skill of the
  same name. When the two are different environments, `use` and `status`
  list what the global one adds to a session in the folder and which
  install wins each shared name; nothing is refused, since the person
  may use both **(our call, 2026-11-19, D214)**.
- **Fresh tokens (risk 8, settled while writing plan 4, 2026-11-19).**
  Claude Code (`apiKeyHelper`) and Codex (`auth.command` on its model
  provider) run `sekisho token`. Gemini CLI (its gateway mode sends the
  key as `x-goog-api-key`), Qwen Code (`envKey`), OpenCode and Kilo CLI
  (`{env:}` and `{file:}` read once at start), Pi (its `!command` output
  cached for the process) and Copilot CLI start through `sekisho run`
  (D191, D194). Copilot CLI's `COPILOT_PROVIDER_API_KEY_COMMAND` runs
  before every provider request (its command reference, read
  2026-11-27), so it gets the run's key in `COPILOT_PROVIDER_API_KEY`
  instead, and the proxy, which keeps a fresh token in memory, also names
  it to the gateway **(our call, 2026-11-27, D232)**. Pi reads
  `models.json` only from its agent folder and takes its `baseUrl`
  literally, so the run's URL can't reach it, and caches a `!command` key
  for the whole process; so `sekisho use` writes a small fixed Pi
  extension, `.pi/extensions/sekisho-<env>.ts` (`<agent-dir>/extensions/`
  for `--global`), which only inside `sekisho run pi` reads
  `SEKISHO_RUN_URL` and `SEKISHO_RUN_KEY` and registers the environment's
  providers with `pi.registerProvider`, and `sekisho run pi` chooses the
  model with `--provider` and `--model`. Pi asks the person to trust a
  project before loading its extensions **(decided, 2026-11-27, D233)**. No tool's file holds a token. Codex ignores a model
  provider in project config, so it goes in Codex's home (D192); Claude
  Code's settings go in its local settings file, and its plugins arrive as
  a local plugin marketplace (D193), which `use` registers with Claude
  Code's own `claude plugin marketplace add` and `claude plugin install`
  (`--scope local` in a project, `user` globally) and `uninstall` takes
  away with `claude plugin uninstall` and `marketplace remove`, since
  Claude Code 2.1.325 registers neither from project settings without
  asking; without `claude` on `PATH`, `use` prints the commands
  **(decided, 2026-11-28, D235)**.
- **Plan 4's other calls (our calls, 2026-11-19);** the plan has the
  details:
  - `sekisho run`'s proxy binds `127.0.0.1` and answers only requests
    that carry its per-run secret, only under the environment's path. It
    forwards only to the gateway's origin and never follows a redirect.
    Inside a run, `sekisho token` asks the proxy (D194);
  - the CLI keeps one signed-in server at a time: signing in to another
    ends the first session (D196). Its server URL is `https://`, or
    `http://` to a loopback address, and redirects are never followed
    (D197);
  - `use` reads one delivery document and the files it names. A person
    who may use the environment, or that environment's key, can read
    them. Anyone else gets the same 404 whether or not the environment
    exists. `SEKISHO_GATEWAY_URL` says where clients reach agentgateway
    (D198);
  - each local MCP server's launch gets a publish-time cutoff at its
    entry's applied time where its runner takes an absolute one: `npx`,
    `npm exec`, `uvx`, `uv tool run`, and `pipx run` through its
    environment. `bunx`, `pnpm dlx` and `yarn dlx` take none, and `use`
    warns about them (D200);
  - every `use` removes what left the environment, quarantined entries
    included. It keeps hand edits and reports them, unless `--force`
    (which replaces or removes them). `--dry-run` shows the same list and writes
    nothing (D203);
  - plugins are namespaced by name. When one environment delivers two
    plugins with the same name, from different sources, each becomes
    `<source>-<name>`. Two environments' plugins are never renamed: a
    clash between them refuses the install (D204, D215);
  - content a tool can't use is skipped, with one warning. Plugin hooks
    are skipped everywhere but Claude Code (D205);
  - a project install is listed in a marked block of
    `.git/info/exclude`, never in the tracked `.gitignore` (D206);
  - before anything is written, every file is checked against its
    SHA-256 and scanned for hidden characters, and every path is checked
    (D207);
  - a tool that takes one provider per session gets Anthropic Messages
    when the environment has an `anthropic` default, else Chat
    Completions (D208);
  - refusals stay JSON unless a tool shows them badly (D209); a used-up
    budget's is D234's. Gemini's JSON-array stream is counted only if a
    release 1 tool sends it (plan 1c's M7, D210).
- **Where content comes from (decided, 2026-11-15):** skills, plugins,
  prompts and instructions (D220) come from Sekisho, as pinned at sync, so a machine needs to reach
  only Sekisho (section 9.9).
- **Lock file:** each install writes `.sekisho/lock.json` with the environment,
  catalog commit pins, each local MCP server's exact version or image digest
  (section 9.9) and a content hash per file. `sekisho status` detects
  drift and hand edits. Each lock is signed with HMAC-SHA256 keyed by a
  random secret in Sekisho's own config folder, and a lock this machine
  didn't write (one a repository carries, or a copied folder's) is never
  acted on: `uninstall`, `status` and `run` refuse it, and `use` starts
  afresh, asking about files in its way; a worktree gets its exclude block
  in the shared `info/exclude` **(decided, 2026-11-29, D236)**. Found by
  plan 4's review: `uninstall` wrote model settings taken from the lock,
  anywhere in the person's home. Files and settings in a tool's home or
  the person's home that several scopes deliver (a Codex profile, Kilo
  CLI's global providers) are removed only when no other install on the
  machine still holds them, from a list of installed scopes in Sekisho's
  config folder; Claude Code's marketplace is named per project,
  `sekisho-<env>-<8 hex of the folder>` **(decided, 2026-11-29, D237)**.
- **A tool's home that moves.** The variable that moves a tool's home
  (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GEMINI_CLI_HOME`, `QWEN_HOME`,
  `COPILOT_HOME`, `PI_CODING_AGENT_DIR`, `XDG_CONFIG_HOME`) can change
  between two commands. When a tool's home isn't the one an install used,
  `use` changes nothing. It names both folders and says to run `sekisho
  uninstall`, which cleans up the old one even with the new setting, then
  `use` again **(decided, 2026-11-30, D244)**. How it works **(our call,
  2026-11-30, D245)**:
  - the lock records each tool's home when its files there are written. A
    tool without one was installed in its default home, where every install
    went until then (the variables were dropped before they were read);
  - `uninstall`, `status` and the count of what other installs hold (D237)
    use the recorded home, and `status` also says that it moved.
    `uninstall` runs `claude plugin` there too; for a lock that doesn't
    record Claude Code's home, it follows the variable, as it did at
    install;
  - `sekisho run` refuses too: without its profile, Codex 0.169.0 called
    `api.openai.com` itself, past the gateway;
  - another spelling of a folder, or a link to it, isn't a move. A relative
    folder is ignored, as in ACH and the XDG specification, since the tool
    takes it from wherever it starts.
  ACH (`19db221`) records an absolute path for a folder its variable moved,
  and its state check accepts one only under the current folder. Sekisho's
  `uninstall` follows the signed record instead. Nothing similar was found
  in Obot (`aa885305a`).
- **Safety checks:**
  - every file is checked for hidden Unicode characters that could hijack an
    agent (as APM does);
  - paths may not leave the target folder (no traversal or symlink escapes);
  - archive size limits are enforced;
  - files the user owns are never overwritten without asking.
- `sekisho use` shows a per-item diff (`+ ~ -`) of what it changed.
- **Unmanaged config report (decided).** `sekisho status` reads each target
  tool's MCP server and plugin-marketplace config, at project and user level,
  and lists the entries Sekisho didn't install. It only reports, and only on
  the machine: nothing is sent to the server **(decided)**, and nothing is
  changed. Each adapter already knows its tool's files, so this reuses them.
  Finding these across a company, and blocking them, waits for the release 4
  device agent.
- CI and containers use `SEKISHO_URL` and `SEKISHO_KEY` (an environment key,
  best an agent's) with no config file.

### 9.11 Audit

- **Where records come from (our call, plan 6 2026-12-21, D355; replaces
  "agentgateway exports traces to Sekisho's OTLP receiver" as the source
  of the audit):** Sekisho's own hooks write each record to PostgreSQL
  where they already hold the fact: `extAuthz` for decisions, the
  rate-limit charger for model calls, the MCP stream guard for the
  server's status, `admit` for agent calls, the store and API for
  account and admin events. They are the system of record. OTLP spans are
  sampled, batched and dropped under load, so traces are enrichment only,
  joined to records by request ID, and the receiver is off unless
  configured.
- **Traces in TimescaleDB (decided, 2026-12-21, D349):** Sekisho runs an
  OTLP receiver and keeps agentgateway's request spans in a TimescaleDB
  hypertable in its own PostgreSQL, chosen knowing TimescaleDB supports
  PostgreSQL 16–18 only (hence D350, section 9.13). **How (our call,
  D356):** Sekisho never runs `CREATE EXTENSION timescaledb`; the
  operator installs and preloads it and `SEKISHO_TRACES=timescaledb`
  turns traces on, `serve` refusing to start, saying why, when the
  extension is missing. Only Apache-2.0 features (hypertables,
  `drop_chunks`, `time_bucket`); Sekisho runs its own retention; the docs
  state the edition, the Timescale License's service restriction and
  `timescaledb.telemetry_level=off`. Traces are kept 30 days by default
  (1–90, within the usage class). **The receiver (our call, D369):**
  OTLP/gRPC on the hooks' gRPC listener and OTLP/HTTP `POST /v1/traces`
  on the services listener (protobuf, gzip; JSON answered 415), a bearer
  secret made like the services secrets and rendered as the tracing
  policy's `backendAuth`, 8 MiB after decompression, only request spans
  with allow-listed attributes kept, duplicates ignored, and the gateway
  rendered with `randomSampling` and `parentNotSampled` true.
- **How records are kept (our calls, plan 6 2026-12-21):**
  - **D357:** typed columns; never a token, secret, prompt, answer or
    tool argument; names copied into the row and no audit table has a
    cascading foreign key; the client's address on security and account
    records, not on model calls; exports use OpenTelemetry names
    (semconv v1.46.0, GenAI v0.1.0, one mapping module), Sekisho's own
    under `sekisho.*`, with `schema_version`; an OCSF 1.10 mapping is
    documented; no CEF or ECS.
  - **D358:** append-only: no API edits or deletes a record, a trigger
    refuses `UPDATE` and `DELETE` on audit tables, retention only drops
    whole monthly partitions; admin and account events commit in the
    change's transaction; gateway-path records go through a bounded
    writer whose losses are counted, recorded and alerted; no request
    fails for audit in release 1.
  - **D359:** every authentication and authorization refusal is recorded
    with a closed reason code; identical refusals (actor, reason,
    credential, address, route, environment) within 60 s on one replica
    collapse into one row with a count, first and last time. The
    environment was added on 2026-12-29 (the owner's yes): without it, bad
    credentials tried in one environment and then in another left a record
    of the first only, and a search for the second found nothing. The price:
    one address can now hold about 16 groups for each environment that
    exists, not about 16 in all. By our estimate from the code, one that
    names some 625 environments fills the 10,000 groups a replica holds;
    past that, rows are written singly with a warning, as before (a client
    with many IPv6 /64s could already do this). The actor was added on
    2026-12-22: without it one row could name a person for another
    person's refusals. An IPv6 address counts as its /64 here (also
    2026-12-22), so one machine with a block of addresses can't make a
    row for each; the row keeps the first refusal's full address. For
    `account.*` refusals the target is in the key too (D376). Since
    2026-12-26 an admin's reads (`audit.viewed`) collapse too, the one
    success that does, with the filter in the key: otherwise each page
    read would be a row.
  - **D360:** the log of the log: admin reads of others' records,
    exports (with the file's SHA-256), replica starts and changes to the
    log level, retention and legal hold are recorded. No hash chain in
    release 1. (There is an auditor role since D382.)
  - **D364:** each model call is one `model_calls` row written by the
    charger, unique on its request ID; the row and the budget charges
    commit together and a repeated charge changes nothing. It keeps the
    four token counts and spends apart (null when the provider gives
    none), the coding tool, version, session, the raw User-Agent, the
    credential's ID and the environment's labels as they were; daily
    totals are kept apart (`spend_daily`).
  - **D371:** how D364's charge behaves at its edges (plan 6, Task 6).
    A call without a price, an answer nobody counted and a failed call are
    `unpriced` rows without a cost, never a cost of 0; a server log warning
    names each unpriced model once per process. A cost part nobody knows is
    null; the total is what the budgets were charged. The request's start
    decides the row's month and day, the time of the charge its budget
    window. The replica that relays an answer charges it: the stream hook
    is told whom to charge by `requestAttributes`, rendered with the
    descriptors' own entries and the charge secret. A report is complete
    when it has an output count above 0, and a status (a buffered answer)
    or a `finished` measure that says the answer ended (a count of 0 is
    decided when the answer ends, D410); any other never charges on its own, so a host that
    sends its usage in every chunk is charged its last count, not its
    first. Another replica keeps an incomplete report (at most 4,096) and
    charges it only when the relaying one is gone: a request's ID starts
    with its replica's 8 hex digits, and the table `replicas` (renewed
    every 10 s, gone after 60 s) says which run. It waits at most 24 hours,
    or 65 minutes for a gateway on an older config. `estimated` means
    Sekisho counted; it is false when the provider's final counts were
    seen. Where only agentgateway has a price, its catalog cost is used.
    Charges use at most a quarter of the database pool, which `extAuthz`
    shares. Known limit: a relaying replica killed mid-answer leaves the
    report's smaller figure, or no charge; closing it takes plan 8's shared
    tallies.
  - **D365:** an MCP tool call keeps the server's HTTP status, its
    JSON-RPC error code and `isError` apart from what the client saw,
    its outcome by OpenTelemetry's MCP rule; an agent call is recorded
    once, by `admit` (D106), its status added when it ends.
  - **An agent call's request ID (decided, 2026-12-25, D372):** `admit`
    makes it, 32 random hex digits, never one the client sent, and writes
    the call's record with it, whether the call came by the A2A route or
    by an agent tool. On the route, `extAuthz` returns it as metadata
    (`extauthz.request`; the agent never gets it) and `requestAttributes`
    hands it, with the charge secret, to the stream guard, which sets it
    as `extproc.sekisho_request` for traces and writes `agent.call_ended`
    under it when the call ends, with no status if the agent never
    answered. Not the guard's own ID: it sees neither the request's body
    nor a refused call, and an agent tool's call has no guard. A gateway
    on an older config passes no ID: the guard then writes no end row and
    logs a warning. Known limit: a replica killed mid-call leaves no end
    row.
  - **An MCP tool call's request ID and record (decided, 2026-12-25,
    D373):**
    - the stream guard on the public MCP route makes the ID (32 random hex
      digits, never one the client sent) and sets it as
      `extproc.sekisho_request`: it alone sees the whole request and the
      server's result. `extAuthz` gets at most 32 KiB of the request and
      never the result;
    - it writes one record, when the call ends. A call that ended without
      a complete answer (the client went away, a stream broke) is
      `unknown`, **whatever its HTTP status**: a stream's 200 comes before
      its answer. Known limit: a replica killed mid-call leaves no record;
    - an agent called through a tool: the public route passes the ID on in
      `x-sekisho-request`, over any copy the client sent, and only
      Sekisho's own MCP server receives it. The agent calls made under
      that tool call, however many, each keep an ID of their own (D372)
      and store the tool call's as `parent_request_id`. The trace ID is
      stored where there is one, as extra information: it is missing when
      tracing is off and the client sends none, and a client can choose
      it;
    - `tasks/get` and `tasks/cancel` have no tool-call record, so an agent
      call made for one has no parent, rather than one that isn't there;
    - fetching an agent's card has no ID and no record: the gateway
      answers it and no agent runs.
  - **D374:** whose answer an MCP call's record shows (plan 6, Task 7).
    agentgateway writes errors of its own where a server gave none, and
    nothing marks them, so the guard knows them by their exact words or
    form (constants in `mcp_guard.rs`, checked at every version bump):
    - a stream that broke off, or a call the gateway couldn't send, is
      `unknown` with no JSON-RPC code: the server may have had the call.
      The first keeps the 200 it began with, the second has no server
      status;
    - no token for the server, or a session the gateway doesn't know, is a
      failure with no server status, since no server got the call;
    - a tool the caller's limits or grants leave out has no server status
      and is also an `access.refused` with `tool_not_granted`;
    - known limits: a malformed MCP request the gateway refuses is
      recorded with the gateway's status as the server's; a server's error
      of the very same form is taken for the gateway's; and an error an
      agent words in a 200 is `success` in `agent.call_ended`.
    A tool grant has an ID of its own (`agent_tool_grants.id`), which stays
    when the tool's definition changes; the record's `definition_sha256`
    says which definition was approved.
- **M3 (decided, 2026-12-21, D354):** refusals are recorded (failed key
  use, `delegation_refused`, refused exchanges, refused gateway
  requests), and the server's log level becomes a setting
  (`SEKISHO_LOG`, and an admin setting at run time, recorded).
  **How (our call, 2026-12-26, D354):** the level is `error`, `warn`, `info`
  or `debug`, for Sekisho's own lines; the libraries' stay at `info` or
  quieter, since `rmcp`'s `debug` lines hold prompts and answers. A level an
  admin set wins over `SEKISHO_LOG` on every replica, which reads it every 10
  seconds; clearing it goes back to the variable.
- **What is recorded:**
  - model calls: who (a person, or an agent with its key's creator),
    environment, key, model, tokens, cost, status; input, output, cache
    reads and cache writes are kept as separate counts and spend, as in
    Obot's LLM audit log, for the cache-rebuild report (9.6)
    **(our call, 2026-11-17)**; the coding tool, its version, the
    session where the tool sends one, and the raw User-Agent (9.6, D226,
    D228, D229);
  - calls to agents: the caller, the agent, environment, status;
  - MCP tool calls: who, environment, server, tool, status;
  - access decisions: refusals, with the reason;
  - admin changes: who changed what, before and after;
  - **account events (decided, 2026-12-01, D274)**, never with a token:
    a person approving an MCP client, connecting or disconnecting an
    account at an MCP server, and making a key that can use their
    connected accounts (D249). They show who gave which client or key
    access, which matters when a key leaks. Plan 6 records them.
    **What each holds (our call, 2026-12-01, D275; revised that day
    after reading ACH and Obot):** the person, the time, the
    environment where there is one, the **outcome**, the client's
    address (D277) and its User-Agent (at most 256 characters). Refused
    attempts by a known person are recorded too: a denied approval, a
    link opened by someone else, scopes beyond a cap. Both projects
    keep the address and User-Agent, and ACH also records failures.
    Neither records client approvals. An approval adds the
    client's name and ID, how it registered and where its answer went.
    A connection adds the server, its URL and the scopes granted. A key
    adds its ID and name. When Sekisho itself ends a connection (a
    changed cap, a moved server, offboarding), that is recorded as a
    disconnection with the reason, so the record shows when access
    ended.
    **Whom a record is about (decided, 2026-12-25, D375):** when someone
    else ends a person's session or connected account, the record's actor
    is who did it, an admin or Sekisho itself (`system`), and its target
    is the person. People read the records where they are the actor, the
    person behind an agent, or the target, so they can see that an admin
    ended their access.
    **How these are written (our call, 2026-12-25, D376):** a change's
    record commits with the change. What changes nothing has no
    transaction to join and goes through the bounded writer: a refused
    sign-in, approval or connection, and a delegated token. So does a
    denied device sign-in, though it changes the code's status: nobody is
    signed in there, and two requests make one (after Task 8's review). Those
    refusals collapse as D359 says, `account.*` ones per target too, so
    nobody can fill the table by failing to sign in and no row counts
    refusals about two people. A session's opening is recorded, which
    ties a session to the address that redeemed its code; its end carries
    the stored reason word for word; an idle session is ended and
    recorded before the purge deletes it (from plan 6's Task 11 on, one past
    its absolute end, every minute, D366). A person who is only a record's
    target doesn't see the actor's address, User-Agent, credential, coding
    tool, request ID or trace ID.
    **Admin changes to a person's keys and groups (decided, 2026-12-25,
    D377):** these are about the person too. The record of a key made,
    suspended or revoked, or of a group joined or left, targets the person,
    names the key or group, and is among the records they can read.
    **How admin changes are recorded (our call, 2026-12-25, D378):** each
    commits with its change and holds the state before and after, in types
    made for the record that name their fields one by one and have no
    secret; a state over 16,384 bytes is replaced by a note of its size. A
    call that changes nothing leaves no record. A group's changes are one
    record per person or agent, never the member list. A probe that finds
    new read-only tools leaves one record for the server, so a server can't
    fill the table by renaming tools. Identity provider groups or an email
    that change at a sign-in are recorded, since those groups can make
    someone an admin; so are the ways to become an admin outside the API
    (the first setup, a setup link, `sekisho admin-link`). Connectors live
    at Dex, so their records go through the bounded writer once Dex has
    answered, and say that the config was replaced, never what it holds;
    when Dex may have made the change but never answered, the record's
    outcome is `unknown` (after Task 9's review). Deleting a connector Dex
    no longer has still ends its people's access, so a deletion that
    failed halfway is finished by sending it again; that record commits
    with its change and says `already_gone`. A person's identity
    provider groups get about 14 KiB in a state, not a list's usual 2 KiB,
    so the group that made someone an admin isn't cut off (same review).
    **A setup link's password is recorded before Dex has it (our call,
    2027-01-02, D411, issue #76).** Dex is no part of the database's
    transaction, and a database that failed just after Dex took the password
    left no record. So one with the outcome `unknown` is committed first, and
    if it can't be, Dex isn't asked. A second with the same request ID says
    how it ended: `success` with the link's use, or through the writer if that
    transaction fails (under the same record ID, so a commit whose answer was
    lost is no second row), or `failure` where the password is surely not set.
    Where Dex never answered, or answered with an error, the `unknown` stands
    alone: Dex v2.46.1 gives the same error for a password its database refused
    and for one it saved with the answer lost. Lost if the database stays down:
    only the second. This is how HashiCorp Vault audits a request and its response.
    The link's row is let go for the first commit and claimed again, since
    holding it while waiting for a second connection could use up the pool. Not
    chosen: the writer alone, which loses the record in a crash, and a
    table of intentions with a sweep, which is more to keep for one event.
    Two exceptions to "nothing changed, no record": a setup link's password
    that wasn't set (D411), and deleting a local account again, so that a retry
    after a database failure is recorded.
    The use of an agent's key, of a delegated token and of an agent is in
    the call records, so its log lines drop to `debug`.
    **Providers, environments, catalogs and settings (our call, 2026-12-26,
    D378):** the state before is read under the lock the change is made
    under. A secret that is given (a provider's key, a source's token, a
    registry's password, an MCP client's secret, an agent's credential) is
    always recorded as replaced: Sekisho doesn't compare it with the one it
    has. A catalog sync is recorded only when it found something new, and a
    failed one never, since its report says why; an apply, which is what
    changes environments, always has a record of its own. A new owner of a
    catalog entry is recorded. An environment's access groups have a record
    of their own, with room for about 14 KiB of them; a longer list says it
    was cut. Git mode has its own events instead of its source's, is turned on
    in one transaction, and records each commit it applies; an environment
    that commit left as it was has no record. Deleting an environment
    records each of its keys not yet revoked as revoked (`no_environment`),
    and names its budgets. The quarantine history kept before plan 6 is
    copied once, at its original times, before the server listens (D177); it
    doesn't say which revision was quarantined.
    An environment's record names the fields that changed and the models,
    entries and tools added and removed, so a change past a list's cut still
    shows. A save that loses a race to another change of the same
    environment is tried again, three tries in all, before it answers 409,
    so a Git mode commit isn't skipped. An MCP client's issuer with user
    info, a query or a fragment is refused, since the audit would keep a
    password in it for good.
    **As built (our call, 2026-12-26, D378):** a URL in a record has no
    user info, query or fragment, since one saved before those were refused
    can still hold a password. Control characters in an environment's
    description and notice, line breaks included, are recorded as spaces;
    `changed` still names the field. Offboarding hands over environments
    and entries in `user.offboarded` alone, with no `environment.updated`
    or `catalog.entry_owner_changed`. An environment's largest state is
    about 16,370 of the 16,384 bytes, so a new field in it, or a higher cap,
    needs the sum done again.
- Prompt and response contents are not recorded in release 1.
- Admins browse and filter by user, environment, key, model, coding tool,
  server, tool and time, and export NDJSON or CSV. Users see their own
  events. **How (our call, plan 6 2026-12-21, D361):** `GET
  /api/v1/audit/events` and `/api/v1/audit/calls` page by an opaque cursor
  bound to its filter (100 a page, at most 1,000), newest first by
  `(occurred_at, id)` for browsing, or oldest first by `(recorded_at,
  id)` for a SIEM's pull, serving only rows recorded more than 5 s ago
  and before any transaction still writing to the audit began (amended
  2026-12-26): a row's time is when it was inserted, and it can commit
  after later ones, for example while it waits for a budget. An open
  transaction that doesn't write to the audit holds nothing back. A row can
  be written a day after it happened, so a pull and an export bound
  `recorded_at`, not `occurred_at`, and exports that adjoin have no gap. The
  same routes stream NDJSON or CSV exports of at most 31 days, formula cells
  guarded, whole numbers left as they are. A person's query is limited to
  their own records server-side, those that target them included (D375, D377).
  **Reading (our call, 2026-12-26, D381):** each filter exists only for the
  records that have its field; another is refused, never ignored. A person
  who names any other ID as the actor, the person behind an agent or the
  target gets the same 403 whether or not it exists. A filter on a field
  that is left out for them (D376) doesn't match those records, since a match
  would confirm it. An admin's reads leave one `audit.viewed` per filter and
  minute; it targets nobody, so people aren't told that an admin read their
  records: an investigation shouldn't warn its subject. An export holds names
  and addresses as the record does. It reads in short pages, so a slow client
  holds no database connection; one that is cut ends in an error, never
  cleanly (so none is given over HTTP/1.0, which can't show it), and its one
  `audit.exported` says so. A replica that is killed
  during an export leaves no record of it. The CLI only exports; browsing is
  the web UI's (9.12).
  **Who reads everything (decided, 2026-12-27, D382, D383):** admins,
  auditors (9.1) and audit keys. A pull that runs as a person stops when
  their session ends (D353), and once they lose the role it goes on with only
  their own records, with no error. So a SIEM uses an **audit key**: it reads
  the three audit routes and nothing else, and gets everything or a 401.
  **Details (our calls):** `sekaudit_<id>_<secret>`, shown once and stored
  hashed, in a table of its own that the gateway's hooks never load; made,
  listed and revoked by admins only; it always expires, after 90 days
  unless `expires_at` says otherwise and after 365 at most; two keys may have
  one name, so one can replace another without a gap. It is checked in the
  database at each request and at each page of an export. It isn't tied to
  the admin who made it: offboarding them lists the keys they made
  (`audit_keys_made`) instead of revoking them, since a SIEM that goes silent
  hides what it is there to show, and the key only reads (an agent's key,
  which acts, is revoked: D336). What an auditor or a key reads is recorded
  as an admin's reads are; a key is an actor of its own kind, `audit_key`.
  Tried on any other API route, a key is refused and the refusal names it, so
  that a leaked one can be found and revoked. An auditor may read a request's
  trace (D349), as an admin may; an audit key may not.
  An audit key can't be limited to some of the records in release 1.
- **Retention (decided, 2026-12-21, D351; replaces "90 days by default",
  our call):** three classes: security records (refusals, sign-in,
  account and admin events) 365 days, usage records (model, MCP and agent
  calls) 90 days, daily spend totals 400 days, each settable, plus a
  legal hold that stops every deletion. Offboarding never deletes audit
  records. PCI DSS 10.5.1 asks for 12 months of security records; SOC 2
  audits often cover 12 months.
  **How (our call, 2026-12-26, D351):** security records can be set from 90
  to 3,650 days, usage records from 30 to 730, daily totals from 90 to 3,650.
  A month's records go together once the last of them is old enough, so one
  is kept up to 31 days longer; there is no further margin, and a shorter
  setting acts at the next hourly run. Each month is dropped in one
  transaction with its record, which takes the lock that changing a setting
  takes, so nothing more goes once turning on the hold has answered. A table
  in use is left for the next run, a setting that can't be read deletes
  nothing, and the time is the database's. The hold covers what retention
  deletes, for the whole install, not used-up sign-in state or what an admin
  deletes. A model call's ID, which keeps a repeat from being charged, goes
  only after its month, when no report can come any more. The end of an agent
  call is kept as a security record. Log level, retention and hold are three
  resources, so saving one can't undo another.

### 9.12 Web UI

- **Admin pages:**
  - environments, with editor, owner, status and spend;
  - models and providers;
  - catalog sources and entries, with owners, quarantine and publishing
    (section 9.9, D238), and toolkits with their members;
  - users and groups, including local accounts, their setup links and
    offboarding;
  - environment keys, with the day each was last used (D407);
  - agents, with their groups, keys, budgets and who has Run, Call and
    Manage;
  - budgets, spend, cache rebuilds, alerts and FOCUS export, each by
    coding tool too, and the coding tool versions in use (9.6, D230);
  - audit, with export and, when traces are on, a request's trace
    (D361, D349), and the audit keys (D383); who is an auditor is set with
    the users (D382);
  - settings (sign-in methods and the session lifetime, how long people's
    keys last (D405), Git mode,
    gateway, alert webhooks with their delivery log, test and
    redeliver, the log level, retention and legal hold; D351, D353,
    D354, D362).
- **User pages:**
  - my environments, with how to connect;
  - the catalog: browse what is published, with each entry's versions and
    the files of published versions (section 9.9, D241, D242);
  - my keys, with the day each was last used (D407);
  - my agents: those I may run, call or manage, with what each allows;
  - my spend and limits, by coding tool;
  - my MCP connections;
  - my activity: my own audit records, including refusals (D361) and
    those that target me, an admin's changes to my keys and groups among
    them (D375, D377). An auditor sees everyone's here, with export and a
    request's trace, and no admin page (D382).
- **No chat interface (decided, 2026-12-26, D380):** Sekisho builds none.
  An admin can set the address of the chat app their people use, and the
  UI then shows a Chat link to it; with no address set there is no link.
  The public docs get a guide, tested before release, for connecting one
  chat app to an environment's model endpoint with an environment key.
  Everyone using the app shares that key, so spend, limits and audit are
  the key's, not each person's, until release 3 (section 13). ACH does the
  same with a link and also accepts each user's identity from a chat front
  end; Obot has no chat interface and documents Open WebUI with one key.

### 9.13 Deployment

- **Try it:** one Docker Compose file starts Sekisho, the gateway agent with
  agentgateway, Dex and PostgreSQL. It signs in with a local admin account
  created from the bootstrap secret.
- **Production:** a Helm chart deploys Sekisho (two or more replicas), the
  gateway agent with agentgateway, Dex (two or more replicas) and an external
  PostgreSQL. Secrets come from Kubernetes Secrets or files.
- **An admin-only listener (decided, 2026-11-15):** with `SEKISHO_ADMIN_LISTEN`
  set, the admin API and the UI's admin pages answer only there, so the Helm
  chart can keep them on an internal Service; admins still sign in on every
  request. Unset, everything stays on `SEKISHO_LISTEN`, as in the try-it
  bundle. The Agentic Identity Broker keeps its admin port internal and
  leaves authentication to a proxy in front; Obot and ACH serve one port
  (plan 8).
- **Restricted networks (decided, 2026-11-15):** the docs describe an install
  without internet access: internal Git mirrors as catalog sources, mirrored
  images, package registries for local MCP servers, a forward proxy for
  Sekisho's own outbound calls, and identity providers and model providers
  it can reach (section 9.9).
- **Stopping (decided, 2026-11-18, D189):** on SIGTERM `sekisho serve` drains
  for a bounded time. The admin API and `extAuthz` stop taking connections,
  and gateway agents' long polls answer at once. agentgateway relays each
  answer through the `ext_proc` stream guard, so ending a stream cuts the
  client's answer: running streams get `SEKISHO_SHUTDOWN_GRACE` (default
  20 s, up to 1 h) to finish, while the gRPC hooks keep serving so finished
  streams still report their usage. Streams still running then are ended
  with a 503, as a revocation ends one, and new ones are refused; their
  tallies finish, so the rate-limit service charges their estimates.
  Sekisho waits up to `TALLY_WAIT` plus 2 s for the charges still being
  recorded, then exits. The default fits Kubernetes' 30 s termination
  grace; an install with longer answers raises both. ACH bounds its drain
  the same way (`ACH_SHUTDOWN_TIMEOUT`); Obot leaves SIGTERM to leader
  election. Found by `make e2e`'s SIGTERM check: a gateway agent's 30 s
  long poll kept `serve` from stopping within Docker's 10 s.
- **PostgreSQL 18 (decided, 2026-12-21, D350):** the pin moves from 19 to
  18 for the whole project (tests, e2e, docs), so TimescaleDB 2.32 can
  keep traces (D349, section 9.11). No migration needs 19; `uuidv7()`
  needs 18. Everything but traces works on plain PostgreSQL 18 with no
  extension.
- **Releases:** Sekisho publishes a server image, CLI binaries for macOS, Linux
  and Windows, and checksums. Each Sekisho release names the agentgateway
  version it was tested with.

### 9.14 Agents (service accounts)

Decided 2026-11-15, after reading the Agentic Identity Broker (`a87afa98`),
ACH (`f3e9348`) and Obot (`7df51969c`). Shaped like Databricks' service
principals.

- **An agent is a service account (decided):** an identity of its own, not
  a person. Admins create it, with a name and a description. It runs as
  itself, with keys it owns, its own access to environments, its own spend
  and budget. Nothing about it breaks when the person who set it up leaves.
- **Three kinds of access (decided),** each given to users and groups
  separately; a person can do only what they were given:
  - **Run:** use the agent's identity: create, rotate, suspend and revoke
    its keys, and start a coding tool as the agent;
  - **Call:** send the agent work, through its tool on the environment's
    MCP endpoint or its A2A route (section 9.8);
  - **Manage:** edit the agent's name, description, budget and A2A link,
    and give or take Run and Manage. Only admins give or take Call
    (D300, below).

  Admins can do all three on every agent.
- **No one gets more access through an agent (decided, 2026-11-15,** after
  Google Cloud's service-account guidance and OWASP's ASI03**):**
  - **Run never reaches further than the person's own access.** A key
    someone creates for an agent can only be for an environment that person
    can use, and stops working (`invalid`) while they can't; a coding tool
    started as the agent reaches only environments both may use. Google
    warns against letting people act as a service account with more access
    than their own; Databricks allows it.
  - **Only admins change what an agent reaches:** they put agents in
    groups, and so give them environments. Manage doesn't, so a Manager
    can't give an agent environments they can't use and then Run it.
  - **Only admins give Call (decided, 2026-12-06, D300).** A called
    agent works with its own access, which may reach further than the
    caller's, so Call lends the agent's access: a contractor with Call
    could have an agent fetch what only the agent's environments reach.
    Run is bounded by the person's own access, so Managers keep giving
    Run and Manage; only admins give or take Call. Chosen over letting
    Managers give it and documenting the risk, and over refusing a call
    when the caller can't use the agent's environments, which would break
    agents meant to do what their callers can't. Found in Alter's Hacker
    News thread (HN 50176908; research
    `.private/research/hacker-news-2026-12.md`, section 5). Obot's
    agents acting for users (ADR 2026-11-20, `ab950ea6e`) accept that
    an agent "may reach things for a user that they can't reach
    themselves", and any administrator sets who; Snap requires a
    restricted tool to be allowed for both the agent and the person.
  - **An agent's memory is its own (our call, 2026-12-06, D301).** In
    release 1 agents run where their owners deploy them, so Sekisho can't
    partition what an agent remembers between callers. It gives the
    agent what it needs to: the caller in a signed token and A2A tasks
    per person (D290). Plan 5b's docs tell agent builders to keep each
    caller's memory and tasks apart by the token's caller, and never to
    answer one caller with another's data. Release 2's per-session agents
    share no storage between people.
  - **Agents start read-only; a tool's owner approves its destructive
    tools (decided, 2026-12-07, D306).** A new agent's keys reach only
    the MCP tools whose annotations say `readOnlyHint: true`, and every
    other tool is granted to the agent one at a time. Granting a tool
    whose annotations don't say it is read-only, or say
    `destructiveHint: true`, also needs the approval of the catalog
    entry's owner (section 9.9). The MCP specification calls annotations
    untrusted hints, so they only set the default: the grant is the
    control, and an annotation that changes after a grant doesn't widen
    it. Plan 5b builds this on D155's tool lists. Found in Snap's MCP
    gateway (HN 50620120; research
    `.private/research/hacker-news-2026-12.md`, section 3), where a new
    agent starts with read-only permissions and a destructive tool needs
    both the agent's team and the tool's owner. Neither ACH (`d74fb3c`)
    nor Obot (`ab950ea6e`) reads tool annotations for an agent's default
    access.
  - **A called agent knows who called it.** For an A2A entry linked to an
    agent, Sekisho sends the agent a signed, short-lived token naming the
    caller with every call in release 1, so the agent can refuse work the
    caller may not ask for and keep callers' tasks apart. This closes, for
    linked agents, what section 9.8 makes opt-in for others (D247). Audit
    records the caller of each call. The agent still works with its own
    access; an agent that acts on behalf of the caller, with the caller's
    consent, comes with release 3's consent flows (Entra Agent ID offers
    both modes).
  - **Agent keys expire:** every key an agent owns has an expiry, at most
    90 days, and is rotated by a Run holder. Google Cloud blocks
    service-account keys by default in organisations created since May
    2024, in favour of workload identity, which Sekisho adds in release 2.
- **Where agents run (decided):**
  - **Release 1:** wherever their owners deploy them (CI, Kubernetes, a VM,
    a laptop). Sekisho gives them an identity and relays calls to them, as
    ACH does. Nothing is started per session: a conversation is A2A's
    context id, and the agent keeps its state.
  - **Release 2:** Sekisho can also start an agent for each session, in an
    isolated workload built with release 2's hosted MCP servers, running as
    the agent's service account. Obot does this for Claude cloud sessions
    only (Claude Environments, experimental, after two earlier designs it
    removed); Sekisho's is not tied to one coding tool (section 13).
- **Details (our calls, 2026-11-15):**
  - **Environment access** works as it does for people: an admin puts an
    agent in Sekisho groups (never an identity provider's), and it reaches
    an environment when one of its groups is among the environment's access
    groups. An agent can't sign in through Dex, can't be an admin, can't own
    environments or catalog entries, and can't hold access to other agents.
  - **Keys:** an agent's keys are environment keys whose owner is the agent:
    `sek_` tokens with the same lifecycle and the same limits as any key
    (section 9.5), but always expiring within 90 days. Each key records the
    person who created it, and stops working (`invalid`) while that person
    lacks Run on the agent, can't use the key's environment, or is disabled,
    and is **revoked** when they are offboarded (D336, 2026-12-14: revoked,
    not only invalid, so a leaver who returns doesn't revive the copy of a
    secret they made) or after 7 days in that state (D408, section 9.5);
    another Run holder issues a new one. Agent keys never
    use personal connections. Rotating makes a new key with the old one's
    limits and ends the old one within 24 hours. In release 2, workload
    identity swaps a pod's or CI job's token for the agent's short-lived
    key, so no secret is stored. No OAuth client-credentials grant in
    release 1.
  - **Starting a coding tool as the agent (our call, 2026-12-14, D342):**
    `sekisho token --as <agent>` and `sekisho run --as <agent>` exchange the
    person's session (RFC 8693) for a token with `sub` = the agent, `act.sub`
    = the person, `sid`, one environment and a `typ` of its own, at most an
    hour and never past the session, so no agent key lands on a laptop. Every
    request re-checks the session, Run, both parties' use of the environment
    and the agent's rules; only the model and MCP paths accept it, and a
    linked agent refuses it because an agent holds no Call (D341). Sent to
    `/oauth/revoke`, it ends the person's session, as an access token does
    (our call, 2027-01-01). This
    reverses RFC 8693's order for Obot's `act` (Obot: `sub` = user,
    `act` = agent): here the agent is the subject, because its access and
    spend are what apply.
  - **Spend:** the agent's model calls are charged to the agent. Budgets can
    be set on an agent across all its environments or within one, as on a
    person (section 9.6). Work an agent does when called is charged to the
    agent, not to the caller.
  - **Call:** an agent can be linked to one A2A catalog entry, its address.
    A linked entry's tool and A2A route serve only callers with Call
    access, in environments that list the entry. Entries not linked to an
    agent keep environment access only. The caller's signed token reuses
    Sekisho's session-token signing keys and JWKS, with the agent as its
    audience; plan 5 settles its claims (D266) and plan 5b reuses it.
  - **Audit** names the agent on everything it does, with the key and the
    key's creator, and the caller of every call to it. Giving or taking Run,
    Call and Manage and putting agents in groups are admin changes.
  - **Offboarding** a person lists the agent keys they created, which are
    revoked (D336), and, for each agent they held access to, who else holds
    Run and Manage; an agent whose only Manager leaves stays with the admins.
  - **Plan 5b,** after plan 5, builds agents and narrower keys: Call needs
    plan 5's MCP endpoint and A2A client.
  - **How plan 5b builds it (our calls, 2026-12-14, D334–D348;** research
    `.private/research/plan-5b-*.md`**):**
    - **D334:** an agent is a `users` row with `kind = 'agent'` plus an
      `agents` row, so keys, groups, budgets, spend and the hooks' payer work
      unchanged; the store enforces that it has no Dex identity, isn't an
      admin, owns nothing and holds no access to agents.
    - **D335:** Run, Call and Manage are rows for a user or a group name;
      admins hold all three; only admins write Call rows or put agents in
      groups.
    - **D337, D338:** a key may list the models, MCP servers, A2A agents and
      tools it reaches, as IDs and original tool names; no list is "no
      limit", an empty list is "nothing"; `extAuthz` writes
      `x-sekisho-mcp-tools`, which one `require` rule on every inner route
      reads, so the gateway config doesn't grow with keys.
    - **D339, D340:** an agent key reaches the tools that Sekisho's own
      probes saw as read-only (`readOnlyHint` true, `destructiveHint` not
      true; unknown is not read-only), plus tools granted to the agent. A
      ratchet keeps a tool once seen not read-only out of the default. Every
      grant needs the entry owner's (or an admin's) approval and is tied to
      the definition's digest: a changed definition stops the grant until
      it is approved again. An A2A entry counts as one non-read-only tool.
    - **D341:** the caller token gains `kind` and `act`; a linked agent
      always gets it; an agent principal holds no Call.
    - **D343, D344:** see section 9.1 and D331.
    - **D347 (decided, 2026-12-15):** a Manager may set or clear the link that
      gates Call; see section 14.
    - **D345:** audit is plan 6's; plan 5b emits `tracing` events named
      `audit` where this section says audit records.
    - **D346:** the limits and the read-only default are enforced in the
      header and in `sekisho`'s own tools and A2A routes, not only in
      `mcpAuthorization`.
    - **D348 (our call, 2026-12-17):** a tool counts as read-only only when
      `readOnlyHint` is true and `destructiveHint` is absent or false (a hint
      that isn't a boolean counts as not read-only). Sekisho probes each
      remote MCP server that needs no sign-in anonymously, every 10 minutes
      and backing off after failures; a server that needs sign-in or was
      never probed gives an agent no tools. A server whose URL moves sends
      its approved MCP grants back to requested. An unlinked A2A entry needs
      a fresh `*` grant for an agent key, and a linked one is never callable
      by an agent (D341). An approval binds the digest current when it is
      written, unless the approver names the digest they read (409 if it
      changed). The grant routes name an entry by kind, source and name. A
      requester can't approve their own request unless they are an admin.
      Tool descriptions shown to owners have control and hidden characters
      replaced.
    - **D396 (2027-01-01, issue #73):** the digest covers the whole
      definition, fields Sekisho doesn't know included, so a new field of the
      specification is covered from the start. The owner decided that `_meta`
      counts but for its trace keys (`traceparent`, `tracestate`, `baggage`),
      that `icons` count, and that unchanged tools keep their grants through
      the upgrade. Our call: the digest has a format prefix, so an old one
      never equals a new one; the first probe that finds a tool's old digest
      unchanged moves the tool and its approvals to the new one, once
      (`tool_grant.carried_over`), and never again after that. A tool missing
      at that probe needs a new approval when it returns, even unchanged:
      what the earlier release didn't store could have changed since; `grants
      pending` lists stale grants too; `sekisho grants approve` shows the
      definition, asks, and always sends its digest. The specification lets
      `_meta` and `icons` change on every listing; no honest server was found
      that does (15 public servers, 45 tools, three listings each).
      Others: ACH (`9881c9ca`) has no tool fingerprint; Obot (`ad06e340`)
      fingerprints catalog entries, leaves out description, icon and metadata
      as mere copy, and accepts old digests at an upgrade. Sekisho counts them,
      since a model reads the description and `_meta` can say who may call a
      tool; the open SEP-3681 covers `_meta`
      but not icons.
- **How the others do it:**
  - The Agentic Identity Broker registers an agent as an OAuth client that
    acts only for people who consented to it; its tokens name both. Sekisho's
    agents act for themselves. Acting for a person who consented stays with
    release 3's trusted chat bridges (section 5).
  - ACH's agent identity is a made-up person in a `KeyGrant`, who must sign
    in by hand once; who may act as it is decided by Kubernetes RBAC on
    `KeyGrant`s. It has nothing like Call or Manage.
  - Obot's API keys belonged to people when this section was written. Since
    2026-11-17 (`983270cfb`, ADR `adr/2026-11-17-agent-identities.md`, read
    2026-12-14 at `d8f648939`) it has general service accounts: a principal
    of its own, created and keyed by admins only, matching no wildcard or
    group, with scopes and server IDs per key, no maximum key life, and
    keys that outlive an admin who copied them. Sekisho's differ in who may
    Run, Call and Manage an agent, the 90-day cap, creator-bound keys and
    the read-only default.
  - Databricks has service-principal User and Manager roles; Sekisho adds
    Call, because its agents can also be called.

## 10. Security requirements

- Provider keys, MCP OAuth tokens and Git credentials are encrypted at rest
  (AES-256-GCM with a key supplied to the server), including the copies of
  provider keys in stored gateway configurations (section 9.4).
- **Keys that can be rotated (decided, 2026-11-15).** Today one install key
  seals everything, and a sealed value doesn't say which key sealed it, so
  the key can't be rotated without re-encrypting every record; ACH's key
  "must never change" for the same reason. Before release 1 (plan 8), each
  sealed value names the data key that sealed it, and data keys are wrapped
  by the install key, so rotating either key never re-encrypts every
  record. In release 2, AWS KMS, Azure Key Vault or Google Cloud KMS can
  wrap the data keys instead, as Obot offers; the Agentic Identity Broker's
  envelope encryption needs AWS and DynamoDB.
- Environment key secrets are stored hashed and shown once.
- **Dependencies at least 14 days old (decided, 2026-11-27; D231).** A
  crate version is used only once it has been published for 14 days, so
  a hijacked or broken release is usually yanked before it reaches
  Sekisho; indirect dependencies in `Cargo.lock` too. Since Rust 1.100,
  Cargo enforces it at resolution: the repository's
  `.cargo/config.toml` sets `registry.global-min-publish-age = "14 days"`,
  and the resolver's default, `incompatible-publish-age = "deny"`, skips
  younger versions unless the lock file already has them.
  `pin-versions.sh --lock --since HEAD` still checks each lock file
  change, since a version already in the lock passes Cargo's check.
- Hooks fail closed by default (section 9.5).
- Clients can't override controls:
  - Credentials a client sends are **stripped** before the request goes
    upstream, so a Sekisho token never reaches a provider and a client can't
    substitute its own provider key. They are stripped, not refused, because
    Claude Code sends its Sekisho token in both `Authorization` and
    `x-api-key`.
  - A key reaches only the provider's model endpoints, with POST; no other
    path or method carries the provider's key upstream (section 9.4).
  - Request fields that try to change spend accounting or guardrail settings
    are refused, as ACH does.
- Coding-tool config files hold no long-lived secrets. Tokens come from the
  credential helper, or from the client's own OAuth sign-in.
- The CLI keeps its refresh token in the operating system's keyring (macOS
  Keychain, Windows Credential Manager, Linux Secret Service) **(our call)**,
  never in a file (section 6). Many headless Linux machines have no keyring.
  There, the user signs in again when the token is needed (the device flow
  works over SSH). Plan 4 settled the details **(our call, 2026-11-19,
  D195)**: on Linux without Secret Service the CLI uses the kernel's
  keyutils session keyring, which lasts until logout and works over SSH;
  with neither, it stores nothing, and `sekisho run` signs in for the
  tool's lifetime and holds the tokens in memory. CI uses `SEKISHO_KEY`
  instead (section 9.10). A keyring that can't be reached counts as none:
  Windows' Credential Manager can't be used in a logon without the
  person's password (OpenSSH with a key, a service). On Windows the
  tokens are one Credential Manager entry kept on that machine, never
  roaming with the profile, so a rotating refresh token never has copies
  on two machines **(our call, 2026-11-19, D213)**. Like Secret Service,
  Credential Manager lets any program running as the person read it;
  only macOS Keychain checks the app.
- **Checks on GitHub Actions (decided, 2026-12-27; D386).** The builds and
  the full test run happen there and no longer in WSL2, which took too long.
  Each push runs the Makefile's `lint`, `images`, `test` and `unix` targets
  (`build` compiled the same code again, so the owner dropped it the same
  day; the release image's check covers `sekisho --help`) on clean Linux machines, so that what was pushed is what was built
  and tested. An end-to-end run that fails keeps its logs (the owner's yes,
  2026-12-29). **Details (our calls):** the end-to-end suites run when the
  workflow is started and names them, since a full pass takes hours and a task
  needs only the suites it changes; `all` is split over 16 machines (D389);
  only GitHub's own actions, for the checkout, the cache and the kept logs,
  pinned by commit; read access to the code and no secret; not for a push of
  working notes alone. The logs of a machine that fails or runs out of time are
  kept for 14 days as the run's files, with its containers' logs, followed from
  the start because some tests replace a container. Provenance for release
  builds comes with those builds (plan 8).
- **Faster test runs (decided, 2026-12-27; D387).** The tests share one
  PostgreSQL server for a run, and nothing is compiled twice. **Details (our
  calls):** `make test` starts the server and names it in
  `SEKISHO_TEST_POSTGRES_URL`; each test gets a database of its own, copied
  from a template that the migrations made, and dropped after; without the
  variable a test starts its own server, as do the tests that make roles or
  databases; an end-to-end machine doesn't build the release image, and
  `make unix` uses what `make test` compiled. Lint, test and the images keep the
  compiled outside crates in GitHub's cache (the owner, 2026-12-27), written
  only on `main` and named after the lockfile, manifests and toolchain. The
  image builds are to use it after a change of the crates too (the owner,
  2026-12-30). How (our call): they start from the newest older crates built in
  the same system image and compile only what differs. The build on `main` that
  saves them starts empty, or crates no longer used would pile up; lint and
  test take only an exact match.
  Sekisho's own crates are never taken from it: Cargo goes by file times, so
  an older commit's output could pass for the pushed one's; a job fails if
  any is left after the cleaning. The image build's crates go in and out of
  its cache mount through `.github/crates.Dockerfile`, so the `Dockerfile`
  people build from stays as it is. An end-to-end machine runs the image the
  push built (the owner, 2026-12-27), kept in the same cache under a hash of
  every file it is built from, and builds it when there is none; the coding
  tools image (5.4 GB, a minute to build) isn't kept. Release builds
  (plan 8) get no cache.
- **Test programs side by side (our call, 2026-12-28; D388).** `make test`
  runs the workspace's tests with cargo-nextest when it is installed, which
  runs the test programs side by side: 187 s for `cargo test`'s 356 s in WSL2
  on a quiet machine. Without it `make test` uses `cargo test`. GitHub
  Actions installs it too (the owner, 2026-12-28): the release file of one
  version, checked against its SHA-256, so no action that isn't GitHub's own
  runs. On GitHub's four CPUs it saves little: 441 s of running against 457 s
  (2026-12-29). No retries, which hide races. Each test is then a process of its own,
  so a test can't count on being the only one that touches what test runs
  share, such as the label that marks leftover containers.
- **`make unix` in a container (decided, 2026-12-31; D395).** On a machine
  that isn't Linux, one Docker command runs `make unix` and nothing else; full
  runs stay on GitHub Actions (D386). The owner asked for it in WSL2's place.
  **Details (our calls):** a Compose file, `e2e/unix.yml`, since `make` can't
  be counted on in Windows' shells; a small image, Rust's own with git and
  make, not the end-to-end one; the checkout mounted read-only, with the
  compiled output and crates in volumes, so a run changes nothing in it and
  the next compiles only what differs; its own `postgres:18`; four compilers
  at once and no debug information, for Docker Desktop's memory. The first
  run took 176 s, one with nothing to compile 15 s.
- **A weekly check of the dependencies (decided, 2026-12-29; D390).** The
  owner asked for it after sqlx 0.9.0 had lost writes for 40 days with a fix
  out. **Details (our calls):** Dependabot, GitHub's own, opens pull requests
  each Monday for crates and actions, with their release notes, which `ci.yml`
  tests: patches together, larger steps one by one, and only versions 14 days
  old (`cooldown`, and Cargo's own rule for indirect crates). Only crates that
  a `Cargo.toml` names get one. rustls is the exception (D394): Dependabot
  skips versions after 0.23.47, security fixes included, so only the weekly
  check reports those. A workflow runs cargo-deny against RustSec's
  advisories each Monday and when `Cargo.lock` changes; it reads the crates really built, where cargo-audit reads the whole
  lockfile (SQLite's, which nothing builds). A security
  notice, a withdrawn version or an exception that no longer applies fails it;
  a notice that nobody maintains a crate does so only for one that a
  `Cargo.toml` names. Exceptions are in
  `deny.toml`, each with a reason and an end date. cargo-deny is one version's
  release file, checked against its SHA-256 (D388's way). This follows OpenSSF
  Scorecard: an update tool, a vulnerability check, pinned dependencies. ACH
  runs govulncheck weekly and Obot scans its images; neither follows updates.
  Dependabot's settings and the schedule work only from `main`. GitHub mails a
  failed scheduled run to whoever last changed the schedule, and stops
  schedules after 60 days without a commit. Pull requests for security fixes
  need Dependabot alerts and security updates switched on in the repository's
  settings, which only the owner can do (done 2026-12-29). Nothing follows the container images
  or the pinned cargo-deny and nextest yet.
- **The coding tools' tests on machines of their own (decided, 2026-12-28;
  D389).** `tool_mcp` (99 tests, 69-84 minutes in WSL2) is split by coding
  tool over GitHub's machines, each with its own stack. Two tools at a time
  on one stack was the first idea and is not done: the tests share one desk
  container with one Sekisho session in its keyring and one file of opened
  addresses, OpenCode and Kilo CLI both need port 19876, and the mock's
  `revokeAll` and `looseClients` reach every test. **Details (our calls):**
  nine parts: two of Codex's tests alone, since each waits at least 330 s;
  the rest of Codex's with Pi; Claude Code, Gemini CLI, OpenCode, Kilo CLI and
  Copilot CLI alone; and all that the other parts don't name (Qwen Code), so a
  new tool or test always runs.
  Within a part tests still run one at a time, and `make e2e` runs them all in
  turn. **A run of `all` on 16 machines (decided, 2026-12-30):** fourteen
  suites shared one machine and took 29 minutes. Now no machine's tests should
  take longer than one of Codex's two long ones, which more machines can't
  shorten. The groups (our call): `mcp`, `delivery` and `scale` alone, `audit
  spike_plan6`, `e2e spend`, `a2a people`, and those named nowhere, so a new
  suite always runs. One machine for each suite isn't done: each takes 6 to 7
  minutes before its first test, and half the suites take under 35 seconds.
  **The end-to-end image is built once for a run (decided, 2026-12-30):** a job
  of its own looks for a saved one and builds it only when there is none; all
  the machines wait for it and load it. A push uses the same job (the owner,
  2026-12-30: the two built the same image at the same time). **Details (our
  calls):** the job runs one at a time for each branch, so the second run waits
  and finds the first one's image; the push's `e2e-images` loads it, while
  `release-image` compiles the release image on a machine of its own without
  waiting for it (the owner, 2026-12-30); images are saved on every branch, not
  only on `main`;
  the name is a hash of the tracked files without those known not to change it (tests, documents, the
  workflows, the tools image's Dockerfile), so a kind of file nobody thought of
  gives a new image, not an old one; a machine that finds none after all
  builds its own. The tools image, 20 times as large, is still built on each.
- **No existence oracle (our call).** A request under `/env/<name>/` gets the
  same answer before sign-in whether or not the environment exists.
  Otherwise agentgateway would answer an unmatched path with 404 and a
  protected route with 401, revealing environment names. A catch-all `/env/`
  route closes the gap.
- Every admin change is audited.
- The CLI never sends a token to a different origin on a redirect.
- Provider base URLs are checked when saved (section 9.3), by the rule
  below.
- **Which addresses (our call; ranges added 2026-12-28).** One rule for
  every destination Sekisho checks:
  - never: cloud metadata (AWS, EKS Pod Identity, Azure, Google, Alibaba,
    Oracle, Akamai, Scaleway), link-local, 0.0.0.0/8 and `::`, multicast,
    broadcast, Teredo;
  - only with `allow_private_network`: loopback, the private and
    carrier-grade NAT ranges, `fc00::/7`, and 192.0.0.0/24, 198.18.0.0/15,
    240.0.0.0/4, `fec0::/10` and `64:ff9b:1::/48`;
  - an IPv4 address inside a NAT64 (`64:ff9b::/96`), 6to4, IPv4-mapped or
    IPv4-compatible one is judged as itself. `64:ff9b:1::/48`, a network's
    own NAT64, is private whatever it carries, and never allowed when a
    metadata or link-local IPv4 address is at any of the places RFC 6052
    has for a /48, /56, /64 or /96 prefix. Obot reads the same places, but
    only when byte 8 is zero; Sekisho doesn't look at that byte, since
    Jool, a common translator, doesn't either;
  - the connection goes to the address the lookup gave, a NAT64 one too.
- Everything Sekisho fetches itself (Git sources, container registries,
  agent cards, GitHub's API) gets the same check each time, with the
  source's or setting's `allow_private_network`, and the connection goes
  to the address that was checked, so a second DNS answer can't redirect
  it; redirects aren't followed. These calls use TLS through rustls with
  its `ring` provider, already in the build, and the operating system's
  trusted roots, not aws-lc-rs **(our call, 2026-11-17)**. The reason given
  then, that aws-lc-rs needs CMake, no longer holds: an ordinary Linux
  build of 1.19.0 needs only a C compiler (seen 2026-12-30). **rustls is held at 0.23.47 (our call,
  2026-12-30; D394):** 0.23.48 deprecates its `ring` provider, which has no
  post-quantum exchange, and offers P-384 before X25519, so a server without
  P-384 would cost one more round trip. `Cargo.toml` asks for that version alone
  and Dependabot skips later ones; the weekly check still reports a security
  notice (D390). Both go when Sekisho moves to aws-lc-rs, which is the owner's
  to decide, or sets the order itself and allows the deprecated call.
- **TLS to model providers offers the hybrid post-quantum key exchange
  first (decided, 2026-12-12, D331).** agentgateway v1.8.1 offers
  X25519, P-256, P-384 and only then X25519MLKEM768
  (`DEFAULT_KEY_EXCHANGE_GROUPS`, `transport/tls.rs`), and its client
  sends a key share for its first group only, so a provider that has the
  hybrid still ends up on X25519. A recording of today's traffic could
  then be read once the classical exchange falls. Found in the Hacker
  News sweep of 2026-12-12 (the elliptic curve news, D327). Not urgent:
  no break is known, and it guards only against someone recording the
  traffic between the gateway and a provider; but it costs one patch.
  How **(our calls)**:
  - the fork (D310) takes upstream's fix: agentgateway `main` merged
    "tls: prefer X25519MLKEM768 key exchange by default" (#4670,
    `bb98295b`, 2026-12-02), not yet in a release. It puts the hybrid
    first in the default lists, and rustls sends a free X25519 share
    from the hybrid's classical half, so a provider without the hybrid
    connects with no extra round trip; the ClientHello grows by about
    1.2 KB. It applies cleanly to `sekisho/v1.8.1`, which becomes
    `sekisho-v1.8.1-2`, pinned by digest;
  - so every TLS backend gets it, providers, remote MCP servers and A2A
    agents alike, with nothing rendered per backend: no larger config
    (changes already take about 5 s at 3,000 environments), and no
    explicit `backendTLS` on built-in providers. Not an admin setting;
  - an e2e test with a TLS mock provider proves the hybrid is what's
    **offered** first, with a key share, at every agentgateway bump (our
    call, 2026-12-14, D344: the server picks the negotiated group, and a
    ClientHello recorder in the mock provider is the cheapest check of what
    the client controls; a literal negotiated-group check with
    `openssl s_server` is left unless the owner asks); the fork's patch is dropped
    at the first release that carries #4670;
  - Sekisho itself never calls a model provider, so its own fetches
    (rustls with `ring`, above) are unchanged; whether to move them to
    aws-lc-rs for the hybrid is still open.
  Built in plan 5b's first task, with D327. Obot (`d8f648939`, Go 1.27.5)
  sets no curve list, so Go's default offers the hybrid first; ACH
  (`a9d0384`) sets none and leaves it to LiteLLM's OpenSSL. Of the three,
  only agentgateway's release puts it last, and its `main` no longer
  does.
- Alert webhooks are signed (section 9.6), carry no prompt or response
  content, and go only to URLs an admin entered. They refuse private and
  loopback addresses unless an admin allows that host, by the rule above
  ("Which addresses"). CIMD fetches go by it too, with no switch.
- The unmanaged config report (section 9.10) never leaves the developer's
  machine.

## 11. Findings that constrain the design

From the [agentgateway spike](../../research/spike-agentgateway.md):

- `extAuthz` alone doesn't end running streams; `ext_proc` does (section 9.5).
- Config reloads are fast and don't break running streams (section 9.4).
- Dollar budgets work through the remote rate-limit hook and agentgateway's
  price catalog (section 9.6).
- agentgateway v1.7.0 keeps stale upstream IPs in Docker. Release 1 needs the
  first agentgateway release with the fix (section 7).
- The hooks add about 1.3 ms per request.

From reading agentgateway v1.7.0's source for the
[feasibility study](../../research/feasibility-study.md). These were read,
not run:

- The credential provider (`credprovider.proto`) is keyed on a workload's
  SPIFFE identity, so per-user MCP tokens use token exchange (section 9.7).
- The `llm:` block can choose a provider by model, but appears once per
  configuration (section 9.3, risk 9). Risk 9's spike (2026-11-13) scoped
  it to environments: model entries match an environment header that a
  request transformation sets from the path. Its model router accepts only
  the exact standard endpoint paths after its prefix, so the path is
  rewritten; it answers an unknown model with an OpenAI-shaped 404 even on
  the Anthropic route; and it translates Anthropic Messages and Responses
  to Chat Completions for a host that speaks only that
  (`.private/research/spike-risk-9.md`).
- Read while writing plan 1d (2026-11-15), and proved there:
  - agentgateway sets `llm.requestModel` before route policies run, so
    `extAuthz` can be told the model (`proxy/httpproxy.rs`,
    `set_protocol_cel_context`);
  - the `llm:` block has a list of reusable providers that model entries
    name;
  - `llm.inputTokens` includes cache tokens whatever the upstream API's
    convention, so a translated request is charged like a direct one (the
    test `token_counts_normalize_provider_cache_conventions`);
  - there is no translation from Responses to Anthropic Messages, and
    Foundry serves Claude only through Messages (`CHAT_TRANSLATIONS`,
    `supported_chat_formats` in `llm/mod.rs`);
  - a model entry's `baseUrl` with user info, a query or a fragment fails
    the config at load, not at schema validation (`types/local.rs`);
  - a client's query string is passed upstream unless the request is
    translated, so Gemini's `?key=` would reach Google.
- Found by plan 1d's end-to-end tests (2026-11-16):
  - `extAuthz` runs before the route's `authorization` rule, and the model
    router resolves only at the backend call, so Sekisho's refusals reach
    the client before the router's 404 (`proxy/httpproxy.rs`);
  - on Gemini's native endpoints, agentgateway sends a key as
    `x-goog-api-key` only when it starts with `AIza` or `AQ.` (real Google
    API keys do); any other value stays a bearer token (`llm/mod.rs`);
  - the config file watch stops when the file is replaced, and starts
    again only after the reload, so a replacement during a reload is never
    loaded (`util.rs`, `state_manager.rs`; still so at v1.8.1). Reported
    upstream as agentgateway/agentgateway#4427. The patched build fixes it
    (D310), so the gateway agent writes each version once (section 9.4,
    D311; D162 had it write a second time).
- `mcpAuthentication` serves protected-resource metadata itself. Sekisho
  doesn't use it, because it can't also take `sek_` keys (section 9.1,
  D251).
- Read in v1.8.0's source while writing plan 5 (2026-12-01), not run:
  - **v1.7.0 keeps an MCP session's servers as they were when it
    started,** so a server quarantined mid-session stays reachable.
    v1.8.0 rebuilds them on every request (#4532, GHSA-gghm-86rw-mm23).
    The advisory itself needs two routes sharing one backend, which
    Sekisho never has. v1.8.0 also separates the inputs in token
    exchange cache keys (#4468), and any replica can resume a session's
    GET stream (#4437);
  - every client header is copied to every MCP target
    (`IncomingRequestContext::apply`), so routes must remove credentials
    (D255);
  - a single call's upstream 401 or 403 reaches the client with its
    headers (`handle_error`), which D262 prevents. `ext_proc` doesn't see
    that answer, hence the internal route (D309);
  - a session doesn't survive a change in which target conditions pass
    (`conditions_match`): it answers 404, so a client starts a new one
    after someone connects or disconnects a server;
  - an unnamed route's key is its position (D257);
  - when a client hangs up, v1.8.0 stops the provider's stream (#4174,
    #4285), where v1.7.0 read it to the end. Plan 5's Task 1 proves again
    that a stream cut off early is charged.
- Later releases can configure these rather than build them:
  - OpenAPI-described APIs as MCP tools (`mcp.targets[].openapi`);
  - tool-name prefixes (`mcp.prefixMode`);
  - chained MCP filters (`mcpGuardrails`, remote or CEL);
  - built-in PII patterns and more guardrail services (Azure Content
    Safety, Bedrock Guardrails, Model Armor, OpenAI moderation, webhooks);
  - model limits and capabilities in the price catalog;
  - a cost breakdown that includes cache reads;
  - weighted and failover model routing (`llm.virtualModels`).

From the [A2A research](../../research/a2a.md) (2026-11-12; sources read,
not run; sections 4.1, 4.2 and 5 there):

- **Coding tools cap one MCP tool call.** Codex ends any call at 5 minutes,
  and Gemini CLI and Qwen Code at 10, unless the user raises the limit, and
  progress doesn't extend these limits. Pi and Kilo CLI end a call after 60
  seconds without progress, and Claude Code after 5 minutes without it
  (section 9.8).
- **Only Claude Code supports MCP tasks** in the 2026-07-28 extension form
  (a public beta in its terminal app, known from its docs). Copilot CLI has
  the incompatible experimental form of 2025-11-25; the other six have
  neither. agentgateway v1.7.0 routes `tasks/get`, `tasks/update` and
  `tasks/cancel` to the backend that owns a task (its PR #2745), and Rust's
  `rmcp` 3.x implements the server side (section 9.8, risk 14).
- **Agents don't always know who is calling.** ackstorm's own agent signs
  no caller in, so it files every caller's tasks under one owner. ACH's
  signed caller token reaches an agent only if LiteLLM is set to forward it
  (section 9.8).

## 12. Risks to check first

These weren't covered by the spike. Each needs a small proof before the
dependent part is built:

1. **Per-user MCP tokens through agentgateway** (section 9.7). Token exchange
   on each MCP target must give each user their own upstream token, with a
   cache keyed on user and server. If it can't, try the MCP hook's header
   mutation. Check fan-out methods such as `tools/list` there, which reach
   several servers in one hook call. The credential provider is ruled out
   (section 11).
   *Plan 5 (2026-12-01):* the exchange uses `extAuthz`'s subject token and
   no cache (D255). Its Task 2 proves it before anything depends on it.
   *Proved in plan 5's Task 17 (2026-12-12), against mock servers:* two
   people through two tools each reach a server as themselves; an MCP
   token opens only its own endpoint (not the API, a model, an agent, a
   card, another endpoint or another exchange) and no server received a
   Sekisho token; a gateway kept on an old config sends neither the old
   nor the new address a token for a moved server (agentgateway ends the
   call first, with 404 "session not found"). Not proved against a real
   third-party server: `docs/mcp.md` has the check to run by hand.
2. **Budgets and sessions keyed on JWT claims** (`jwt.sub`) rather than raw
   bearer keys. It's expected to work the same way. *Answered while writing
   plan 2 (2026-11-12):* `extAuthz` checks session tokens itself and names
   the person in its answer (`extauthz.person`), so no charge reads a JWT
   claim at the gateway; plan 2's end-to-end tests charge a session's
   person.
3. **MCP clients signing in to Sekisho** through agentgateway's MCP routes,
   tested with Claude Code, including whether it registers with CIMD or with
   dynamic client registration. Also find which of the release 1 tools
   accept a pre-registered client ID in their MCP config (section 9.1).
   *Plan 5 (2026-12-01):* `extAuthz` signs clients in, not
   `mcpAuthentication` (D251). Tasks 16 and 17 answer this for each tool.
   *Proved in plan 5's Task 17 (2026-12-12), the eight tools at the pins of
   `e2e/tools.Dockerfile`, each through its own real flow with a script for
   the browser:* all eight sign in and call a tool. Pre-registered: Qwen
   Code, OpenCode, Kilo CLI, Pi and Copilot CLI (`--global`); a metadata
   document: Claude Code, Codex and Copilot CLI in a project; dynamic
   registration: Gemini CLI, whatever client ID its settings name. `iss` is checked by Claude Code, Codex,
   Copilot CLI, Gemini CLI and Pi, not by OpenCode, Kilo CLI or Qwen Code.
   None of the eight asks for more access after a 403 `insufficient_scope`
   (D262 stands). Copilot CLI's first call in a `-p` run can come before
   it has connected with its token (a limit, in the docs).
4. **`ext_proc` cost on long streams** (one round trip per chunk) and whether
   only streaming routes need it.
5. **The budget-exhausted message** reaching the client (section 9.6). The
   refusal now happens in `extAuthz`, whose response bodies did reach the
   client in the spike (403 case). Confirm it for 429 with a real coding agent.
   *Proved in plan 4's Task 12 (2026-11-28):* the body reaches every tool,
   but on 429 most retried for minutes and Codex dropped it, so the answer
   is 402 with `x-should-retry: false` (D234), which all eight tools stop
   on and show within 10 s. *Corrected 2026-12-14 (plan 5's Task 17):* the
   harness-evals spike found Codex retries a 402 five times before it shows
   the message; none of the retries reaches the provider, and the e2e test
   allows 30 s.
6. **Obot catalog fidelity:** which fields of Obot's MCP catalog YAML and virtual
   server definitions map cleanly.
7. **Dex's feature-flagged APIs.** Managing connectors through the gRPC API
   needs Dex's `api_connectors_crud` flag, and ending a user's Dex sessions
   needs `sessions_enabled` and `api_sessions_identities_crud`. All are off by
   default. Confirm they work at the pinned Dex version. Keep a fallback where
   Sekisho writes Dex's config file and restarts Dex. Also confirm how Dex's
   refresh tokens behave across several tools per user (ACH found Dex keeps
   one refresh token per user and client). *Checked in v2.46.1's source
   while writing plan 2 (2026-11-12):* all three flags exist (read from
   `DEX_<NAME>` environment variables); Sekisho needs only
   `api_connectors_crud`, since Dex's sessions stay off and `RevokeRefresh`
   needs no flag; and Dex does keep one refresh token per user and client,
   so Sekisho shares one per user (section 9.1). *Proved against a
   running Dex v2.46.1 on PostgreSQL 18 (plan 2 Task 2, 2026-11-12):* the
   connectors API works with `DEX_API_CONNECTORS_CRUD=true` and refuses
   without it; a second sign-in makes the first refresh token a 400
   `invalid_grant`; `RevokeRefresh` works without a flag, given Dex's `sub`.
   Two findings: a connector's refusal at refresh is an HTTP 500, not
   `invalid_grant` (section 9.1 records what Sekisho does about it); and
   Dex's `storage: memory` deadlocks when a local account's refresh token
   rotates, so Dex runs on PostgreSQL everywhere, tests included. Within
   Dex's `reuseInterval` (3 s by default) a refresh returns the same token
   without asking the connector.
8. **Fresh tokens in each coding tool.** Claude Code has `apiKeyHelper`, and
   Pi runs a command for its key (`!command`). Codex, Gemini CLI, OpenCode and
   Kilo CLI each need their own way to call `sekisho token` (ACH documents
   approaches for Codex and OpenCode; Kilo CLI resolves `{env:…}` and
   `{file:…}` only in global or managed config). Copilot CLI can run a command
   for its key, but only through an environment variable, and Qwen Code reads
   its key only from one, so both need the variable set before the tool
   starts. A tool that can only read a static key needs a fallback, such as a
   short-lived environment key.
   *Answered while writing plan 4 (2026-11-19), read in each tool's source
   or docs, not yet run:* Claude Code and Codex (`auth.command`, re-run
   every `refresh_interval_ms`) run `sekisho token`; Gemini CLI, Qwen
   Code, OpenCode, Kilo CLI, Pi (which caches its `!command` for the whole
   process) and Copilot CLI (whose key command runs before every request,
   D232, amended 2026-11-27) start through `sekisho run`'s token-swapping
   proxy (D191, section 9.10). Plan 4's Task 12 proves each tool end to
   end. *Proved (2026-11-28, Task 12, the pins of `e2e/tools.Dockerfile`):*
   all eight call their defaults through the gateway, and a `sekisho run`
   session signed in by the device flow outlives a 20 s access token.
9. **Choosing a provider by model within an environment** (section 9.3).
   agentgateway's `llm:` block chooses by model but appears once per
   configuration. Check whether its models can be scoped to environments:
   for example by a header set from the token (`llm.models[].matches`), or by
   `authorization` rules on a token claim. If they can, the owner decides
   whether to lift the one-provider limit before release 2.
   **Checked 2026-11-13: they can.** A spike with Sekisho's real hooks
   routed each environment's models to its own providers through one
   `llm:` block, with exact charges, the stream hook cutting a revoked
   stream within 0.5 s, environments kept apart and no added latency
   (`.private/research/spike-risk-9.md`). The owner decided to lift the
   limit in release 1, in plan 1d (section 9.3). **Proved by plan 1d
   (2026-11-16):** the Gemini route, Bedrock and Azure entries serving every
   tool, open-weight hosts by each API, and mixed providers, end to end
   (e2e 56/56 twice). At scale: rendering 1,000 environments × 10 models
   (10,000 entries, 2.5 MB of YAML) takes 164 ms and validating it 194 ms;
   at the gateway, 300 more environments × 5 models add no latency (median
   10.2–11.5 ms throughout, up to 3,000 environments), and a change is live
   within 0.3–1.4 s, or up to 3.6 s after a burst at about 3,000. It also
   found that agentgateway v1.7.0 can miss a config write that lands while
   it reloads (section 9.4, D162): at about 1,500 environments a reload
   takes about 0.6 s and the last change of a burst was lost, until the
   gateway agent learned to write the latest config once more after 2 s.
   Since 2026-12-08 the patched build loads such a write itself, and the
   agent writes each version once (D311).
10. **MCP sessions across agentgateway replicas.** agentgateway encrypts MCP
    session IDs with `SESSION_KEY`. Check that replicas sharing one key can
    serve each other's sessions. If they can't, use `sessionAffinity` or
    stateless mode. Needed before the Helm chart runs more than one gateway.
    *Proved in plan 5's Task 17 (2026-12-12):* a second agentgateway with
    the same `SESSION_KEY` and config serves a session opened through the
    first, also after the first restarts.
11. **The catch-all `/env/` route** (section 10). Confirm it answers an
    unknown environment exactly as a protected route answers a known one
    (status, headers and metadata), and that it can't shadow a real route.
    *Proved in plan 5's Task 17 (2026-12-12), and it found a bug:* 160
    request pairs (GET, POST, DELETE and OPTIONS, with and without a
    foreign `Origin`, on the endpoint, its metadata, an agent and its card,
    for five kinds of credential) first showed 16 that differed: a person's
    session got `no_access` for an environment that exists and
    `wrong_environment` for one that doesn't, so a signed-in person could
    list environment names. The hook now answers `no_access` for both (not
    a new decision: the design already said so). Afterwards none of the 160
    differs, and the medians are about 1.1 ms each.
12. **Both MCP protocol generations** (section 9.7). Run a client on the
    2026-07-28 specification and an older one against an environment that
    combines a new server with an old one. Check that:
    - the new client falls back cleanly;
    - sign-in works, including the client's `iss` check;
    - tool allow-lists and per-user token exchange behave the same on both
      paths;
    - a revoked session ends a stateless request as it ends a session.

    agentgateway's notes say it has no mode that translates for a client
    that supports *only* the new protocol. Note whether any release 1 tool
    is one.

    *Proved in plan 5's Task 17 (2026-12-12):* a new client stays on
    2026-07-28 only where every server it reaches speaks it; with any old
    server it gets `-32601` and falls back, and sign-in, allow-lists, a
    person's own token and revocation work on both paths. From a
    2025-11-25 session a server that speaks only 2026-07-28 is left out of
    the list, and a call to it gets 404 "Session not found". None of the
    eight tools speaks only the new protocol (Codex and Gemini CLI speak
    2025-06-18, the other six 2025-11-25).

This one has no single proof. It is checked again on every agentgateway
version bump:

13. **One vendor sets agentgateway's direction and sells a competing control
    plane** (checked 2026-11-09). Most of agentgateway's top contributors work
    at Solo.io, and one of them wrote about 53% of the human commits in the
    three months to 2026-11-09. On 2026-09-10 Solo.io launched a standalone
    mode of its closed Solo Enterprise for agentgateway. It has:
    - a management UI and a database-backed configuration store;
    - MCP server registration;
    - token budgets and spend attribution;
    - MCP tool fingerprinting against rug pulls.

    A review by TrueFoundry, a competitor of Solo.io, lists the budget
    resource, the cost management UI, global rate limiting and on-behalf-of
    identity as enterprise-only. That leaves room for Sekisho, but:
    - upstream is unlikely to add Sekisho's features to the open-source
      edition, or to accept pull requests that do;
    - a feature or hook Sekisho uses could be deprecated or move to the
      commercial edition.

    Mitigation (section 9.4): agentgateway's own formats stay in the gateway
    controller and the MCP hook. The other hooks speak
    Envoy's standard protocols or RFC 8693, so they should also work behind
    another gateway that speaks them, such as Agent Router (formerly Envoy AI
    Gateway). That is untested. Each version bump reads the release notes and
    the schema changes for anything Sekisho uses that is removed, deprecated
    or moved to the commercial edition. If that happens to something release
    1 needs, the owner chooses between staying on the last good version,
    building the piece in Sekisho, and a second data plane.

Added with the A2A research (2026-11-12):

14. **MCP tasks through agentgateway** (section 9.8). Claude Code's support
    is a public beta known only from its docs, and agentgateway's routing of
    task calls was read, not run. Before plan 5 builds the task path, run
    Claude Code against a Sekisho tool behind agentgateway that answers with
    a task, both alone on the endpoint and beside another server. Check
    that:
    - the task id survives agentgateway's renaming and reaches Sekisho on
      each poll;
    - cancelling the task reaches Sekisho;
    - a client that doesn't declare the extension gets a plain answer.

    *Proved in plan 5's Tasks 15 and 17:* the task's ID is the conversation
    ID, which the gateway shows as `sekisho+<id>`, and each poll reaches
    Sekisho; cancelling reaches the agent; a client without the extension
    gets the plain call. The user checked it by hand with Claude Code
    2.1.341's terminal app (2026-12-10, twice): a six-minute agent call
    went to the background after about 10 s and its answer arrived.

## 13. Later releases

| Release | Adds |
|---|---|
| 2 | Hosted MCP servers in isolated workloads, with egress rules; Sekisho starting an agent for each session in such a workload, as its service account; importing Obot profiles, budgets and access; rate limits on requests and tokens; workload identity exchange for pods and CI jobs; SCIM; artifacts; more coding-tool adapters, Antigravity and Kiro first (D384); Gemini CLI's own remote-agent files for A2A agents; enforced settings for each coding tool, with sandbox and approval modes; an MCP Registry API endpoint per environment, and the official MCP Registry as a catalog source; accepting ID-JAGs, and a spike on per-user MCP tokens through them; catalog entry lifecycle with a review diff, access requests, scanners and signature checks on sync; a webhook for risk signals from other security tools; local mode, installing entries from Git or a folder with no server (as ACH's `ach-cli local`); data keys wrapped by a cloud KMS (AWS KMS, Azure Key Vault, Google Cloud KMS); required instructions added to each model request at the gateway, after a spike (D225) |
| 3 | Human approval of tool calls (via agentgateway's MCP hook), including approval on a phone (CIBA); signed identity token per backend and consent flows; guardrails; full audit, streamed to a SIEM; detecting changed MCP tool definitions; rules that depend on earlier actions in a session; adoption analytics, with usage per catalog entry; tamper-evident audit; a compliance mapping, with a dated inventory export, also as an SBOM (CycloneDX, SPDX); trusted chat bridges acting for a person who consented, and web chat apps acting for each signed-in person the same way (D380) |
| 4 | Device agent: inventory of each machine's AI tools, per-action rules (Rego, as in Cupcake), machine-wide policies |

Notes for releases 2 and 3, from the
[market research](../../research/market-features.md) (placement decided
2026-11-09):

- **Enforced settings need design work first.** Each coding tool now has a
  settings layer that admins enforce and users can't override:
  - Claude Code's managed settings;
  - Codex's `requirements.toml`;
  - Copilot's managed settings in the `.github-private` repository;
  - Cursor's MCP allow-list.

  Generated from environments, these would turn Sekisho's allow-lists into
  rules, including for local MCP servers, plugins and hooks, which never pass
  through the gateway. Two problems are open:
  - these settings apply to a whole machine, while environments apply per
    project;
  - they reach machines through device management, a Git pull request (Git
    mode could open it) or a vendor's admin console.
  - **They include the settings that switch hooks off (decided,
    2026-12-07, D304).** A hook delivered for a tool is a control only
    while the tool runs it, and every tool has a way to stop: Claude
    Code's `disableAllHooks`, which even a managed source ranked above
    the managed settings file can set (Obot's device enforcement docs,
    `ab950ea6e`); Copilot CLI's `disableAllHooks` in its settings; Codex
    runs a new or changed hook only after the person approves it
    (`hooks.state."<key>".trusted_hash` in `config.toml`) and loads a
    project's hooks only in a trusted project; Kiro runs hooks only in
    trusted folders. So release 2's enforced settings set these where the
    tool lets an admin enforce them (for Claude Code, `disableAllHooks`
    off and `allowManagedHooksOnly` on, so only managed hooks run, Obot's
    advice), and say plainly where a tool can't. Whether Codex's
    `requirements.toml` or Copilot's `/etc/github-copilot/policy.d` can
    hold these is part of the design work. Found while checking Stroq
    (`AGGIB/Stroq` `11693495`, `docs/AGENTS.md`), whose hooks fail open
    when Codex can't start them and when Copilot CLI times them out
    (github/copilot-cli#2893), and which Copilot CLI never runs from a
    plugin (#2540); controls that must hold stay at the gateway. ACH
    (`d74fb3c`) delivers no hooks.
  - **They cover what a tool sends around the gateway (decided,
    2026-12-12, D330).** A tool configured for Sekisho can still reach a
    model, load tools or report to its vendor without passing Sekisho:
    a personal subscription sign-in (Claude, ChatGPT in Codex, and from
    2026-12-09 Google's AI Ultra pilot in OpenCode and Pi), signing in to
    another organization, account connectors (claude.ai connectors) and
    skills or plugins synced from a vendor account, and the tool's own
    telemetry, error reports and feedback reports (Claude Code's
    `SendFeedback`, HN 50788769). Found in the Hacker News sweep of
    2026-12-12. How **(our calls)**:
    - model access and content around the gateway (subscription and
      other-organization sign-ins, account connectors, synced skills and
      plugins) are off by default, since they skip budgets, audit and the
      catalog; an admin can allow each per environment;
    - a tool's reports to its vendor (telemetry, error reports, feedback)
      are off by default where the tool lets an admin turn them off, since
      they can carry paths and code; an admin can allow them. A tool's own
      OpenTelemetry export can be pointed at Sekisho's OTLP receiver
      instead, once release 2 widens it: plan 6's takes only the gateway's
      request spans (D369). That is as ACH (`a9d0384`, `collect-tool-metrics.md`)
      relays Claude Code's and Codex's metrics;
    - auto-update stays the tool's default, since pinning it holds back
      security fixes; an admin may pin it;
    - where a tool can't enforce one of these, the docs say so and name
      the network as the backstop (egress allowed only to Sekisho and the
      tool's update host);
    - the design work also checks whether claude.ai connectors load in a
      Claude Code session using Sekisho's token, and whether Copilot CLI
      offers Copilot Fusion with a custom provider.
    Obot (`d8f648939`, `docs/device-management/claude-code.md`) turns
    claude.ai connectors off with its managed MCP file unless an admin
    sets `allowAllClaudeAiMcps`, and limits sign-in to one organization
    with `forceLoginOrgUUID`; it also carries Claude and ChatGPT
    subscription traffic through its own gateway, outside budgets.
    Sekisho stops subscriptions around the gateway instead; carrying them
    through it is a separate, later question. ACH (`a9d0384`) has no
    enforced settings.
- **ID-JAG has two halves.**
  - Accepting ID-JAGs at Sekisho's OAuth server (an RFC 7523 JWT bearer
    grant) means trusting the company's identity provider as an issuer
    directly, beside Dex.
  - Getting per-user tokens for remote MCP servers through ID-JAGs could use
    agentgateway's `backendAuth.crossAppAccess` (in v1.7.0). But it needs the
    user's token from the company's identity provider, which Dex doesn't pass
    through. Hence the spike.
- **Approvals in release 3 are decided on a signed-in Sekisho page
  (decided, 2026-12-07, D303),** never through MCP elicitation, URL-mode
  or form. A held call's tool result carries a link to the page, which
  shows the exact arguments the call will send; the approval is bound to
  them, the tool, the account and the caller, and the rules are checked
  again just before the call goes out. Sekisho also sends the link as a
  progress message on the waiting call, and as an MCP Apps card where the
  client renders them. A person approves their own calls; an agent's
  calls go to people the admin names, and an agent never approves.
  Approval on a phone (CIBA) is the same decision on another screen.
  Chosen after Coral's ADR 0029 (`withcoral/coral` `287b3abb`): of nine
  clients Coral surveyed, one rendered elicitation, that client's model
  saw nothing of what was asked, and an unanswered prompt outlived the
  run; Claude Code shows the progress line, Codex's terminal and Claude
  Desktop don't (checked by Coral on 2026-11-04). This replaces the
  earlier note that approvals should build on the 2026-07-28
  specification's multi-round-trip requests and URL-mode elicitation;
  D291 already removes URL-mode elicitation from MCP traffic.
- **Release 3's guardrails start on the model route (decided,
  2026-12-07, D305).** Sekisho sees everything the provider sees there,
  local tools' results, file reads and shell output included, which the
  MCP route never does. First comes one-way redaction of personal data
  and secrets in what the provider receives: agentgateway's own masks
  (`ssn`, `creditCard`, `phoneNumber`, `email`, `caSin`, regex, read at
  v1.8.1) plus Sekisho's secret patterns. Then, as an opt-in per
  environment after a spike, reversible placeholders: values replaced in
  the request with placeholders and restored in the answer, so the
  provider never sees them while the tools and the person do. The spike
  must prove that Sekisho's hooks can rewrite the request body; a
  streamed restore that holds only a tail as long as one placeholder,
  not the whole stream; placeholders stable for a whole session, so the
  provider's prompt cache holds (D180); and a dictionary kept
  server-side per person and session, sealed by the secret box and
  short-lived. A secret is never restored. Stroq (`AGGIB/Stroq`
  `11693495`) does this for local MCP servers' results (`--cloak`);
  Obot (`ab950ea6e`, `adr/2026-09-26-guardrails.md`) redacts one way in
  both its gateways, holding a stream until it ends; ACH (`d74fb3c`) has
  none; none restores values. Masking doesn't touch source code, a
  coding agent's main exposure; it helps agents that read customer
  records.
- **Release 3's guardrails also check MCP tool results for hidden or
  agent-addressed text (decided, 2026-12-12, D329).** Remote MCP servers'
  tool results, and the resources and prompts they return, pass through
  Sekisho's MCP route, so Sekisho can read them before the agent does.
  D296 and D297 drop servers' `instructions`, but text aimed at agents
  also arrives as data: since GitLab 19.2 every work item page carries a
  `display: none` block telling agents which tools are "required" (HN
  50843712, 2026-12-10), with no opt-out. How **(our calls)**:
  - two kinds of finding. Hidden content: HTML elements hidden from the
    reader (`display: none`, `hidden`, `aria-hidden`, HTML comments) and
    D168's critical hidden characters. Text addressed to agents: phrases
    such as instructions to "AI agents", "assistants" or "LLMs", or to
    ignore earlier instructions, from a pattern list admins can extend,
    with a third-party detector as an option, as in Obot;
  - hidden content is removed and the finding logged by default, since
    no person reading the result would see it; text addressed to agents
    is logged by default, since its patterns will match ordinary text.
    Each environment can set either to log, remove or block, where block
    turns the result into a tool error naming the check;
  - each finding is recorded with the MCP tool call (who, environment,
    server, tool, the check, the action), never with the text itself;
  - how the MCP route rewrites a result (agentgateway's `mcpGuardrails`,
    as D297 does for `initialize`, or Sekisho's hooks) is settled in
    release 3's spike, with a streamed result checked as a whole before
    it is passed on.
  Pages a coding tool fetches itself reach Sekisho only inside the next
  model request, so this check doesn't cover them; D305's model-route
  guardrails could add them later. ACH (`a9d0384`) has no such check;
  Obot (`d8f648939`) filters MCP tool results, resources and prompts
  through third-party prompt-injection detectors and blocks, redacts or
  logs; Sekisho's own checks for hidden content need no third party.
- **The MCP Registry API** is still in preview upstream. Pin the version the
  endpoint implements.

Notes on the remaining market-research items (placement decided 2026-11-10).
Each joins the later item it extends, so it shares that item's design work:

- **Rate limits** are counted the way spend is and refused in `extAuthz`, as
  budgets are, so the client gets a body naming the limit **(our call)**.
  agentgateway's global rate limiting is reported to be in Solo.io's
  commercial edition (risk 13), so Sekisho counts them itself.
- **Workload identity exchange** checks a token from an issuer the admin
  trusts (a Kubernetes cluster, GitHub Actions, GitLab CI), maps its claims,
  such as repository and branch, to an environment, and issues a short-lived
  key **(our call)**.
- **Egress for hosted MCP servers** is blocked by default; each server lists
  the hosts it may reach **(our call)**.
- **Reading the official MCP Registry** verifies who published a server, not
  whether it is safe. Entries from it still go through the lifecycle and
  scanners **(our call)**.

Antigravity and Kiro, read in both tools' docs, ACH `16928ae`, Obot
`145ca3fe1` and APM `c4c9fcdd19`
([research](../../research/antigravity-and-kiro.md)); nothing was tried on a
real install yet:

- **Antigravity and Kiro come in release 2 (decided, 2026-12-27, D384).**
  Release 1 keeps its eight coding tools, Gemini CLI included, which still
  works with paid API keys. Antigravity's CLI (`agy`) gets everything:
  models through Sekisho, with spend caps and call records, and content.
  Its app and editor extensions get the same content, but their model calls
  aren't governed at first. Kiro gets MCP servers and content only. How
  **(our calls, D385)**:
  - **Antigravity's models** go through its documented Enterprise Gateway
    mode (CLI 1.2.15 on), which `sekisho run antigravity` sets with
    `AGY_LLM_GATEWAY_*` variables aimed at the run's proxy. The CLI reads
    its key once at start, so a token in a file would expire. The protocol
    is `genai` when the environment has only Gemini models, else `openai`.
    The model list and its three tiers are always set, from the
    environment's models, default and small model. `use` warns when the
    machine's `admin_settings.json` sets a gateway, which outranks the
    variables. Sekisho never proxies a Google subscription;
  - **Antigravity's content** goes in `.agents/`, or `~/.gemini/config/`
    globally: MCP servers, skills, prompts as skills, subagents with their
    name and description only, and rules, each with a `trigger`, since one
    without it is silently discarded. MCP uses the local bridge (D280) by
    default: Antigravity's own sign-in returns to a page on
    `antigravity.google`, a host Sekisho refuses until an admin allows it;
  - **the app's and extensions' models** wait for enforced settings, which
    can write `admin_settings.json`; until then `use` says they aren't
    governed. A person's own config file would hold a long-lived key;
  - **Kiro** gets `.kiro/`, or `~/.kiro/` (`KIRO_HOME`): MCP servers through
    its own sign-in, skills, prompts as skills, subagents, and instructions
    as steering files. `use` and `status` say that Kiro's model calls don't
    go through Sekisho: no spend cap, model rules or call records. Its
    model traffic is never intercepted or imitated. Hooks aren't a control
    in either tool, since they can fail open;
  - **a company that sets an MCP registry in Kiro** runs only the
    registry's servers, and Kiro CLI V3 skips entries with their own `url`.
    The MCP Registry endpoint per environment could serve these companies;
    Kiro takes one registry per company, so that needs design;
  - **a spike comes before the plan:** `agy` through the proxy in both
    protocols, with tools, background calls, refusals and a first byte
    after 60 s (its open bug #2496); both tools on the MCP endpoint; each
    kind of file. Kiro's open requests for a custom endpoint (#34, #8939,
    #10636) are read again then.

## 14. Decisions

**Decided by the project owner:**

- Target users: Obot users switching to Sekisho.
- Shape like Obot; all of ACH's features eventually; ideas from APM, the
  Agentic Identity Broker and Cupcake.
- Rust, open source, with no licence keys, user caps or phone-home.
- Built on top of agentgateway; unmodified until D310.
- Compatible with Obot's catalog formats for MCP servers and skills
  (section 3).
- Release 1 scope as in sections 4 and 5, following the advice given:
  - core control plane;
  - catalogs and delivery;
  - MCP sign-in;
  - basic audit.
- The first-hour story in section 2 ("looks good for now").
- Local accounts are supported in release 1.
- The web UI is React + TypeScript; everything else is Rust.
- The product is named Sekisho (renamed from Mooring on 2026-11-08).
- Where the gaps found by the
  [market research](../../research/market-features.md) go (2026-11-09):
  - **Release 1:**
    - `iss` in authorisation responses (9.1);
    - pre-registered clients (9.1);
    - clients on both MCP protocol generations (9.7, risk 12);
    - an owner on every catalog entry and environment, handed over at
      offboarding (9.1, 9.2, 9.9);
    - quarantine of a catalog entry in every environment (9.9);
    - budget alerts by webhook (9.6);
    - spend export in FOCUS format (9.6);
    - a report in `sekisho status` of MCP servers and marketplaces Sekisho
      didn't install, kept on the machine (9.10).
  - **Release 2:**
    - enforced settings for each coding tool, after design work;
    - an MCP Registry API endpoint;
    - accepting ID-JAGs, and a spike on per-user MCP tokens through them;
    - catalog entry lifecycle, access requests and scanners on sync;
    - a risk-signal webhook.
  - **Release 3:**
    - detecting changed MCP tool definitions;
    - session-aware rules;
    - adoption analytics;
    - tamper-evident audit;
    - a compliance mapping.
- Where the market research's remaining items go (2026-11-10), each beside
  the item it extends:
  - **Release 1:**
    - a default model per environment, written by `sekisho use` (9.2,
      9.10);
    - labels on environments, carried by spend exports as FOCUS tags (9.2,
      9.6).
  - **Release 2:**
    - rate limits on requests and tokens, with importing Obot's budgets;
    - CI jobs' OIDC tokens, with pod ServiceAccount token exchange;
    - egress rules, with hosted MCP servers;
    - sandbox and approval modes, with enforced settings;
    - a review diff and signature checks, with the entry lifecycle and
      scanners;
    - the official MCP Registry as a catalog source, with the MCP Registry
      API endpoint.
  - **Release 3:**
    - a dated inventory export, with the compliance mapping;
    - usage per catalog entry and unused access, with adoption analytics;
    - streaming audit to a SIEM, with full audit;
    - approval on a phone (CIBA), with human approval.
  - **Not planned:** spend forecasts and anomaly flags (FinOps tools do them
    from the FOCUS export); tool search; Agent Trace.
- Currencies (2026-11-10): spend is recorded in USD, and each install has one
  display currency with an exchange rate the admin sets by hand, in which
  budgets are entered and shown (9.6). Fetching rates automatically, as an
  opt-in daily update, comes after release 1 (section 5).
- Plan 1b's Bedrock and Azure providers (2026-11-10; 9.3): Bedrock and
  Azure serve the Anthropic or the OpenAI route, chosen per provider (until
  plan 1d: from 2026-11-13 one provider serves every tool), with
  Claude on Azure Foundry through Entra credentials only; credentials are an
  API key, AWS access keys (Bedrock), an Entra service principal (Azure) or
  the gateway's own cloud identity; provider base URLs are checked for
  private and metadata addresses (`allow_private_network`); refusing models
  the catalog can't price is plan 6b's (D367).
- Release 1 coding tools (2026-11-10; sections 4 and 9.10): Claude Code,
  Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Pi, Qwen Code and Kilo
  CLI. Cursor and the rest come after release 1 (section 5), Antigravity
  and Kiro in release 2 (D384).
- Spend accuracy (2026-11-11; 9.3 and 9.6; plan 1c, after plan 1's second
  review): recorded spend stays close to the provider's bill. A stream that
  ends early is charged an estimate (the provider's counts where reported,
  the prompt counted by agentgateway's tokenizer, the answer counted from
  the text that reached the client), priced like a complete request, as
  LiteLLM does. An admin's prices win over agentgateway's catalog whatever
  model name the provider reports, and have four parts: input, output, cache
  read and cache write, with the provider's usual ratios where an admin sets
  only input and output.
- A2A agents reach coding tools through MCP (2026-11-12; 9.8, from the
  [A2A research](../../research/a2a.md)): every coding tool reaches an
  environment's A2A agents as tools on its MCP endpoint, which Sekisho
  serves and relays over A2A. Gemini CLI's own remote-agent files come
  after release 1.
- Exact versions for local MCP servers (2026-11-12; 9.9, after RedMonk's
  article on MCP and A2A registries): every local MCP server names an exact
  package version or image digest, and an entry without one is refused at
  sync.
- Dex's HTTP 500 at refresh is unavailable, never a refusal (2026-11-12;
  9.1, risk 7, after plan 2's Dex tests): as in ACH, it never ends a
  session or makes a key invalid, so with Dex v2.46.1 the daily check
  catches only dead Dex tokens and leavers are offboarded in Sekisho, until
  a Dex release returns `invalid_grant` for an upstream refusal
  (dexidp/dex#5132).
- No SAML in release 1 (2026-11-14; 9.1, after plan 2's end-to-end work):
  Dex v2.46.1 issues no refresh token for a SAML sign-in, so it could never
  be checked again; identity providers connect through OIDC instead.
- Identity providers' groups are named `<connector>/<group>` (2026-11-14;
  9.1, after plan 2's independent review), such as `github/acme:platform`,
  so they can't collide with Sekisho's groups or another connector's;
  access groups and `SEKISHO_ADMIN_GROUPS` name them that way, as in Obot.
- Local account passwords (2026-11-14; 9.1, following NIST SP 800-63B-4):
  at least 15 characters and at most 72 bytes, refused when easy to guess
  (common or breached, a pattern, or built from the account's own email or
  name, or from Sekisho's name), with no composition rules.
- Open-weight models (2026-11-13; 9.3, 9.4 and risk 9, from the
  [open-weight research](../../research/open-weight-providers.md) and
  [risk 9's spike](../../research/spike-risk-9.md)):
  - release 1 also serves open-weight models rented from hosts such as
    Scaleway, beside Claude and GPT, governed the same way;
  - each environment chooses a provider by model: the one-provider-per-format
    limit is lifted in release 1, in plan 1d after plan 2;
  - one Bedrock or Azure provider then serves every coding tool, replacing
    plan 1b's route chosen per provider;
  - Sekisho ships host presets: agentgateway's open-weight hosts plus
    Scaleway.
- Where Microsoft APM's remaining features go (2026-11-15; sections 4, 5,
  9.9, 9.10, 9.13 and 13), after reading APM `v0.35.1`, ACH and Obot:
  - release 1: `sekisho check` for catalog sources and Git-mode
    environments in CI; installs where developer machines reach only
    Sekisho and internal mirrors, with the CLI fetching content from
    Sekisho, package registries for local MCP servers, and docs for a
    restricted install;
  - release 2: local mode, ungoverned installs with no server;
  - release 3: SBOM export with the dated inventory export;
  - plugins packed with APM (`apm pack`, the Claude Code plugin bundle) are
    read as ordinary plugins, and their agents and instructions reach each
    coding tool; APM's own source layout isn't read;
  - not planned: a tighten-only source policy, packages that depend on
    other packages, and Sekisho mirroring package registries itself.
- Where the Agentic Identity Broker's remaining features go (2026-11-15;
  sections 5, 9.5, 9.13, 10 and 13), after reading the broker `v0.1.146`,
  ACH and Obot:
  - release 1 (plan 8): sealed values name their data key, so keys can be
    rotated; an optional admin-only listener (`SEKISHO_ADMIN_LISTEN`);
  - release 2: a cloud KMS wraps the data keys;
  - release 3: trusted chat bridges acting for a person who consented.
- Agents as service accounts (2026-11-15, section 9.14; this reverses the
  same day's call that people's environment keys were enough, after
  reading the broker at `a87afa98`, ACH and Obot again):
  - an agent is an identity of its own, not a person, as Databricks'
    service principals are: admins create it, and it runs with keys it
    owns, its own environment access, spend and budget;
  - users and groups are given three kinds of access to an agent, each
    separately: Run (use its identity), Call (send it work) and Manage
    (edit it and give out Run and Manage; only admins give Call, D300);
  - release 1 relays calls to agents running wherever their owners deploy
    them, as ACH does; release 2 can also start an agent for each session
    in an isolated workload, with hosted MCP servers, unlike Obot's
    Claude-only Claude Environments;
  - keys, a person's or an agent's, can be narrower than their
    environment: some of its models, MCP servers and tools.
- No one gets more access through an agent (2026-11-15, section 9.14,
  after checking the agent decisions against Google Cloud's and
  Databricks' service accounts, Entra Agent ID and OWASP's ASI03):
  - Run never reaches further than the person's own access: their agent
    keys only for environments they can use, invalid while they can't;
  - only admins put agents in groups, so Manage can't widen an agent;
  - an agent linked to an A2A entry gets a signed token naming the caller
    with every call in release 1, and audit records the caller; acting on
    behalf of the caller comes with release 3's consent flows;
  - every agent key expires within 90 days.
- The gateway agent writes the latest config once more after 2 s with no
  newer version, since agentgateway v1.7.0 can miss a write that lands
  while it reloads (2026-11-16, D162, section 9.4; found by plan 1d's scale
  test; reported upstream as agentgateway/agentgateway#4427). Reversed on
  2026-12-08 by D311, once the patched build fixed the watch.
- Sekisho pins each A2A agent's card at catalog sync and serves that
  reviewed copy, with Sekisho's own URLs and sign-in schemes (2026-11-17,
  D163, section 9.8; proposal 1 of the [A2A research](../../research/a2a.md),
  asked while writing plan 3): a changed card is an update an admin
  applies, and agentgateway v1.7.0's broken signatures and doubled card
  paths never reach clients.
- A cache-rebuild report in plan 6b: cache-read and cache-write spend, the
  share of input read from the cache, and estimated cache rebuilds after
  idle breaks, by person, environment, key and model (2026-11-17, D180,
  section 9.6; prompted by Tokendoctor on Hacker News). Read ACH
  `f3e9348` (its reports show each caller's cache-read share, with no
  figure where a provider reports none) and Obot `5e471f101` (its LLM
  audit log keeps cache reads and writes per request and sums them per
  user). Neither detects rebuilds, so Sekisho goes further than both.
- Toolkits, reusable sets of catalog entries such as a FinOps toolkit,
  that several environments can list (2026-11-17, section 9.9; read ACH
  `f3e9348`, whose roadmap lists Environment composition as not planned,
  and Obot `5e471f101`, whose access rules grant a whole catalog or skill
  repository and whose users ask for one bundle per skill in #8370):
  - a toolkit is a catalog entry, read from Git, so its changes wait for
    an admin's apply, and it has an owner and can be quarantined (D181);
  - toolkits hold catalog entries only, never models; access, budgets,
    keys, labels and the notice stay on environments (D182);
  - they are built in plan 3, before its environments task, so
    environments list toolkits from the start (D183);
  - a toolkit's bare reference prefers the entry in its own source, and
    only then must be unique among the others, so a published toolkit
    works in any install whatever its source is called; environments
    keep the strict rule (2026-11-18, after plan 3's independent review;
    amends D185) (D187);
  - plugins' MCP servers launched through `bunx`, `pnpm dlx`, `yarn dlx`,
    `npm exec`, `uv tool run` or `pipx run` need one exact version, as
    through `npx` and `uvx`, and a shell command line (`sh -c`, `cmd /c`,
    `powershell -Command`) is refused (2026-11-18, after plan 3's
    independent review; extends D103) (D188).
- Stopping `sekisho serve` drains for a bounded time (2026-11-18, section
  9.13): running streams get `SEKISHO_SHUTDOWN_GRACE` (default 20 s) to
  finish, then are ended with their estimates charged, and charges still
  being recorded get `TALLY_WAIT` plus 2 s; long polls end at once (D189).
- Delivery, while writing plan 4 (2026-11-19, section 9.10; after
  reading ACH `79093d9` and Obot `b0c008e37`):
  - a project folder, and the global scope, can hold several
    environments, and they add up: all their MCP servers, skills,
    plugins and prompts together, each tool's models from one of them;
    two environments delivering different content under the same name
    refuse the install, and nothing is renamed (D215; this reverses the
    same day's one environment per folder, D190);
  - `sekisho run <tool> [-- args]` starts a coding tool behind a loopback
    proxy that swaps in fresh Sekisho tokens, for the tools that can't
    run a command for their key (D191).
- Catalog names, while building plan 4 (2026-11-21, section 9.9; after
  reading ACH `2855a07`, Obot `1bdd468d5`, APM `e74759bca` and the eight
  tools' naming, `.private/research/catalog-naming.md`): a skill's name,
  and a local MCP server's name, is unique across the whole install, not
  only within its source, since five of the eight tools show skills with
  no namespace and a local server's name is a config key (D217).
- Team instructions (2026-11-22, sections 9.9 and 9.10; after reading ACH
  `fc69e6c`, Obot `1bdd468d5`, APM `6f1e56aae`, the eight tools, Cursor's
  Team Rules and GitHub's organization instructions, and studies of
  context files, `.private/research/instruction-files.md`): release 1 has
  an `instructions` catalog kind, listed by environments and toolkits,
  which `sekisho use` delivers as files of Sekisho's own that each tool
  loads at every session start (D220).
- The coding tool behind each call (2026-11-22, section 9.6; after
  reading ACH `fc69e6c`, Obot `1bdd468d5`, LiteLLM's docs and the eight
  tools, `.private/research/coding-tool-attribution.md`): each model call
  records which coding tool made it, and its version, for reports only,
  from a header of Sekisho's own that plan 4's `use` and `sekisho run`
  send, the version read from the User-Agent; plan 6 records it and
  plan 6b reports it (D226).
- Pi's models (2026-11-27, writing plan 4's Task 9, after reading Pi
  `ccda1f7` and ACH `d94145b`, which wires no Pi models and loads its Pi
  instructions through an extension): a fixed Pi extension that, inside
  `sekisho run pi` only, registers the environment's providers from
  `SEKISHO_RUN_URL` and `SEKISHO_RUN_KEY`, since Pi's `models.json` takes
  `baseUrl` literally and caches a `!command` key for the process
  (section 9.10, risk 8; D233).
- Cargo enforces the 14-day dependency rule at resolution (2026-11-27,
  with the bump to Rust 1.100.0, section 10): `.cargo/config.toml` sets
  `registry.global-min-publish-age = "14 days"`; `pin-versions.sh` stays
  the check on each lock file change (D231).
- An exhausted budget is refused with HTTP 402 and `x-should-retry:
  false` (2026-11-28, plan 4's Task 12, after running the eight coding
  tools against 429, 402 and 422, and reading ACH `7c29b8d` and Obot
  `aa885305a`): on 429 most tools retried for minutes and Codex dropped
  the message (section 9.6, risk 5; D234).
- `sekisho use` and `uninstall` register Claude Code's plugins with
  `claude plugin` itself (2026-11-28, Task 12): Claude Code 2.1.325 loads
  a folder marketplace declared in project settings only once added and
  installed (section 9.10; D235).
- Lock files are signed per machine, and a lock this machine didn't
  write is never acted on (2026-11-29, plan 4's review, which found that a
  repository's lock could make `uninstall` write into the person's home;
  section 9.10; D236).
- Home-folder files and settings several scopes deliver are counted
  across the machine's installs, and Claude Code's marketplace is named
  per project (2026-11-29, plan 4's review; section 9.10; D237).
- When a tool's home isn't the one an install used, `sekisho use` changes
  nothing, names both folders and says to run `sekisho uninstall` first
  (2026-11-30, when the CLI began to follow the tools' variables; chosen
  over moving the install, and over one install per folder; section 9.10;
  D244).
- Admins publish catalog entries one at a time, at a chosen version, and
  every signed-in person can browse what is published (2026-11-30, after
  plan 4's review minor 7 showed that only admins could see the catalog;
  sections 9.9, 9.12; D238):
  - publishing is visibility only; apply still decides what environments
    deliver (D239);
  - versions are numbered per entry, with the source's own version beside
    (D240);
  - signed-in people browse; environment keys don't browse (D241);
  - people read the files of every published version; pending revisions
    and quarantine reasons stay with admins and owners (D242).
- Plan 5 uses agentgateway v1.8.0 at once, before it is 14 days old
  (2026-12-01, chosen over waiting until 2026-12-15 or staying on v1.7.0;
  sections 7, 11; D246).
- Agents not linked to a Sekisho agent learn who is calling only when
  their catalog entry turns it on; list-tasks is refused for the rest
  (2026-12-01, section 9.8; D247).
- A2A push notifications are refused in release 1 (2026-12-01, section
  9.8; D248).
- An environment key uses its owner's connected MCP accounts only if the
  owner allowed it when making the key (2026-12-01, section 9.5; D249).
- Plan 5 pins agentgateway v1.8.1 instead of v1.8.0: tagged the same day,
  it changes nothing plan 5 uses (2026-12-06, after plan 5's review;
  section 7; D288, amends D246).
- Sekisho checks a person's connection itself when a session starts or
  lists its tools, at most every 10 minutes per connection, so a server
  that refuses its token isn't left out silently (2026-12-06, chosen over
  a scheduled check or a documented limit; section 9.7; D289).
- A2A task and context IDs belong to the person who started them, for
  every agent (2026-12-06, chosen over documenting them as shared;
  section 9.8; D290).
- URL-mode elicitation is removed, and form questions pass (2026-12-06,
  chosen over allowing or refusing all elicitation; section 9.7; D291).
- Remote MCP servers' instructions are dropped by default; a catalog
  entry can keep them with `instructions: keep` (2026-12-06, after
  Notion's server was found adding upsell text; chosen over passing them
  through or keeping only an approved version; section 9.7; D296).
- A model can be set to leave `stream_options` out of streamed requests,
  for hosts that refuse it, such as Mistral on Microsoft Foundry
  (2026-12-06, chosen over documenting the limit only or waiting; the
  agentgateway issue that was to ask for a supported way isn't sent, D379;
  section 9.3; D298).
- Only admins give or take Call on an agent; Managers give Run and
  Manage (2026-12-06, after Alter's Hacker News thread: a called agent
  works with its own access, so Call lends it; chosen over letting
  Managers give Call and over refusing calls beyond the caller's access;
  section 9.14; D300).
- The instructions Sekisho writes for kept servers are at most 4,096
  characters in all, what Claude Code keeps, with a server that doesn't
  fit left out whole and named (2026-12-07, after Coral's limits;
  amends D297's 4 KiB each and 16 KiB in all; section 9.7; D302).
- Release 3's approvals are decided on a signed-in Sekisho page reached
  by a link in the tool result, bound to the exact arguments, never
  through MCP elicitation (2026-12-07, after Coral's ADR 0029; replaces
  an earlier note on URL-mode elicitation; section 13; D303).
- Release 2's enforced settings include the settings that switch a
  tool's hooks off or skip them, such as Claude Code's and Copilot CLI's
  `disableAllHooks` and Codex's hook approvals, wherever the tool lets an
  admin enforce them (2026-12-07, after Stroq's per-tool hook notes and
  Obot's device enforcement; section 13; D304).
- Release 2's enforced settings also cover what a tool sends around the
  gateway (2026-12-12, after the Hacker News sweep of that date; section
  13; D330). How (our calls): subscription and other-organization
  sign-ins, account connectors and synced skills and plugins off by
  default; the tool's telemetry, error and feedback reports to its vendor
  off by default, its OpenTelemetry export pointable at Sekisho; each
  allowable per environment by an admin; auto-update left to the tool;
  where a tool can't enforce, the docs say so and name the network as the
  backstop.
- Release 3's guardrails start with one-way redaction on the model
  route, then reversible placeholders restored in the answer as an
  opt-in per environment after a spike (2026-12-07, after Stroq's MCP
  cloak; section 13; D305).
- Release 3's guardrails also check MCP tool results, resources and
  prompts for hidden or agent-addressed text (2026-12-12, after the
  Hacker News sweep of that date: GitLab's hidden text for agents;
  section 13; D329). How (our calls): hidden content (hidden HTML, D168's
  hidden characters) removed and logged by default, text addressed to
  agents (an extendable pattern list, a third-party detector optional)
  logged by default, either settable per environment to log, remove or
  block; findings recorded without the text.
- A new agent's keys reach only read-only tools by their annotations,
  other tools are granted one at a time, and a tool not marked read-only
  needs its catalog entry owner's approval too (2026-12-07, after Snap's
  MCP gateway; plan 5b; section 9.14; D306).
- A budget can name models, so a cap on some models leaves the others
  usable, and its alerts say which models are left; the gateway never
  switches models itself (2026-12-07, after the Goldman Sachs thread;
  chosen over a step-down to the small model; plan 6b; section 9.6; D307).
- Admins can revoke every key of an environment, or of the install, in
  one action (2026-12-07, after OpenCode's credential leak; plan 8;
  section 9.5; D308).
- Each environment's MCP route is two: the public one runs the hooks and
  proxies to a loopback-only gateway with the targets, so Sekisho sees
  servers' refusals and failed exchanges. An internal MCP route, chosen
  over a rewrite in the gateway config alone (2026-12-07, section 9.7;
  how D262 and D295 are done; D309).
- Sekisho runs a patched fork of agentgateway, published to GitHub's
  registry, instead of the unmodified release (2026-12-08, sections 3 and
  7; D310).
- The gateway agent writes each version once: the patched build watches
  its config file before it reloads, so D162's second write is gone
  (2026-12-08, section 9.4; D311, reversing D162).
- Audit records account events: approving an MCP client, connecting and
  disconnecting an account, and making a key that can use connected
  accounts, never with a token (2026-12-01, section 9.11; D274).
- People can sign in to the MCP endpoint over SSH without forwarding a
  port (2026-12-01, chosen over only documenting port forwarding;
  section 9.10; D279).
- A budget can be a hard cap, chosen per budget: `extAuthz` holds each
  request's worst case before admitting it, and post-paid stays the
  default (2026-12-03, after UT Austin's "ext" post and its Hacker News
  thread, and reading ACH `97dabcd` and Obot `7424fe114`, both post-paid;
  chosen over leaving it to a later release; plan 6b after a spike;
  section 9.6; D284).
- Admin prices follow the catalog's long-context and service-tier rates
  by default, and an admin may give a model tiers of its own (2026-12-03,
  the same research; reverses plan 1c's review ruling that flat admin
  prices win; plan 6b; section 9.3; D285).
- Session tokens, tokens for one MCP endpoint and caller tokens are signed
  with ES384 (ECDSA on P-384 with SHA-384, RFC 7518 section 3.4) instead of
  Ed25519, from plan 5b's first task (2026-12-12, after the Hacker News
  sweep of that date: the NSA's advisory on elliptic-curve cryptography,
  Anthropic's and OpenAI's joint statement, Chrome dropping P-256 CA keys
  and OpenSSH moving to P-384; whether Curve25519 is affected isn't known;
  chosen over keeping Ed25519 and waiting; ACH `a9d0384` and Obot
  `d8f648939` still sign with Ed25519; section 9.1; D327). How (our
  calls): one algorithm, not an admin setting; each signing key records
  its algorithm, so a later move, for example to ML-DSA once JOSE
  registers it, is a rotation; the switch is a rotation too, the last
  Ed25519 key staying published until its tokens expire; the key comes
  from the `p384` crate already in `Cargo.lock` through `jsonwebtoken`.
- TLS to model providers offers the hybrid X25519MLKEM768 key exchange
  first, instead of agentgateway v1.8.1's default of last, from plan 5b's
  first task (2026-12-12, after the same sweep; Obot `d8f648939` gets it
  first from Go's default; section 10; D331). How (our calls): the fork
  cherry-picks upstream's #4670 (`bb98295b`), which makes it the default
  for every TLS backend, so nothing is rendered per backend and the
  config doesn't grow; not an admin setting; an e2e test proves the
  hybrid is offered first (D344); Sekisho's own fetches keep `ring` for now.
- Gemini 4 models' default cache ratios become reads 0.05 and writes 1.25
  times input, fixed in plan 6b rather than now (2026-12-12, after the same
  sweep: Google's new Gemini 4 cache rates from 2027-01-12; section 9.3;
  D328). How (our calls): a model ID starting with `gemini-4`, older
  Gemini models unchanged; opted-out projects set the write price by
  hand; plan 6b checks how Gemini reports cache writes, which agentgateway
  v1.8.1 doesn't read.

- A Manager may set or clear an agent's A2A link even though the link is
  what gates Call, so a Manager who clears it makes the entry callable by
  anyone who can use its environments, as for any unlinked A2A entry
  (the owner, 2026-12-15, D347; plan 5b's Task 5 review found the gap
  between D159 and D300 and the owner chose to leave it as built; section
  9.14). An admin who wants Call to stay restricted gives Manage only to
  people they trust with the link.

- While plan 6 was written (the owner, 2026-12-21; sections 9.1, 9.6,
  9.11, 9.13; research `.private/research/plan-6-*.md`):
  - Sekisho runs an OTLP receiver and stores agentgateway's traces in
    TimescaleDB in the same PostgreSQL, knowing TimescaleDB supports
    PostgreSQL 16–18 only today (D349).
  - The PostgreSQL pin moves from 19 to 18 for the whole project, so
    TimescaleDB 2.32 works (D350).
  - Retention in three classes: security records 365 days, usage records
    90 days, daily spend totals 400 days, plus a legal hold; offboarding
    never deletes audit records. Replaces the 90-day our call (D351).
  - The FOCUS 1.5 export is conformant: BilledCost and EffectiveCost are
    0, the amounts are in ListCost, ContractedCost and `x_` columns, and
    the docs say which column to sum (D352).
  - Sessions get an absolute lifetime, 7 days by default (1 hour to 30
    days), fixed at sign-in, bounding MCP clients' refresh tokens and
    `--as` tokens; Dex's `absoluteLifetime` must be at least as long (M4,
    D353). An unused session ends no sooner than one in use: one limit
    (2026-12-26, D353).
  - M3 is in plan 6: refusals are recorded, and the server's log level
    becomes a setting (D354).
- An agent call's request ID is made by `admit`, in `extAuthz` for a call
  by route, and handed to the stream guard, which only reuses it for the
  end row and traces (the owner, 2026-12-25, before plan 6's Task 7; D372,
  section 9.11).
- An MCP tool call's request ID is made by the public route's stream guard,
  which writes one record when the call ends, `unknown` without a complete
  answer whatever the status; `x-sekisho-request` takes the ID to Sekisho's
  own MCP server alone, and agent calls made under it store it as their
  parent; task polls and cancels have no parent, and a card fetch no ID or
  record (the owner, 2026-12-25, before plan 6's Task 7; D373, section
  9.11).
- When someone else ends a person's session or connected account, the
  record's actor is who did it and its target is the person, who can read
  the records that target them as well as their own (the owner,
  2026-12-25, before plan 6's Task 8; D375, section 9.11).
- People see what an admin changes in their environment keys and group
  memberships: those records target the person too (the owner, 2026-12-25,
  before plan 6's Task 9; D377, section 9.11).
- No issues or PRs go to agentgateway, which doesn't take AI-written ones:
  what Sekisho needs is fixed in its fork or worked around (the owner,
  2026-12-26; D379, section 3; narrows D310).
- Sekisho builds no chat interface: release 1 has an optional Chat link in
  the web UI and a tested guide for one chat app with a shared environment
  key; release 3 adds per-person sign-in for chat apps, with the trusted
  chat bridge (the owner, 2026-12-26; D380, sections 5, 9.12 and 13).
- Release 1 has an auditor role: a person who reads the whole audit, with
  the least access that auditing needs (the owner, 2026-12-27; D382,
  sections 9.1 and 9.12; replaces a part of D360).
- A program such as a SIEM reads the audit with an audit key, which expires
  and can do nothing else (the owner, 2026-12-27; D383, sections 9.5 and
  9.11).
- Antigravity and Kiro come in release 2, and release 1 keeps its eight
  coding tools: Antigravity's CLI with its models through Sekisho, Kiro
  with MCP servers and content only (the owner, 2026-12-27; D384, sections
  5 and 13).
- The checks run on GitHub Actions for each push; the builds and the full
  test run happen there, not in WSL2 (the owner, 2026-12-27; D386, section 10).
  The coding tools' MCP tests are split over machines, by tool (the owner,
  2026-12-28; D389, section 10), and a run of every suite takes 16
  machines and builds the end-to-end image at most once (the owner,
  2026-12-30). A push builds the release image on a machine of its own, without
  waiting for the end-to-end one (the owner, 2026-12-30).
- The tests share one PostgreSQL server for a run, and nothing is compiled
  twice (the owner, 2026-12-27; D387, section 10). The image builds use the
  cached outside crates after a change of the crates too (the owner,
  2026-12-30).
- GitHub checks the dependencies each week, for updates and for published
  security notices (the owner, 2026-12-29; D390, section 10).
- One Docker command runs `make unix` on a machine that isn't Linux; full
  runs stay on GitHub Actions (the owner, 2026-12-31; D395, section 10).
- An MCP server that can't be used, a failed DNS lookup included, is checked
  again after 1, 5 and then every 30 minutes, not a day later (the owner,
  2026-12-31; amends D261, section 9.7).
- An MCP server whose entry settles its sign-in has its host and address
  checked daily too, so one at Sekisho's own address isn't served (the owner,
  2026-12-31; amends D261 and D278, section 9.7).
- A model request may name a second model when the caller may use that one
  too; a field that names none is refused. Its tokens may be charged at the
  wrong price until spend is changed (the owner, 2026-12-29; D393, section
  9.4).
- A replica whose copy of the keys is too old can refuse with a 503: a
  setting, off by default, with the copy's age in the log and an alert; the
  metric and readiness wait (the owner, 2027-01-01; D399, section 9.5). Its
  details are our call.
- Sekisho is designed for 100 environments; 1,000 is only a stress check (the
  owner, 2027-01-01; D401, section 2).
- How many device codes, failures at the token endpoint and wrong user codes
  one address gets (the owner, 2027-01-01; D404, section 9.1, issue #63).
  How they are counted and answered is our call.
- How long a person's key lasts: 365 days unless an admin sets 1 to 365 or no
  limit, and existing keys are shortened to the limit, counted from the
  change (the owner, 2027-01-01; D405, D406, section 9.5, issue #69).
- Lists show the day a key was last used, and a key whose owner or maker has
  had no access for 7 days is revoked for good, an agent's or a person's (the
  owner, 2027-01-01; D407, D408, D409, section 9.5, issue #70). How the check
  runs is our call.

**Our calls, open to change:**

- A password set with a setup link is recorded as `unknown` before Dex has it,
  and then how it ended (2027-01-02; D411, section 9.11, issue #76).
- An answer that comes whole without its usage is charged for its text too, as
  a stream is, from at most its first 1 MiB (2027-01-02; D410, section 9.6,
  issue #68).
- What GitHub Actions runs (2026-12-27; D386, section 10): the Makefile's
  `lint`, `images`, `test` and `unix` for a push, the end-to-end suites it is told
  when started by hand, with GitHub's own actions pinned by commit and no
  secret. How a failed end-to-end run keeps its logs (2026-12-29): 14 days, as
  the run's files. That it keeps them is the owner's (2026-12-29).
- How the tests share a server (2026-12-27; D387, section 10): a database
  per test, copied from a migrated template. Which older crates an image build
  starts from, and that the build on `main` that saves them starts empty
  (2026-12-30).
- `make test` uses cargo-nextest when it is installed and `cargo test`
  otherwise (2026-12-28; D388, section 10). GitHub Actions installs it (the
  owner, 2026-12-28).
- How many machines `tool_mcp` takes, which coding tools share one, and which
  of the other suites do, and how the end-to-end image is named and saved
  (2026-12-28, changed 2026-12-30; D389, section 10).
- What a tool's digest covers and how grants pass the upgrade (2027-01-01;
  D396, section 9.14): the owner decided on `_meta` without its trace keys, on
  `icons`, and that unchanged tools keep their grants; the format prefix, the
  one-time move at a probe and the CLI that shows and asks are our call.
- How an older gateway config never replaces a newer one (2027-01-01; D400,
  section 9.4): a save is refused when another replica saved or confirmed a
  different config since the read began, and after three refusals in a row the
  next build waits about a second.
- How many gateway configs are kept (2027-01-01; D402, section 9.4): only the
  newest, so a replaced key doesn't stay in an older one.
- How a refusal waits for sign-ins in flight (2027-01-01; D398, section 9.1):
  a row for each code exchange at Dex, a wait of 15 s at most, and a refusal
  that counts only while the refused token is still the one stored.
- How changes still arrive when a database connection dies (2027-01-01; D397,
  section 9.5): listeners, the reload and the publisher on connections of
  their own, a ping when a listener is quiet, and limits with a retry.
- How `make unix` runs in a container (2026-12-31; D395, section 10): a
  Compose file, a small image of its own, the checkout read-only.
- How the weekly check works (2026-12-29; D390, section 10): Dependabot for
  updates, cargo-deny for security notices, exceptions that end.
- rustls stays at 0.23.47 until Sekisho leaves `ring` or sets the key
  exchange order itself (2026-12-30; D394, section 10).
- How release 2 supports Antigravity and Kiro (2026-12-27; D385, section
  13): Antigravity's gateway mode through `sekisho run`, its MCP servers
  through the local bridge, its app's models left to enforced settings; Kiro
  told apart as a tool whose models aren't governed; a spike first.
- Plan 5b's calls (2026-12-14; sections 9.14, 9.5, 9.1, 10): an agent is a
  `users` row of kind `agent` plus an `agents` row (D334); Run, Call and
  Manage are `agent_access` rows, admins hold all three, only admins write
  Call or put agents in groups (D335); an agent key records its creator,
  expires within 90 days, never uses personal connections, is invalid
  while its creator lacks Run or can't use the environment, and is revoked
  at the creator's offboarding, which changes 9.14's "become invalid"
  (D336); a key's limits are IDs and tool names with no list meaning no
  limit and an empty list meaning nothing (D337); `extAuthz` writes
  `x-sekisho-mcp-tools` and one `require` rule reads it (D338); an agent
  key reaches the read-only tools Sekisho's probes saw, plus granted ones,
  with a ratchet and an A2A entry counting as one non-read-only tool
  (D339); every grant needs the entry owner's or an admin's approval and
  is tied to the definition's digest (D340, how we read D306); the caller
  token gains `kind` and `act`, and an agent holds no Call (D341); `sekisho
  token --as` and `run --as` use a delegated token that ends with the
  person's session and Run (D342); ES384 details: a bounded cache of verified
  tokens, all replicas upgraded together (D343); the hybrid is
  proven as offered by a ClientHello recorder, not negotiated (D344, which
  narrows D331's test);
  audit is `tracing` events named `audit` until plan 6 (D345); the limits are enforced
  in the header and in Sekisho's own tools and A2A routes, not only in
  `mcpAuthorization` (D346); how the read-only default is built (D348): a
  tool is read-only only when `readOnlyHint` is true and `destructiveHint`
  is absent or false, Sekisho probes servers that need no sign-in
  anonymously and gives an agent nothing from a server that needs sign-in
  or was never probed, a moved URL sends approved MCP grants back to
  requested, an unlinked A2A entry needs a fresh `*` grant and a linked
  one is never callable by an agent, an approval binds the digest current
  when written unless the approver names the digest they read, and a
  requester can't approve their own request unless they are an admin.

- A 401 just after connecting (within 30 s) doesn't mark the connection
  as needing sign-in: the call may have gone out before the gateway had
  the config (2026-12-09, section 9.7; D312, our call).
- An A2A route answers a task or context that isn't the caller's with
  `-32001` at HTTP 404, and an unknown, unlisted, quarantined or
  interface-less agent with one 404, `no such agent` (2026-12-10, section
  9.8; D313, our call).
- A2A routes take environment keys and `sekisho token` or session tokens,
  refuse MCP-endpoint tokens, and check no model or budget (2026-12-10,
  section 9.8; D314, our call).
- An A2A entry's page shows an `a2a` object, and an admin sets or removes
  the agent's credential at the entry's `/credential`, the value never
  answered (2026-12-10, section 9.8; D315, our call).
- A kept server's text with any hidden character is kept as none; a
  conversation exists only when the agent gave an ID, and a task continues
  only after `input-required`; the MCP route's `extAuthz` reads the first
  32 KiB of a body (2026-12-10, section 9.7; D316, D317, D318, our calls).
- A call becomes an MCP task only for a client that declares the tasks
  extension on that request, after 10 s once the agent named its task; the
  task's ID is the conversation's; the agent's states map to `working`,
  `completed` (with the plain call's result), `cancelled` and `failed`; the
  inner MCP route lets a call wait 300 s (2026-12-10, section 9.8; D319,
  D320, D321, our calls).
- `sekisho use` gives each tool the MCP endpoint as `sekisho-<env>`: the
  delivery document's `mcp` exists only with a remote server or an A2A
  agent and names each tool's client (D324); a project's `.mcp.json` gets
  one value for Claude Code and Copilot CLI, naming neither (D322); the
  bridge's variables reach it by name as each tool allows (D323); a new
  route lists an environment's servers to connect, and a key's choice of
  the bridge is never kept (D325) (2026-12-11, section 9.10; D322, D323, D324, D325, our calls).
- Plan 6's calls (2026-12-21; sections 9.1, 9.6, 9.11, 9.12, 9.13): the
  hooks write the audit's records to PostgreSQL and are its system of
  record, OTLP traces only enrichment joined by request ID (D355);
  Sekisho never creates the TimescaleDB extension, `SEKISHO_TRACES=timescaledb`
  turns traces on, only Apache-2.0 features, traces kept 30 days (D356);
  audit rows have typed columns, hold no secret, copy names, use
  OpenTelemetry names in exports with `schema_version`, and an OCSF 1.10
  mapping is documented (D357); audit is append-only, enforced by a
  trigger, admin and account events commit with the change, and the
  gateway path's writer counts and alerts its losses (D358); every
  refusal is recorded with a closed reason, identical ones collapsing per
  60 s per replica, only where the actor is the same too, so a row
  never names one person for another's refusals, an IPv6 address
  counting as its /64 (D359, amended 2026-12-22), only where the
  environment is the same too (amended 2026-12-29), and an admin's reads of
  one filter too (amended 2026-12-26); the log of the log, with no hash chain
  in release 1 (D360, which D382 amends); a cursor API with a browse order and
  a `recorded_at` pull order that waits for open writers of the audit, and
  NDJSON and CSV exports (D361, amended 2026-12-26); filters only where a
  record has the field, one 403 for any other person's ID, no filter on a
  hidden field, people not told that an admin read their records, one record
  per export, which never ends cleanly when cut, and a CLI that only exports
  (D381); how the owner's auditor role and audit keys work: a mark or a
  group in `SEKISHO_AUDITOR_GROUPS`, a request's trace readable too (D382),
  and keys of 90 days, 365 at most, in a table of their own, which outlive
  the admin who made them and are named when refused on another API route
  (D383); alert
  webhooks follow Standard Webhooks with a secret per endpoint, an
  outbox and about 24 hours of retries (D362); a `chat` and a `teams`
  format, one alert per budget, window and threshold, and persons named
  only by opt-in (D363); one `model_calls` row per request, charged once
  (D364), an
  answer charged by the replica that relays it, another one charging an
  incomplete report only when that replica is gone, and unpriced calls
  recorded without a cost (D371); an MCP
  call's status is the server's, by OpenTelemetry's rule, and an agent
  call is recorded once (D365), with agentgateway's own errors told from a
  server's by their exact form and a call it couldn't deliver `unknown`
  (D374); account and sign-in records commit with their change, or go
  through the writer and collapse where nothing changed or a device is
  denied, with a session's
  opening recorded, idle sessions recorded before they are purged, and the
  actor's address hidden from a person who is only the target (D376); admin
  changes recorded in types without secrets and with a size limit, none
  when nothing changed, one per person for a group's changes, and through
  the writer for connectors, with a replaced secret always recorded, a
  sync only when it found something new, each apply, an environment's
  access groups on their own, what changed in an environment by name, and the
  old quarantine history copied once; a save that loses a race is tried again
  and neither an MCP client's issuer nor a URL in a record can hold a
  password (D378); how the absolute session lifetime is built: one end per
  session, looked for every minute, with Dex's own limits unset (D366);
  retention's bounds, by whole months without a margin, each dropped with
  its record, and a hold that covers what retention deletes (D351); a log
  level of four words for Sekisho's own lines, where the admin's wins over
  the variable (D354);
  plan 6 is split into plan 6 and plan 6b (D367); the
  display currency's rate, rounding and labels (D368); the OTLP
  receiver's listeners, secret, limits and sampling (D369).

- An MCP server's answer, or one event of its stream, that grows past
  4 MiB before it ends is cut off instead of passed unread (D370 says what
  the client then gets); a line of a kept server's text that starts with
  `[` gets a space before it; connection lookups match the catalog entry as well as the URL and cap
  (D333; section 9.7, plan 5's independent review, 2026-12-14).

- An MCP server's answer that repeats a key, any key at any depth, counts as
  one that can't be read, so it isn't passed on (D403; section 9.7,
  2027-01-01, issue #72). So does one that holds a key `serde_json` keeps
  for itself (`RawValue`, `Number`), wherever it stands.
- An MCP request the gateway could read another way than the guard is refused
  (400, `invalid_request`), not passed on (D391; section 9.7, 2026-12-29, the
  review of serde_json 1.0.157).
- The patched gateway answers 400 to a model request that holds
  `$serde_json::private::RawValue` as a key, since a second model could hide
  behind it (D392; section 7, the fork's image `1.8.1-4`, 2026-12-29).
- How a second model is checked (D393; section 9.4, 2026-12-29): the gateway
  sends the hook what the body says of other models in `x-sekisho-fields`,
  tools in Responses `input` items and Anthropic messages included. A second
  model must be listed *from the same provider*; a guarded key in another
  spelling and a missing header are refused too; each refusal is a 400.
- What Sekisho can't read of an MCP server's or an agent's answer isn't
  passed on, and neither is a redirect: the client gets 502, or, where the
  status has already gone out, the MCP call a tool error after the events
  before it, and an A2A answer ends there. An MCP server's error status and
  headers go on; its body is read whatever its content type, and only
  a body that can't be read is replaced. A URL-mode request in an MCP task is refused,
  and a notice with one dropped. An A2A answer's IDs are recorded in
  either version's shapes and every spelling (D370; section 9.7, 2026-12-23,
  amended after its second review).

- A2A requests that spell a key Sekisho reads another way (`Params`,
  `task_id`) are refused as `respelled_key`, and answers that are
  compressed or say they are JSON and aren't end with 502 (D332; section
  9.8, plan 5's independent review, 2026-12-14). How: the agent route sets
  `accept-encoding: identity`; the check folds case and `_` (and `ſ`).

- Apache-2.0 licence.
- Rust libraries: tokio, axum, tonic and prost, sqlx.
- Sekisho runs its own OAuth server rather than passing an identity provider's
  tokens straight through. This is needed so MCP clients can sign in and so
  Sekisho can revoke sessions.
- Dex is always present as the sign-in layer behind it, providing local
  accounts and every external identity provider through one integration. The
  alternative was building local accounts and each provider into Sekisho
  itself.
- Git mode opens pull requests on GitHub first.
- Session tokens last 1 hour; audit is kept 90 days (replaced by the
  owner's three retention classes, D351, 2026-12-21).
- The config file, not xDS, in release 1, delivered by a gateway agent next to
  each agentgateway.
- Each model maps to one provider in release 1; routing and fallbacks come in
  release 2.
- One organisation per install.
- From the feasibility study (sections 9.1, 9.7 and 10):
  - Per-user tokens to remote MCP servers come through token exchange per
    server to a Sekisho token endpoint, pending risk 1. The credential
    provider can't do it.
  - MCP clients can register with Client ID Metadata Documents (CIMD) as
    well as dynamic client registration.
  - No existence oracle: routes under `/env/` answer the same before sign-in
    whether or not the environment exists.
  - The CLI keeps its refresh token in the OS keyring, never in a file.
- From the market research (sections 9.1, 9.2, 9.6, 9.9 and 10):
  - `sekisho use` writes the pre-registered client ID where a tool's MCP
    config accepts one.
  - Owners default to the creator (environments) or to the admin who added
    the source (catalog entries). Owners are kept in Sekisho, not read from
    Git. Offboarding won't complete until each owned item has a new owner.
  - Budget alerts fire at 50%, 80% and 100% by default and are sent to
    webhook endpoints for the install or one environment. They are signed
    with HMAC-SHA256 under a secret per endpoint and retried for about
    24 hours, by Standard Webhooks (D362, which replaced the per-install
    secret and the hour of retries, 2026-12-21). They refuse private
    addresses unless an admin allows the host.
  - FOCUS export targets FOCUS 1.5, the latest ratified version when plan 6
    was written (D352; plan 6b builds it). Sekisho's dimensions travel as tags.
  - A quarantine keeps the entry listed, marked, in each environment, so
    lifting it restores them unchanged. Quarantined content already on a
    machine is removed by the next `sekisho use`. The owner and admins are
    told through the alert webhooks.
- From the check on who drives agentgateway (2026-11-09; section 9.4,
  risk 13):
  - agentgateway's own formats stay in the rendered configuration and the
    MCP hook. The other hooks use Envoy's standard protocols or RFC 8693,
    and Sekisho prefers a standard hook when both would do.
  - Every agentgateway version bump checks for anything Sekisho uses that is
    removed, deprecated or moved to Solo.io's commercial edition.

- From plan 1's end-to-end test and final review (2026-11-10; sections 9.3
  to 9.6):
  - Rendered gateway configurations are stored encrypted, and only the
    newest 10 versions are kept (only the newest since D402).
  - The controller retries a failed publish after 1 s and re-renders every
    30 s.
  - Each route names its environment to `extAuthz` in `x-sekisho-env`,
    overwriting any copy the client sends: its own literal until plan 1d,
    and on plan 5's MCP routes. From plan 1d the model routes take
    it from the raw request path (D120).
  - Each charge names the key `extAuthz` verified (`extauthz.key`) and
    carries a charge secret derived from the gateway token.
  - An OpenAI-compatible provider's models must have prices, except, from
    plan 1d, those agentgateway's catalog has under the provider's catalog
    key.
  - Provider keys rotate in place with `PATCH /api/v1/providers/{name}`;
    names and kinds never change.
  - A key reaches only its provider's model endpoints: routes accept only
    POST, each format names its model endpoints to agentgateway, and a
    built-in provider's base URL without a path gets the default base path.
    From plan 1d an authorization rule replaces the first two (D120).
- With the display currency (2026-11-10; section 9.6): changing the display
  currency itself, and rounding, are settled by D368; the FOCUS export
  reports USD.
- Writing plan 1b (2026-11-10; section 9.3): a provider's API format never
  changes after it is added (until plan 1d, when providers stopped having
  one); keys go to every provider as `Authorization:
  Bearer`; Azure is reached through its `v1` API; plan 1b's acceptance runs
  against a mock of each cloud, and a check with a real account is left to
  an admin.
- After comparing plan 1b with Obot (2026-11-10; section 9.3): Azure
  providers are set up by their endpoint URL; the gateway's cloud identity
  and AWS access keys only go to AWS or Azure hosts; changing where a
  provider's requests go needs its credential again (this replaces plan 1's
  call that a base URL could change while the stored key stayed).
- Designing plan 1c (2026-11-11; sections 9.3 and 9.6):
  - a model without an admin price keeps agentgateway's catalog cost, which
    also covers the catalog's special pricing;
  - Sekisho keeps its own copy of agentgateway's catalog, updated whenever
    the agentgateway pin moves, to price estimates for such models;
  - the default cache ratios per API format (Anthropic: reads 0.1, writes
    1.25 times input; OpenAI: reads 0.5, writes 1; Gemini: reads 0.25,
    writes 1, and Gemini 4 from plan 6b reads 0.05, writes 1.25, D328), and cache prices are accepted only with input and output
    prices;
  - each request is charged exactly once; each estimated charge is logged,
    with no separate "estimated" figure in release 1; a request with no
    price anywhere is logged as a warning;
  - from plan 1's second review: the rate-limit service answers at once and
    records spend on a task of its own;
  - found in plan 1c's end-to-end tests: agentgateway never reports a stream
    that ends early, so the rate-limit service records each request's start
    and charges the estimate itself once the stream hook's tally ends
    unreported, refusing a later report;
  - from plan 1c's review: a stream that ended before any answer reached the
    client (agentgateway's own error, such as an unreachable provider) is
    charged nothing.
- With the remaining market-research items (2026-11-10; sections 9.2, 9.6,
  9.10 and 13):
  - An environment has one default model per API format, which falls back to
    its first model in that format, and optionally a small model for tools
    that call one in the background, which falls back to the default. A tool
    that speaks several formats starts on the first model in the
    environment's list.
  - Label syntax and limits are settled in plan 3. Each spend record keeps
    the labels its environment had when the spend was recorded; CSV and JSON
    exports carry them too.
  - Release 2's rate limits are counted the way spend is and refused in
    `extAuthz`. Workload identity exchange maps a trusted issuer's token
    claims to an environment. Hosted MCP servers' egress is blocked by
    default. Entries read from the official MCP Registry still go through
    the lifecycle and scanners.
- Writing plan 2 (2026-11-12; sections 8, 9.1, 9.4 and 9.5; after reading
  ACH's and Obot's sign-in code, Dex v2.46.1 and agentgateway v1.7.0's
  `jwtAuth`):
  - session tokens are checked by Sekisho's `extAuthz` on model routes, not
    by agentgateway's `jwtAuth`, and `extAuthz` names the person each charge
    goes to;
  - session tokens are ES384 JWTs (D327; Ed25519 until plan 5b); signing
    keys rotate every 30 days and on demand, and a new key is published a
    minute before it signs;
  - refresh tokens rotate on every use; a session ends after 30 days
    without a refresh, and from plan 6 at the latest 7 days after sign-in,
    or the limit an admin set, at most 30 days, so that end alone is kept
    (the owner's D353, 2026-12-21; D366); a rotated refresh token presented again ends the
    session, except within 10 s;
  - one Dex refresh token per user, shared by their sessions and replayed
    under a lock on a task the client can't cancel;
  - a daily check at Dex of every owner of an active environment key, and
    everyone who made an agent's
    (with Dex v2.46.1 it sees only dead Dex tokens; decided, above);
  - Dex's `sessions_enabled` stays off, so only `api_connectors_crud` is
    on; Sekisho registers itself as a client of Dex through its gRPC API;
    Dex's gRPC port is never published;
  - users are matched by Dex's subject or a local account's Dex user ID,
    never linked by email; emails aren't unique;
  - Sekisho groups can hold any user; Dex's connectors set which upstream
    claim carries groups;
  - admins by mark or by `SEKISHO_ADMIN_GROUPS`, read live; access to an
    environment only through its access groups, with no implicit access for
    admins;
  - the bootstrap token only creates the first admin, on `/setup`;
    `sekisho admin-link` recovers a lost admin; setup links work once for 7
    days; passwords judged by zxcvbn (its top score: more than 10^10
    guesses) and hashed with bcrypt at cost 12 for Dex; a reset ends the
    person's sessions;
  - offboarding disables the person and hands everything to one new owner;
    users are disabled, never deleted, in release 1;
  - a key is invalid while its owner is disabled, refused at Dex or outside
    the environment's access groups, and works again once access returns
    (since D409 only within 7 days); keys are created by their owner;
  - OAuth details: 60 s codes with PKCE `S256`, 10-minute device codes,
    the pre-registered `sekisho-cli` client with loopback redirects.
- After plan 2's independent review (2026-11-14; 9.1):
  - a refresh stores what Dex said about the person only after letting its
    session go, and a refusal recorded meanwhile stands;
  - a Dex answer lost after the rotation is asked for again at once, and
    Sekisho's Dex runs with `reuseInterval: 30s`;
  - deleting a connector treats its people as refused there;
  - the database pool's size is `SEKISHO_DATABASE_MAX_CONNECTIONS`
    (default 20), with 60 s idle-transaction and 30 s lock limits;
  - an admin's suspension holds against the key's owner;
  - a setup link is held from check to use (since D411 let go once, before
    Dex is asked, and claimed again), and disabling deletes unused links;
  - a reused code ends the session it issued;
  - metadata also at the path-inserted URL of RFC 8414;
  - a bootstrap try while one is checked is answered 429 at once;
  - sign-in records past use are purged after a week.
- Gemini CLI's own remote-agent files for A2A agents are placed in release 2,
  beside the other coding-tool adapters (2026-11-12; section 13).
- How A2A agents' MCP tools work (2026-11-12; 9.8, section 11 and risk 14,
  from the [A2A research](../../research/a2a.md)):
  - each agent's tool has a name of its own on the endpoint;
  - the tool goes through the same checks as the A2A route;
  - progress at least every 30 seconds (20 since D268);
  - an MCP task for clients that declare the MCP tasks extension, and a
    plain call for the rest;
  - after a dropped stream, Sekisho resubscribes or fetches the task;
  - answers keep non-text parts.
- How local MCP servers are pinned (2026-11-12; section 9.9): only Obot's
  three runtimes (`npx`, `uvx`, container image); npm versions as `@1.2.3`
  and Python ones with `==` or `@`; container tags resolved to digests at
  sync; refused entries listed in the sync result, with environments kept
  on the version they have; the same check on plugins' MCP servers.
- Open-weight models (2026-11-13; 9.3, 9.4, 9.6 and 9.10):
  - an OpenAI-compatible provider says which APIs its host speaks (Chat
    Completions always; Anthropic Messages and Responses where served), and
    the list can be edited; every coding tool reaches its models, passed
    through or translated;
  - model names stay unique across Sekisho and are the IDs providers know,
    so each model ID comes from one host until release 2's model aliases
    (amended 2026-11-15); each default model must be one its format can
    reach;
  - a preset provider's models are priced by agentgateway's catalog where
    it knows them, and the preset list is re-checked when the agentgateway
    pin moves;
  - an OpenAI-compatible provider's cache prices default to its input price;
  - prices don't vary by time of day: DeepSeek's catalog price is the
    off-peak one, and the docs say so;
  - budgets stay in USD; a self-hosted model gets a notional price, and
    token and request budgets come with release 2's rate limits;
  - Claude Code's main, Opus, Sonnet, Haiku and subagent models are all
    written from the environment's default and small models;
  - models agentgateway's catalog marks `deprecated` are shown and warned
    about (plan 6b, shown in plan 7);
  - from plan 1d the model routes are one `llm:` block: the environment
    comes from the path, an authorization rule admits only POST to model
    endpoints, charges read the environment from request metadata, and
    environment names stay lowercase letters, digits and hyphens.
- Written with plan 1d (2026-11-15; 9.2, 9.3, 9.4 and section 11):
  - `extAuthz` refuses a model the environment doesn't list (404
    `model_not_found`, the same answer whether or not Sekisho has the
    model) and a model the client's API can't reach (400); agentgateway's
    router 404 stays only as a backstop;
  - the OpenAI format's default model must be one both Chat Completions
    and the Responses API reach;
  - model routes take no query but `beta=true` and `alt=sse`, and remove
    every client credential header, `Authorization` included, before the
    provider (plan 1's minor M5, moved from plan 4);
  - each provider's credential is written once, in the `llm:` block's
    providers list;
  - default cache ratios follow the model: Claude on Bedrock and Azure
    takes Anthropic's, other Bedrock and Azure models OpenAI's;
  - a provider base URL with user info, a query or a fragment is refused.
- How agents and narrower keys work (2026-11-15; 9.5 and 9.14):
  - agents reach environments through Sekisho groups, as people do; they
    can't sign in, be admins, own environments or entries, or hold access
    to other agents;
  - an agent's keys are ordinary environment keys owned by the agent; each
    records its creator and is invalid while that person lacks Run, can't
    use the key's environment, or is disabled, and is revoked when they are
    offboarded (D336) or after 7 days of that (D408); no OAuth
    client-credentials grant in release 1;
  - the caller's token reuses Sekisho's session-token signing keys and
    JWKS, with the agent as audience;
  - a coding tool started as an agent gets a short-lived token naming the
    agent and the person (built in plan 5b, D342);
  - an agent's spend, including work it does when called, is charged to
    the agent;
  - Call is enforced on A2A entries linked to an agent, on top of the
    environment listing the entry;
  - a key's limits are lists of models, MCP servers and tools, intersected
    with the environment; sign-in sessions are never narrowed;
  - plan 5b, after plan 5, builds agents and narrower keys.
- Writing plan 3 (2026-11-17; 9.2, 9.8, 9.9 and 10; after reading ACH
  `f3e9348`, Obot `5e471f101` and APM `v0.35.1` at `f574a62c`):
  - each source has one kind (`catalog`, `skills`, `plugins`, `prompts`,
    `environments`, and `instructions` from D220); its first sync applies itself, later ones wait for an
    admin's apply of the whole source; a refused entry keeps its version,
    and one gone from its source keeps its last, marked removed (D164);
  - sources are read with the server's `git`, hardened as ACH does, the
    host checked and pinned, at most 100 MiB and 5 minutes (D165);
  - every synced file of skills, plugins, prompts and (from D220)
    instructions is kept in PostgreSQL by SHA-256, with per-file and
    per-entry limits (D166);
  - entry names follow the Agent Skills rule; a bare reference must be
    unique among its kind and stays bound to its entry once saved (D167);
  - install-wide names for skills and local MCP servers (D217) are
    checked at sync and apply: the later source's entry is refused with
    the holder named, the first applied keeps the name, and plugins' own
    skills and servers are left to delivery's clash check (D218);
  - APM's critical hidden characters refuse an entry, its warnings are
    listed; sensitive configuration values are refused (D168);
  - an APM bundle's `pack.bundle_files` hashes are checked at sync as
    `apm install` checks them (D169);
  - plugins come from their marketplace's own repository; a manifest at
    `.claude-plugin/plugin.json` or `plugin.json` (D170);
  - an applied entry records when it was applied, which `sekisho use`
    passes as `npx --before` and `uvx --exclude-newer`; registry
    credentials per registry host (D171; D200 settles each runner's
    cutoff);
  - how an agent's card is fetched and checked at sync (9.8; D283);
  - label syntax and limits (D172); default models checked against what
    each format reaches, and answered as they fall back (D173);
  - the environment YAML has the JSON's fields and `kind: Environment`;
    owners and budgets stay in the API (D174);
  - Git mode: one `environments` source, polled every minute and applied
    on each new commit, never deleting an environment; pull requests
    through GitHub's REST API `2026-03-10` (D175);
  - Obot import: Obot's URL forms; unsupported runtimes refused, hosting
    fields listed; vMCPs offered as environments with differences
    listed (D176);
  - quarantine history stored in plan 3, rendered out in plan 5, audited
    and alerted in plan 6 (D177);
  - outside fetches checked and pinned to the checked address; TLS through
    rustls with `ring` (D178).
- Toolkits in detail (2026-11-17, section 9.9; after the owner's D181–D183):
  - written in Sekisho's catalog format (`kind: Toolkit`) in `catalog`
    sources, with no source kind of their own (D184);
  - references follow the environments' rules (a bare name first means the
    toolkit's own source's entry, the owner's D187), are bound to entries
    when a sync records the toolkit's version and stay bound with it; one
    that names no entry, or names one ambiguously, refuses that version;
    toolkits don't contain toolkits (D185);
  - an environment delivers its own entries and its toolkits', each once,
    with an MCP server's tool allow-lists unioned; quarantining a toolkit
    drops only what it alone brings (D186).
- Scope caps for remote MCP servers (2026-11-17; 9.7; from the
  [credentials research](../../research/agent-credentials.md), after
  reading ACH `f3e9348`, Obot `5e471f101` and the 2026-07-28 MCP
  authorization text): a catalog entry caps the OAuth scopes Sekisho
  requests, and an environment can narrow it. Step-ups combine scopes only
  within the cap and fail beyond it. A token granted beyond the cap isn't
  stored. Tokens are kept per user, server, URL and cap (the URL from
  D260). Plan 5 builds it (D179).
- Writing plan 4 (2026-11-19; 9.9, 9.10 and 10; after reading ACH
  `79093d9`, Obot `b0c008e37` and the eight tools' own sources or docs):
  - Codex's model provider goes in Codex's home, since Codex ignores
    `model_provider` and `model_providers` in a project's config: a
    project install writes the profile `sekisho-<env>`, `--global` the
    user config; the same for any tool whose project config can't name a
    provider (D192);
  - Claude Code's settings go in `.claude/settings.local.json` (or the
    user's settings), with every model variable written, and its plugins
    are delivered as a local plugin marketplace, so hooks and agents work
    as written (D193);
  - `sekisho run`'s proxy binds `127.0.0.1`, accepts only its per-run
    secret, only under the environment's path, and forwards only to the
    gateway's origin, never following redirects; inside a run,
    `sekisho token` asks the proxy (D194);
  - tokens are kept in the OS keyring, then the kernel's keyutils session
    keyring on Linux, else nowhere: `sekisho run` then holds them in memory
    for the tool's lifetime; a keyring that can't be reached (Windows over
    SSH or in a service) counts as none (D195);
  - on Windows, one Credential Manager entry per server with local-machine
    persistence, never the roaming default, its tokens one UTF-8 value
    written at once (D213);
  - a project install and a global install of one tool both stay, layered
    by the tool; `use` and `status` show what the global environment adds
    and which wins each shared name (D214);
  - several environments in one scope: each tool's model environment is
    the first installed or the one `use --models` names, and only it
    writes model settings and is charged model calls; a clash is the same
    file or key for one tool with different content, refused before
    anything is written; the same entry at the same digest is shared and
    counted per environment; each environment's MCP endpoint is
    `sekisho-<env>` (D216); the same entry at another digest is updated
    for every environment holding it, never a clash (D219);
  - one signed-in server at a time (D196); the CLI's server URL is
    `https://`, or `http://` to a loopback address, and redirects are never
    followed (D197);
  - the delivery document and its files, for a person who may use the
    environment or that environment's key, the same 404 otherwise;
    `SEKISHO_GATEWAY_URL` (D198);
  - install-wide npm and Python registries in each local server's
    environment (D199);
  - local servers' launches get a publish-time cutoff at the entry's
    applied time where the runner has an absolute one (`npx`, `npm exec`,
    `uvx`, `uv tool run`, pip under `pipx run`); `bunx`, `pnpm dlx` and
    `yarn dlx` don't, and `use` says so (D200);
  - the lock file's place and contents, files shared by two tools removed
    with the last (D201); the user's files and keys asked about, never
    overwritten silently (D202); every `use` removes what left the
    environment, quarantined entries included, keeping hand edits unless
    `--force`, and `--dry-run` shows the same list (D203);
  - plugins namespaced by name, `<source>-<name>` when one environment
    delivers two of the same name; a clash between environments refuses
    the install (D204, D215); content a tool can't use skipped with one warning, plugin hooks
    outside Claude Code included (D205); a project install listed in
    `.git/info/exclude`, never `.gitignore` (D206); every file checked
    against its SHA-256, scanned for hidden characters and every path
    checked before anything is written (D207);
  - a tool with one provider per session gets Anthropic Messages when the
    environment has an `anthropic` default, else Chat Completions (D208);
  - refusals stay JSON unless a tool shows them badly (D209); Gemini's
    JSON-array stream counted only if a tool sends it (D210);
  - the unmanaged config report reads each tool's MCP servers and
    marketplaces at project and user level (D211); `sekisho check` runs
    the sync's library offline, and `--server` checks references through a
    route any signed-in person or key may call (D212).
- Team instructions (2026-11-22, sections 9.9, 9.10 and 13; D220's
  details):
  - a kind of its own, plain Markdown without frontmatter, at most 4 KiB
    each and 16 KiB per environment, any zero-width, bidirectional or tag
    character refused, kept in order (D221);
  - written where each tool loads a file of Sekisho's own, each starting
    with a heading that names its environment and instruction; Codex
    through `developer_instructions` and Pi through `APPEND_SYSTEM.md`,
    joined per scope, a marked section per environment; Gemini CLI
    projects through an import block in
    `GEMINI.md`; the person's own such file asked about first (D222);
  - never a root `AGENTS.md`, `CLAUDE.md`, `.claude/CLAUDE.md`,
    `AGENTS.override.md` or `.github/copilot-instructions.md`, and never
    a plugin's top-level `AGENTS.md` (D223);
  - plugins' `instructions/` files go to the same places, path-scoped ones
    only to Claude Code, Qwen Code and Copilot CLI (D224);
  - not through MCP server instructions or session-start hooks; required
    instructions added at the gateway wait for release 2, after a spike
    (D225).
- The coding tool behind each call (2026-11-22, section 9.6; D226's
  details):
  - `x-sekisho-tool` with plan 4's adapter names, written by `use` where a
    tool takes headers, set by `sekisho run`'s proxy for Gemini CLI and
    Copilot CLI (amended 2026-11-25: Gemini CLI's too), removed before the
    provider; plan 6 adds it to `extAuthz`'s `includeRequestHeaders`
    (D227);
  - checked by `extAuthz` against those names, the version parsed from
    the User-Agent per tool, a session ID from headers only, passed to the
    charges with defaults; never used for access, budgets or prices
    (D228);
  - the raw User-Agent kept in the audit only, cut to 256 characters,
    exported under OpenTelemetry's names (D229);
  - plan 6b's views by tool and its "tool versions in use" page; MCP
    calls' tool from `clientInfo` in plan 5 (amended by D273: the header); Claude Code's request class
    waits for D225's spike (D230).
- Copilot CLI starts through `sekisho run` with the run's key in
  `COPILOT_PROVIDER_API_KEY`, not `COPILOT_PROVIDER_API_KEY_COMMAND`, which
  runs before every provider request; the proxy keeps a fresh token in
  memory and adds `x-sekisho-tool` (2026-11-27, writing plan 4's Task 8;
  section 9.10, risk 8; D232).
- Publishing details (2026-11-30, section 9.9; D243): only a version an
  admin has applied can be published; a published version stays put when
  a newer one is applied, and the admin pages flag it; only admins
  publish in release 1; quarantined and removed entries stay listed,
  marked, without files; toolkits name their members; publishing is
  audited; plan 7 builds it.
- A tool's home that moves (2026-11-30, section 9.10; D245): the lock
  records each tool's home, and one without it means the default home;
  `uninstall`, `status` and other installs' shared files use the recorded
  home; `sekisho run` refuses a tool whose home moved; a relative folder
  in a tool's variable is ignored.
- Plan 5's calls (2026-12-01, sections 7, 9.1, 9.2, 9.4–9.8):
  - Bedrock stays on Converse, and DNS answers last at most 5 s (D250);
  - MCP requests are signed in by `extAuthz`, not `mcpAuthentication`
    (D251); an MCP client's token works on one environment's MCP endpoint
    only (D252); how clients register (D253); a consent page at every MCP
    sign-in (D254);
  - routes remove client credentials, and a subject token is exchanged
    for the person's, uncached (D255); only servers the caller can use
    are contacted (D256); fixed route names and tool prefixes (D257);
    tool rules only allow (D258);
  - connect links work only for their own person (D259); a connection
    belongs to a person, server, URL and scope cap (D260); Sekisho finds
    out which servers need sign-in, and passes on one personal header
    (D261); a server's 401 or 403 never reaches the client (D262);
  - MCP sessions are bound to people by a MAC (D263); keep-alives, and
    quarantine ends the streams using a server (D264);
  - A2A is JSON-RPC only, with allowed methods and strict parsing (D265);
    what the caller token holds (D266); agent credentials (D267); agent
    tools, conversations and the 270 s limit (D268); Sekisho's own A2A
    client (D269);
  - the private services listener (D270); environments narrow scopes
    (D271); `sekisho connections` (D272); `x-sekisho-tool` on the MCP
    endpoint instead of `clientInfo` (D273, amends D230);
  - revised the same day, after reading ACH, Obot and the MCP
    specification again (D252–D254, D260, D261, D265, D268, D275); in
    CI, the bridge uses `SEKISHO_KEY`, which no file holds, so D249's
    keys can be used (section 9.10; D276); `sekisho mcp`, when it's
    used and what it speaks (D280); the CLI exchanges its token for an
    endpoint's (D281); MCP requests' `Origin` (D282); clients' addresses
    come only through trusted proxies (D277); an entry's `sign_in`
    (D278), which counts while the server's address isn't refused; a
    failed lookup refuses nothing (2027-01-01; amends D261, section 9.7).
- Plan 5's review before execution (2026-12-06, sections 9.4, 9.7): the
  token exchange is bound to the server's URL (D292); MCP and A2A routes
  always fail closed, with no cached hook answers or exchanged tokens
  (D293); remote MCP server URLs with a query are refused, since
  agentgateway keeps only the path (D294); a failed exchange on a tool
  call is a tool error (D295).
- How servers' instructions are dropped (2026-12-06, section 9.7): an
  `mcpGuardrails` transform on `initialize` and `server/discover` writes
  `instructions` itself, never forwarding agentgateway's merged text,
  with kept servers' text from Sekisho's own connection check, capped
  (D302) and checked for hidden characters (D297).
- How a model leaves `stream_options` out (2026-12-06, section 9.3): a
  model's `send_stream_options: false`, for Azure and OpenAI-compatible
  providers' models only, renders a `finalTransformation` on its
  `llm.models` entries whose expression always fails, which agentgateway
  answers by removing the key; an e2e test proves it at every bump
  (D299).
- An agent's memory is its own (2026-12-06, section 9.14): Sekisho can't
  partition it in release 1; plan 5b's docs tell agent builders to keep
  each caller's memory and tasks apart by the caller token, and release
  2's per-session agents share no storage between people (D301).
- What each account event holds, refusals, addresses and User-Agents
  included, and recording connections Sekisho ends
  itself as disconnections with the reason (2026-12-01, section 9.11;
  D275).
- Hard caps and tiered rates in detail (2026-12-03, sections 9.3, 9.6):
  a hard cap's worst case, its prompt bounded by `Content-Length` then
  narrowed to agentgateway's count, holds in PostgreSQL that expire
  (D284's details); admin tiers scaled part by part from the catalog's
  ratios (D285's details); estimates for streams that end early take the
  long-context and service-tier rates too (D286); compactions per session
  in plan 6b's reports, once D230's request class is recorded (D287).

**Decided while writing plan 1** (recorded in sections 7, 9.3, 9.5, 9.6 and 10):

- One provider per API format per environment in release 1, until plan 1d
  lifts it (decided by the owner, 2026-11-13).
- Budget refusals happen in `extAuthz`; the rate-limit service only records
  spend.
- Environment key tokens use the prefix `sek_`.
- Development pins agentgateway v1.7.0 until a release with the DNS fix
  exists (v1.8.1 from plan 5, D246, D288).
- Client-supplied credentials are stripped before the provider rather than
  refused, because Claude Code sends its Sekisho token in both `Authorization`
  and `x-api-key`.
- Plan 1 builds Anthropic, OpenAI, Gemini and OpenAI-compatible providers;
  Bedrock and Azure (section 8) follow in a short plan 1b.

## 15. Left to the builder

- Crate layout, module boundaries and API shapes, as long as the API covers
  everything the UI does and agentgateway's own formats stay where section
  9.4 puts them.
- Database schema and migrations.
- How caches are invalidated across replicas, as long as a revocation reaches
  every replica within the targets in section 2.
- UI design and component library.
- Exact CLI flags and output formats, beyond the commands listed.
- How the YAML formats evolve from the drafts in this repo, as long as they stay
  backward-compatible within release 1.
